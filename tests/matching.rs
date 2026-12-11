//! Request-head selection and primitive matcher regression checks.

use http::{Method, Request, Version, header::HeaderValue};
use std::{cell::Cell, rc::Rc};
use warded::{
    Captures, Head, MatchError, Matcher, Selector, TransportSecurity, match_fn, matchers::*,
    try_match_fn,
};

fn matches(matcher: &impl Matcher, request: &Request<()>) -> bool {
    matcher
        .evaluate(&Head::from_request(request))
        .unwrap()
        .is_some()
}

#[test]
fn complete_conditions_and_owner_language_example() {
    let selector = Selector::new().route(
        exact_path("/orders").and(header_eq("Accept-Language", "fr").unwrap()),
        "fr",
    );
    for (uri, lang, expected) in [
        ("/orders", Some("fr"), Some("fr")),
        ("/orders", Some("en"), None),
        ("/orders", None, None),
        ("/orders", Some("fr-FR"), None),
        ("/other", Some("fr"), None),
    ] {
        let mut builder = Request::builder().uri(uri);
        if let Some(lang) = lang {
            builder = builder.header("accept-language", lang);
        }
        let request = builder.body(()).unwrap();
        assert_eq!(
            selector
                .select(&Head::from_request(&request))
                .unwrap()
                .map(|s| *s.target),
            expected
        );
    }
}

#[test]
fn same_path_variants_and_static_overlap_preserve_declaration_order() {
    let selector = Selector::new()
        .route(
            exact_path("/orders/new").and(header_eq("accept-language", "fr").unwrap()),
            "fr",
        )
        .route(path("/orders/{id}").unwrap(), "parameter")
        .route(exact_path("/orders/new"), "later static");
    let request = Request::builder()
        .uri("/orders/new")
        .header("accept-language", "en")
        .body(())
        .unwrap();
    let selected = selector
        .select(&Head::from_request(&request))
        .unwrap()
        .unwrap();
    assert_eq!(*selected.target, "parameter");
    assert_eq!(selected.selection.captures.get("id"), Some("new"));
    assert_eq!(selected.selection.index, 1);
}

#[test]
fn every_required_dimension_can_participate_without_a_path() {
    let rule = get()
        .and(version(Version::HTTP_2))
        .and(secured())
        .and(header_eq("x-mode", "preview").unwrap())
        .and(param_eq("revision", "2"));
    for missing in 0..6 {
        let mut request = Request::builder()
            .method(if missing == 1 { "POST" } else { "GET" })
            .version(if missing == 2 {
                Version::HTTP_11
            } else {
                Version::HTTP_2
            })
            .uri(if missing == 3 {
                "/any?revision=3"
            } else {
                "/any?revision=2"
            })
            .body(())
            .unwrap();
        if missing != 4 {
            request
                .headers_mut()
                .insert("x-mode", HeaderValue::from_static("preview"));
        }
        request.extensions_mut().insert(if missing == 5 {
            TransportSecurity::Unsecure
        } else {
            TransportSecurity::Https
        });
        assert_eq!(matches(&rule, &request), missing == 0);
    }
}

#[test]
fn pathless_version_rules_and_earlier_generic_routes_are_reachable() {
    let selector = Selector::new()
        .route(version(Version::HTTP_11), "legacy")
        .route(exact_path("/orders"), "path");
    for uri in ["/", "/orders", "/anything"] {
        let request = Request::builder().uri(uri).body(()).unwrap();
        assert_eq!(
            *selector
                .select(&Head::from_request(&request))
                .unwrap()
                .unwrap()
                .target,
            "legacy"
        );
    }
}

#[test]
fn failed_branches_and_negation_cannot_publish_captures() {
    let selector = Selector::new().route(
        path("/{discard}")
            .unwrap()
            .and(exact_path("/never"))
            .or(path("/{also_discard}").unwrap().not())
            .or(path("/{name}").unwrap()),
        "selected",
    );
    let request = Request::builder().uri("/alice").body(()).unwrap();
    let captures = selector
        .select(&Head::from_request(&request))
        .unwrap()
        .unwrap()
        .selection
        .captures;
    assert_eq!(captures.iter().collect::<Vec<_>>(), vec![("name", "alice")]);
}

#[test]
fn conjunction_reports_capture_collisions_and_errors_are_not_negated() {
    let request = Request::builder().uri("/value").body(()).unwrap();
    let duplicate = path("/{id}").unwrap().and(path("/{id}").unwrap());
    assert_eq!(
        duplicate.evaluate(&Head::from_request(&request)),
        Err(MatchError::DuplicateCapture("id".into()))
    );
    assert_eq!(
        secured().not().evaluate(&Head::from_request(&request)),
        Err(MatchError::MissingSecurityContext)
    );
    assert_eq!(
        secured()
            .or(match_fn(|_| true))
            .evaluate(&Head::from_request(&request)),
        Err(MatchError::MissingSecurityContext)
    );
}

#[test]
fn raw_path_and_query_rules_do_not_normalize_or_lose_repetitions() {
    let request = Request::builder()
        .uri("/a%2Fb/?x=1&x=2&space=a+b&encoded=%31&flag&empty=")
        .body(())
        .unwrap();
    assert!(matches(&exact_path("/a%2Fb/"), &request));
    assert!(!matches(&exact_path("/a/b/"), &request));
    assert!(!matches(&exact_path("/a%2Fb"), &request));
    let captures = path("/{value}/")
        .unwrap()
        .evaluate(&Head::from_request(&request))
        .unwrap()
        .unwrap();
    assert_eq!(captures.get("value"), Some("a%2Fb"));
    for matcher in [
        param_any_eq("x", "2"),
        param_eq("space", "a+b"),
        param_eq("encoded", "%31"),
        param_eq("empty", ""),
    ] {
        assert!(matches(&matcher, &request));
    }
    assert!(!matches(&param_eq("x", "2"), &request));
    assert!(!matches(&param_any_eq("encoded", "1"), &request));
    assert!(!matches(&param_any_eq("flag", ""), &request));
    assert!(matches(&param_present("flag"), &request));
    assert!(
        path("/{*rest}")
            .unwrap()
            .evaluate(&Head::from_request(&request))
            .unwrap()
            .is_some()
    );
    assert!(path("/{unfinished").is_err());
}

#[test]
fn param_eq_requires_one_occurrence_like_header_eq() {
    for (query, eq, any_eq) in [
        ("format=csv", true, true),
        ("q=rust&format=csv", true, true),
        ("format=csv&format=csv", false, true),
        ("format=json&format=csv", false, true),
        ("format=csv&format", false, true),
        ("format&format=csv", false, true),
        ("format=csv&format=", false, true),
        ("format=json", false, false),
        ("format", false, false),
        ("formats=csv&format=csv", true, true),
        ("format=csv=1", false, false),
        ("", false, false),
    ] {
        let request = Request::builder()
            .uri(format!("/search?{query}"))
            .body(())
            .unwrap();
        assert_eq!(matches(&param_eq("format", "csv"), &request), eq, "{query}");
        assert_eq!(
            matches(&param_any_eq("format", "csv"), &request),
            any_eq,
            "{query}"
        );
    }
    let no_query = Request::builder().uri("/search").body(()).unwrap();
    assert!(!matches(&param_eq("format", "csv"), &no_query));
    assert!(!matches(&param_present("format"), &no_query));
    // A bare key is one occurrence without a value, so it differs from an empty value.
    let bare = Request::builder().uri("/?flag").body(()).unwrap();
    assert!(!matches(&param_eq("flag", ""), &bare));
    let empty = Request::builder().uri("/?flag=").body(()).unwrap();
    assert!(matches(&param_eq("flag", ""), &empty));
}

#[test]
fn param_bare_requires_one_occurrence_without_an_equals_sign() {
    for (query, expected) in [
        ("debug", true),
        ("q=rust&debug", true),
        ("debug&q=rust", true),
        ("debugger&debug", true),
        ("debug=", false),
        ("debug=1", false),
        ("debug&debug", false),
        ("debug&debug=1", false),
        ("debug=1&debug", false),
        ("Debug", false),
        ("%64ebug", false),
        ("q=debug", false),
        ("debugger", false),
        ("", false),
    ] {
        let request = Request::builder()
            .uri(format!("/search?{query}"))
            .body(())
            .unwrap();
        assert_eq!(matches(&param_bare("debug"), &request), expected, "{query}");
    }
    let no_query = Request::builder().uri("/search").body(()).unwrap();
    assert!(!matches(&param_bare("debug"), &no_query));
}

#[test]
fn raw_headers_preserve_repetition_and_non_utf8() {
    let mut request = Request::new(());
    request
        .headers_mut()
        .append("x-language", HeaderValue::from_static("en"));
    request
        .headers_mut()
        .append("x-language", HeaderValue::from_static("fr"));
    request
        .headers_mut()
        .insert("x-bytes", HeaderValue::from_bytes(&[0xff]).unwrap());
    assert!(!matches(&header_eq("X-Language", "fr").unwrap(), &request));
    assert!(matches(
        &header_any_eq("x-language", "fr").unwrap(),
        &request
    ));
    assert!(matches(&header_eq("x-bytes", [0xff]).unwrap(), &request));
    assert!(matches(&header_present("x-language").unwrap(), &request));
    assert!(header_present("invalid name").is_err());
    assert!(header_eq("valid", b"line\nbreak").is_err());
}

#[test]
fn shortcuts_are_equivalent_and_unknown_security_is_explicit() {
    for method_name in ["GET", "HEAD", "POST", "PUT"] {
        for security in [
            TransportSecurity::Unknown,
            TransportSecurity::Https,
            TransportSecurity::Unsecure,
        ] {
            let mut request = Request::builder().method(method_name).body(()).unwrap();
            request.extensions_mut().insert(security);
            let view = Head::from_request(&request);
            assert_eq!(
                secured_post().evaluate(&view),
                secured().and(post()).evaluate(&view)
            );
            assert_eq!(
                secured_get_and_head().evaluate(&view),
                secured().and(get().or(head())).evaluate(&view)
            );
            assert_eq!(
                get().evaluate(&view).unwrap().is_some(),
                method_name == "GET"
            );
            assert_eq!(
                unsecure().evaluate(&view).unwrap_or(None).is_some(),
                security == TransportSecurity::Unsecure
            );
            if security == TransportSecurity::Unknown {
                assert_eq!(
                    unsecure().evaluate(&view),
                    Err(MatchError::MissingSecurityContext)
                );
                assert_eq!(unsecure().unknown_as_miss().evaluate(&view), Ok(None));
            }
        }
    }
    let request = Request::builder()
        .uri("https://example.test/")
        .header("forwarded", "proto=https")
        .header("x-forwarded-proto", "https")
        .body(())
        .unwrap();
    assert_eq!(
        secured().evaluate(&Head::from_request(&request)),
        Err(MatchError::MissingSecurityContext)
    );
}

#[test]
fn query_method_helper_matches_only_the_exact_query_method() {
    let lower_case = Method::from_bytes(b"query").unwrap();
    assert_ne!(lower_case, Method::QUERY);
    for (verb, expected) in [
        (Method::QUERY, true),
        (Method::GET, false),
        (Method::POST, false),
        (lower_case, false),
    ] {
        let request = Request::builder()
            .method(verb.clone())
            .uri("/reports?q=1")
            .body(())
            .unwrap();
        let view = Head::from_request(&request);
        assert_eq!(
            query().evaluate(&view).unwrap().is_some(),
            expected,
            "{verb}"
        );
        assert_eq!(
            query().evaluate(&view),
            method(Method::QUERY).evaluate(&view),
            "{verb}"
        );
    }

    let routes = Selector::new()
        .route(
            query()
                .and(path("/reports/{id}").unwrap())
                .and(param_eq("q", "1")),
            "query report",
        )
        .route(path("/reports/{id}").unwrap(), "other report");
    for (verb, uri, expected) in [
        ("QUERY", "/reports/7?q=1", Some(("query report", 0))),
        ("QUERY", "/reports/7?q=2", Some(("other report", 1))),
        ("GET", "/reports/7?q=1", Some(("other report", 1))),
        ("query", "/reports/7?q=1", Some(("other report", 1))),
        ("QUERY", "/reports?q=1", None),
        ("QUERY", "/other/7?q=1", None),
    ] {
        let request = Request::builder().method(verb).uri(uri).body(()).unwrap();
        let selected = routes.select(&Head::from_request(&request)).unwrap();
        assert_eq!(
            selected
                .as_ref()
                .map(|selected| (*selected.target, selected.selection.index)),
            expected,
            "{verb} {uri}"
        );
        if let Some(selected) = selected {
            assert_eq!(selected.selection.captures.get("id"), Some("7"));
        }
    }
}

#[test]
fn local_matchers_need_no_send_or_sync_and_short_circuit() {
    let count = Rc::new(Cell::new(0));
    let observed = count.clone();
    let local = match_fn(move |_| {
        observed.set(observed.get() + 1);
        true
    });
    let selector = Selector::new()
        .route(match_fn(|_| false).and(local.clone()), 1)
        .route(local, 2);
    let request = Request::new(());
    assert_eq!(
        *selector
            .select(&Head::from_request(&request))
            .unwrap()
            .unwrap()
            .target,
        2
    );
    assert_eq!(count.get(), 1);
    let custom = try_match_fn(|_| {
        let mut captures = Captures::default();
        captures.insert("id", "local")?;
        Ok(Some(captures))
    });
    assert_eq!(
        custom
            .evaluate(&Head::from_request(&request))
            .unwrap()
            .unwrap()
            .get("id"),
        Some("local")
    );
}

#[test]
fn borrowed_configuration_is_owned_by_registered_matchers() {
    fn configured(path_value: &str, name: &str, value: &str, key: &str) -> Selector<&'static str> {
        Selector::new().route(
            exact_path(path_value)
                .and(header_eq(name, value).unwrap())
                .and(header_any_eq(name, value).unwrap())
                .and(header_present(name).unwrap())
                .and(param_eq(key, value))
                .and(param_any_eq(key, value))
                .and(param_present(key)),
            "configured",
        )
    }
    let routes = {
        let path = String::from("/configured");
        let name = String::from("x-language");
        let value = String::from("fr");
        let key = String::from("language");
        configured(&path, &name, &value, &key)
    };
    let request = Request::builder()
        .uri("/configured?language=fr")
        .header("x-language", "fr")
        .body(())
        .unwrap();
    assert_eq!(
        *routes
            .select(&Head::from_request(&request))
            .unwrap()
            .unwrap()
            .target,
        "configured"
    );
    // The same named type is returned for borrowed and owned arguments.
    let _conditions = [exact_path("/a"), exact_path(String::from("/b"))];
}

#[test]
fn a_thread_safe_selector_preserves_order_and_can_be_shared_with_another_thread() {
    let selector = std::sync::Arc::new(
        warded::SyncSelector::new()
            .route(get().and(exact_path("/shared")), "first")
            .route(exact_path("/shared"), "later"),
    );
    let copy = selector.clone();
    let selected = std::thread::spawn(move || {
        let request = Request::builder().uri("/shared").body(()).unwrap();
        *copy
            .select(&Head::from_request(&request))
            .unwrap()
            .unwrap()
            .target
    })
    .join()
    .unwrap();
    assert_eq!(selected, "first");
}

#[test]
fn raw_presence_and_any_value_helpers_have_negative_cases() {
    let request = Request::builder()
        .uri("/?other=fr")
        .header("x-language", "en")
        .body(())
        .unwrap();
    assert!(!matches(
        &header_any_eq("x-language", "fr").unwrap(),
        &request
    ));
    assert!(!matches(&param_present("language"), &request));
    let (parts, _) = request.into_parts();
    let head = Head::from_parts(&parts);
    assert!(
        header_present("x-language")
            .unwrap()
            .evaluate(&head)
            .unwrap()
            .is_some()
    );
    assert!(
        param_any_eq("other", "fr")
            .evaluate(&head)
            .unwrap()
            .is_some()
    );
}

#[test]
fn pattern_validation_respects_escaped_braces_and_catch_all_names() {
    assert!(path("/{id}/{*id}").is_err());
    assert!(path("/{{id}}/{id}").is_ok());
    assert!(path("/{id}}}/{id}").is_ok());
    assert!(path("/{a{{b}/{a{b}").is_err());
    for invalid in ["", "relative", "/path?query", "/path#fragment"] {
        assert!(path(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn capture_names_with_constraint_syntax_or_whitespace_are_definition_errors() {
    for (pattern, name) in [
        ("/a/{id:[0-9]+}", "id:[0-9]+"),
        ("/a/{id:int}", "id:int"),
        ("/a/{:id}", ":id"),
        ("/a/{ id }", " id "),
        ("/a/{id }", "id "),
        ("/a/{first name}", "first name"),
        ("/a/{id\tx}", "id\tx"),
        ("/a/{id\u{a0}}", "id\u{a0}"),
        ("/a/{id\u{3000}}", "id\u{3000}"),
        ("/files/{*rest path}", "rest path"),
        ("/files/{*rest:.*}", "rest:.*"),
        ("/files/{* rest}", " rest"),
        ("/files/{ *rest}", " *rest"),
        // An escaped closer is part of the name, and the escaped-suffix repair path is checked too.
        ("/a/{id}}:x}", "id}:x"),
        ("/{id:x}{{suffix}}", "id:x"),
        ("/{ok}/{id:x}{{suffix}}", "id:x"),
        // A constraint's own closing brace pairs with the capture's as an escaped `}}`, so the
        // capture stays open to the end of the pattern.
        ("/a/{id:[0-9]{2}}", "id:[0-9]{2}"),
        ("/a/{id:\\d{4}}", "id:\\d{4}"),
        ("/a/{id:[0-9]{1,3}}", "id:[0-9]{1,3}"),
        ("/files/{*rest:.{2}}", "rest:.{2}"),
    ] {
        let error = path(pattern).expect_err(pattern).to_string();
        assert!(
            error.starts_with(&format!("capture name {name:?} contains ':' or whitespace")),
            "{pattern}: {error}"
        );
        assert!(error.contains("Matcher::filter"), "{pattern}: {error}");
    }
    // An unclosed parameter without constraint syntax keeps matchit's own error.
    for pattern in ["/a/{id", "/a/{id}}"] {
        let error = path(pattern).expect_err(pattern).to_string();
        assert!(!error.contains("capture name"), "{pattern}: {error}");
    }
}

#[test]
fn capture_names_without_colons_or_whitespace_and_literal_colons_still_match() {
    let request = |uri: &str| Request::builder().uri(uri).body(()).unwrap();
    for (pattern, uri, name, value) in [
        ("/users/{user-id}", "/users/42", "user-id", "42"),
        ("/users/{user_id}", "/users/42", "user_id", "42"),
        ("/users/{userId.v2}", "/users/42", "userId.v2", "42"),
        ("/users/{é}", "/users/42", "é", "42"),
        ("/users/{用户}", "/users/42", "用户", "42"),
        ("/files/{*rest_path}", "/files/a/b", "rest_path", "a/b"),
        // Escaped braces are literal text, so a colon or space inside them is not a name.
        ("/{{id:x}}/{id}", "/{id:x}/42", "id", "42"),
        // A colon outside braces is literal text, also beside a parameter.
        (
            "/articles/{slug}:edit",
            "/articles/hello:edit",
            "slug",
            "hello",
        ),
    ] {
        let matcher = path(pattern).unwrap_or_else(|error| panic!("{pattern}: {error}"));
        let captures = matcher
            .evaluate(&Head::from_request(&request(uri)))
            .unwrap()
            .unwrap_or_else(|| panic!("{pattern} missed {uri}"));
        assert_eq!(
            captures.iter().collect::<Vec<_>>(),
            [(name, value)],
            "{pattern}"
        );
    }
    // A URI cannot hold a space, but an escaped literal may.
    assert!(path("/{{a b}}/{id}").is_ok());

    // Other routers' parameter syntax outside braces is literal text, not a parameter.
    let slug = path("/articles/:slug").unwrap();
    assert!(matches(&slug, &request("/articles/:slug")));
    assert!(!matches(&slug, &request("/articles/hello")));
    let rest = path("/files/*rest").unwrap();
    assert!(matches(&rest, &request("/files/*rest")));
    assert!(!matches(&rest, &request("/files/css/site.css")));
}

#[test]
fn decoded_capture_names_agree_with_matchit_across_brace_and_catch_all_cases() {
    for first in ["id", "id}}", "a{{b", "a{b", "é"] {
        for second in ["id", "id}}", "a{{b", "a{b", "é"] {
            for catch_all in [false, true] {
                let marker = if catch_all { "*" } else { "" };
                let pattern = format!("/{{{first}}}/{{{marker}{second}}}");
                let mut reference = matchit::Router::new();
                reference.insert(pattern.clone(), ()).unwrap();
                let found = reference.at("/one/two").unwrap();
                let names: Vec<_> = found.params.iter().map(|(name, _)| name).collect();
                assert_eq!(names.len(), 2, "{pattern}");
                let rule = path(&pattern);
                assert_eq!(rule.is_err(), names[0] == names[1], "{pattern}: {names:?}");
                if let Ok(rule) = rule {
                    let request = Request::builder().uri("/one/two").body(()).unwrap();
                    let captures = rule
                        .evaluate(&Head::from_request(&request))
                        .unwrap()
                        .unwrap();
                    for (name, value) in found.params.iter() {
                        assert_eq!(captures.get(name), Some(value), "{pattern}");
                    }
                }
            }
        }
    }
}

#[test]
fn strict_context_errors_follow_documented_short_circuit_order() {
    let request = Request::builder().uri("/public").body(()).unwrap();
    let head = Head::from_request(&request);
    assert!(matches!(
        secured().and(exact_path("/admin")).evaluate(&head),
        Err(MatchError::MissingSecurityContext)
    ));
    assert!(
        exact_path("/admin")
            .and(secured())
            .evaluate(&head)
            .unwrap()
            .is_none()
    );
    assert!(
        secured()
            .unknown_as_miss()
            .not()
            .evaluate(&head)
            .unwrap()
            .is_some()
    );
}
