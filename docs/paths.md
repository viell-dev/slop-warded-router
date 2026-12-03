---
description: "Match exact paths and patterns with named captures, accept other spellings of a path, refine captured values with filter, and translate other routers' path syntax."
---

# Paths and captures

Warded has two path conditions. `exact_path` compares the whole path with one string. `path`
compiles a pattern with named parameters, such as `/users/{id}`, and captures the parts of the path
they match. Both compare the path exactly as it arrived, without decoding or cleaning it.

## Exact paths

`exact_path("/orders")` matches the path `/orders` and nothing else: not `/orders/`, not `/Orders`
and not `/orders%2F`. The query string is not part of the path, so `/orders?page=2` matches too.
It accepts any string, including one read from configuration. To accept other spellings as well,
see [accept other spellings of a path](#accept-other-spellings-of-a-path).

## Patterns and captures

A pattern is a path with parameters in braces:

- `{name}` matches one non-empty segment, or part of one, up to the next `/`. A segment can
  hold one parameter with literal text around it, as in `/media/{name}.png`.
- `{*name}` is a catch-all that matches the non-empty rest of the path, including `/`. It must end
  the pattern.
- `{{` and `}}` stand for literal `{` and `}`.
- A name is the text between the braces. It cannot contain `:` or whitespace, because a
  parameter takes no type or pattern; see [syntax from other routers](#syntax-from-other-routers).

The selected route's captures are in `selection.captures`, and a `Router` also adds them to the
request's extensions as `Captures`:

```rust
use http::Request;
use std::error::Error;
use warded::{
    Captures, Head, Matcher, Selector,
    matchers::{get, path},
};

/// Select a route for a GET request and return its target with its captures.
fn select(
    routes: &Selector<&'static str>,
    uri: &str,
) -> Result<Option<(&'static str, Captures)>, Box<dyn Error>> {
    let request = Request::builder().uri(uri).body(())?;
    let selected = routes.select(&Head::from_request(&request))?;
    Ok(selected.map(|selected| (*selected.target, selected.selection.captures)))
}

fn main() -> Result<(), Box<dyn Error>> {
    let routes = Selector::new()
        .route(get().and(path("/users/{id}")?), "user")
        .route(get().and(path("/users/{id}/posts/{post}")?), "post")
        .route(get().and(path("/media/{name}.png")?), "image")
        .route(get().and(path("/files/{*rest}")?), "file");

    let (target, captures) = select(&routes, "/users/42/posts/7")?.expect("a route matches");
    assert_eq!(target, "post");
    assert_eq!(captures.get("id"), Some("42"));
    assert_eq!(captures.get("post"), Some("7"));

    let (target, captures) = select(&routes, "/media/logo.png")?.expect("a route matches");
    assert_eq!(target, "image");
    assert_eq!(captures.get("name"), Some("logo"));

    let (target, captures) = select(&routes, "/files/css/site.css")?.expect("a route matches");
    assert_eq!(target, "file");
    assert_eq!(captures.get("rest"), Some("css/site.css"));

    // Parameters never match an empty segment, and the trailing slash matters.
    for uri in ["/users/", "/users/42/", "/files/", "/media/.png"] {
        assert!(select(&routes, uri)?.is_none(), "{uri}");
    }
    Ok(())
}
```

Captures are owned strings in name order. Read one with `captures.get("id")`, which returns
`Option<&str>`, or iterate with `captures.iter()`.

## Raw paths

Warded matches the path the HTTP stack delivered, byte for byte:

- Percent escapes stay encoded. `/users/caf%C3%A9` captures `caf%C3%A9`, and `/a%2Fb` is one
  segment, not two.
- Letter case is significant: `/Users/42` does not match `/users/{id}`.
- Dot segments and repeated slashes are not removed: `/users/../admin` is not `/admin`.
- Nothing redirects or rewrites. A request for `/orders/` does not reach `/orders`; to accept
  both, see [accept other spellings of a path](#accept-other-spellings-of-a-path).
- Write a pattern's literal text as clients send it. Browsers' `fetch`, Node's `fetch` and most
  HTTP libraries percent-encode spaces, `"`, `<`, `>`, `` ` ``, `{`, `}` and every non-ASCII
  character in a path before sending it, as the [URL
  Standard](https://url.spec.whatwg.org/#path-percent-encode-set) says. For them,
  `exact_path("/caf%C3%A9")` matches where `exact_path("/café")` does not, and `/templates/{name}`
  arrives as `/templates/%7Bname%7D`, which `path("/templates/{{name}}")` does not match. The
  doubled braces match only clients that send the braces as they are.

```rust
use http::Request;
use warded::{
    Head, Matcher,
    matchers::{exact_path, path},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let user = path("/users/{id}")?;
    let request = Request::builder().uri("/users/caf%C3%A9").body(())?;
    let captures = user
        .evaluate(&Head::from_request(&request))?
        .expect("one encoded segment matches");
    assert_eq!(captures.get("id"), Some("caf%C3%A9"));

    for uri in ["/Users/42", "/users/a/b", "/users/../admin"] {
        let request = Request::builder().uri(uri).body(())?;
        assert!(
            user.evaluate(&Head::from_request(&request))?.is_none(),
            "{uri}"
        );
    }

    let admin = exact_path("/admin");
    let request = Request::builder().uri("/%61dmin").body(())?;
    assert!(admin.evaluate(&Head::from_request(&request))?.is_none());
    Ok(())
}
```

Decode captured values in your handler if you need text, and decide there how to treat an encoded
`/`. Because a destination may decode or normalize the path differently, raw path conditions are
not an access control. A route that excludes `/admin` does not exclude `/%61dmin`, which a
destination may decode to `/admin`; check authorization in the destination.

## Accept other spellings of a path

Because Warded compares the raw path, `/orders/` and `/orders` are different requests. To accept
both, change the path before Warded sees it, with a Tower layer around the `Router`. The route and
the destination then see the same path. A route condition that tolerated the difference could not
promise that: a mounted Axum router, a file service or a handler that reads the path would still
get `/orders/`.

### Trailing slashes

`NormalizePathLayer` from [`tower-http`](https://docs.rs/tower-http) removes trailing slashes
before the request reaches the router. The example uses it besides the crates listed under [Tower
and Axum](./tower.md#dependencies):

```toml
[dependencies]
tower-http = { version = "0.7", features = ["normalize-path"] }
```

```rust
use axum::{
    body::Body,
    http::{Request, StatusCode},
    routing::any,
};
use tower::{Layer, ServiceExt};
use tower_http::normalize_path::NormalizePathLayer;
use warded::{
    Matcher, Router,
    matchers::{exact_path, get},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let routes = Router::new().route(get().and(exact_path("/orders")), any(|| async { "orders" }));
    // The layer turns /orders/ into /orders before the router selects a route.
    let app = NormalizePathLayer::trim_trailing_slash().layer(routes);

    let status = |uri: &str| {
        let app = app.clone();
        let request = Request::builder().uri(uri).body(Body::empty());
        async move { Ok::<_, Box<dyn std::error::Error>>(app.oneshot(request?).await?.status()) }
    };
    for uri in [
        "/orders",
        "/orders/",
        "/orders//",
        "//orders",
        "/orders/?page=2",
    ] {
        assert_eq!(status(uri).await?, StatusCode::OK, "{uri}");
    }
    // Only slashes change: letter case still matters.
    assert_eq!(status("/Orders").await?, StatusCode::NOT_FOUND);
    Ok(())
}
```

`append_trailing_slash()` does the opposite, for a site whose paths end in `/`; declare the routes
with the slash then. In an Axum application, wrap the Warded router in the layer before you pass
it to `fallback_service`.

The layer changes the path that captures see too. Under `trim_trailing_slash()`, a request for
`/files/css/` reaches `path("/files/{*rest}")` with `rest` set to `css`.

### Redirect instead

Rewriting keeps both spellings working. A redirect sends the client to one spelling instead. That
matters for web pages: a relative link such as `items` resolves to `/orders/items` under
`/orders/` but to `/items` under `/orders`, and caches and search engines see one address for the
page. Declare a redirect route after the other routes, so that a path a route accepts as written
is still served, and only otherwise unmatched spellings are redirected:

```rust
use axum::{
    body::Body,
    http::{Request, StatusCode, Uri, header::LOCATION},
    response::Redirect,
    routing::any,
};
use tower::ServiceExt;
use warded::{
    Head, Matcher, Router, match_fn,
    matchers::{exact_path, get, head, post},
};

/// A path to redirect: it ends in a slash, is not `/` itself, and contains no backslash.
fn redirectable() -> impl Matcher + Clone {
    match_fn(|request: &Head<'_>| {
        let path = request.uri().path();
        // Browsers read `\` in a location as `/`, so redirecting `/\example.com/` to
        // `/\example.com` would send them to another host. Such paths get no redirect.
        path.len() > 1 && path.ends_with('/') && !path.contains('\\')
    })
}

/// The path without its trailing slashes, with the query.
fn canonical(uri: &Uri) -> String {
    // Trimming both ends also turns a leading `//` into `/`. Browsers read a location that
    // starts with `//` as another host, so `//example.com/` must not redirect there.
    let path = format!("/{}", uri.path().trim_matches('/'));
    match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path,
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let routes = Router::new()
        .route(get().and(exact_path("/orders")), any(|| async { "orders" }))
        .route(
            post().and(exact_path("/orders")),
            any(|| async { "created" }),
        )
        // Last, and only for GET and HEAD: other methods keep the spelling they used.
        .route(
            get().or(head()).and(redirectable()),
            any(|uri: Uri| async move { Redirect::permanent(&canonical(&uri)) }),
        );

    let send = |method: &str, uri: &str| {
        let routes = routes.clone();
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty());
        async move { Ok::<_, Box<dyn std::error::Error>>(routes.oneshot(request?).await?) }
    };

    let response = send("GET", "/orders/?page=2").await?;
    assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(response.headers()[LOCATION], "/orders?page=2");

    // The location stays on this host.
    let response = send("GET", "//example.com/").await?;
    assert_eq!(response.headers()[LOCATION], "/example.com");
    // A backslash would act as a slash in the location, so these reach no route.
    for uri in ["/\\example.com/", "//\\example.com/", "/orders\\/"] {
        assert_eq!(send("GET", uri).await?.status(), StatusCode::NOT_FOUND);
    }

    // A POST to the other spelling reaches no route.
    assert_eq!(
        send("POST", "/orders/").await?.status(),
        StatusCode::NOT_FOUND
    );
    Ok(())
}
```

A redirect built from the request's path must stay on your site. Browsers read a location that
starts with `//` as another host, and they read `\` as `/`, so `/\example.com` leads to
`example.com` too. The example trims every leading slash and gives no redirect to a path that
contains a backslash; keep both rules if you change how the location is built.

308 Permanent Redirect keeps the method and body, but clients of an API may not follow redirects
at all, which is why the example redirects only GET and HEAD. Rewriting suits an API better.

### Other spellings

The other differences listed under [raw paths](#raw-paths) are not all safe to fold:

- **Repeated slashes.** `trim_trailing_slash()` also removes repeated slashes at the start and the
  end, as the first example shows. Repeated slashes inside a path, as in `/orders//42`, stay; fold
  them in a layer of your own if your application needs to.
- **Letter case.** Paths are case-sensitive ([RFC 3986 section
  6.2.2.1](https://www.rfc-editor.org/rfc/rfc3986#section-6.2.2.1)), so `/Orders` and `/orders`
  can name different resources. Accept another case only where the application means it, for
  example with a `match_fn` on one route that compares with `eq_ignore_ascii_case`.
- **Percent escapes.** An escape of an unreserved character, which is a letter, a digit, `-`, `.`,
  `_` or `~`, means the same as the character, so `/%61dmin` is `/admin` ([RFC 3986 section
  6.2.2.2](https://www.rfc-editor.org/rfc/rfc3986#section-6.2.2.2)). Other escapes change the
  meaning when decoded: `/a%2Fb` is one segment, and decoding it would make two. A layer that
  decodes only unreserved escapes is safe; `NormalizePathLayer` does not do this.
- **Dot segments.** Browsers remove `.` and `..` segments, including [encoded
  ones](https://url.spec.whatwg.org/#double-dot-path-segment) such as `%2e%2e`, before they send a
  request. A request that still contains them comes from another kind of
  client. Refuse it, for example with a first route that answers 400, rather than resolving it: a
  resolved `..` can reach a path that a route condition never saw.

## Refine captures with `filter`

Two routes can share a pattern and differ in what the captured value looks like. `filter` adds a
condition on a matcher's captures. It runs only after the matcher succeeds; returning `false` is an
ordinary miss, so selection continues with the next route:

```rust
use http::Request;
use std::str::FromStr;
use warded::{
    Head, Matcher, Selector,
    matchers::{get, path},
};

/// A user id: one or more ASCII digits that fit in a u64.
struct UserId(u64);

impl FromStr for UserId {
    type Err = ();

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(());
        }
        raw.parse().map(Self).map_err(|_| ())
    }
}

fn is_username(raw: &str) -> bool {
    let mut bytes = raw.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let routes = Selector::new()
        .route(
            get().and(path("/users/{id}")?.filter(|captures| {
                captures
                    .get("id")
                    .is_some_and(|raw| raw.parse::<UserId>().is_ok())
            })),
            "user by id",
        )
        .route(
            get().and(
                path("/users/{name}")?
                    .filter(|captures| captures.get("name").is_some_and(is_username)),
            ),
            "user by name",
        );

    let select = |uri: &str| -> Result<_, Box<dyn std::error::Error>> {
        let request = Request::builder().uri(uri).body(())?;
        let selected = routes.select(&Head::from_request(&request))?;
        Ok(selected.map(|selected| *selected.target))
    };
    assert_eq!(select("/users/42")?, Some("user by id"));
    assert_eq!(select("/users/alice_7")?, Some("user by name"));
    // Neither: too large for a u64, and not a username either.
    assert_eq!(select("/users/18446744073709551616")?, None);
    assert_eq!(select("/users/-1")?, None);
    Ok(())
}
```

These rules are your application's policy; Warded gives no route priority to numbers or any other
kind of value. The rules for `filter`:

- The predicate receives the raw captured strings. A parsed value is not kept, so parse it again
  in the handler, or keep the parsing in one function as `UserId` does here.
- A predicate sees only the captures of the matcher it wraps. To compare captures from several
  matchers, call `filter` on their combination, such as `a.and(b).filter(...)`.
- `captures.get` returns `None` for a name the matcher does not capture. Decide what that means,
  as `is_some_and` does above by rejecting it.
- If the wrapped matcher returns an error, the predicate does not run and the error propagates.
- A predicate can use a precompiled regular expression or any other bounded check. Keep it free of
  side effects: it runs for every request that reaches the route.

## Syntax from other routers

Routers write parameters in different ways, and Warded reads only its own braces. Outside braces,
`:` and `*` are ordinary characters, so `/articles/:slug` is a literal path that matches only a
request for `/articles/:slug`, and `/files/*rest` matches only `/files/*rest`. Angle brackets are
ordinary characters too, so `/users/<id>` and `/users/<int:id>` are literal paths as well. Write
`/articles/{slug}`, `/files/{*rest}` and `/users/{id}` instead.

Inside braces, everything is the parameter's name. Warded has no constraint syntax, such as
`{id:[0-9]+}` or `{id:int}`, so a name containing `:` or whitespace is a definition error rather
than a parameter that would match any value. Write `{id}` and check the value with
[`filter`](#refine-captures-with-filter):

```rust
use http::Request;
use std::error::Error;
use warded::{Head, Matcher, matchers::path};

/// Whether the matcher accepts a request for this URI.
fn accepts(matcher: &impl Matcher, uri: &str) -> Result<bool, Box<dyn Error>> {
    let request = Request::builder().uri(uri).body(())?;
    Ok(matcher.evaluate(&Head::from_request(&request))?.is_some())
}

fn main() -> Result<(), Box<dyn Error>> {
    // `:slug` and `*rest` are literal text, not parameters.
    let literal = path("/articles/:slug")?;
    assert!(!accepts(&literal, "/articles/hello")?);
    assert!(accepts(&literal, "/articles/:slug")?);
    assert!(!accepts(&path("/files/*rest")?, "/files/css/site.css")?);
    assert!(!accepts(&path("/users/<id>")?, "/users/42")?);
    assert!(!accepts(&path("/users/<int:id>")?, "/users/42")?);

    // Braces declare the parameters.
    assert!(accepts(&path("/articles/{slug}")?, "/articles/hello")?);
    assert!(accepts(&path("/files/{*rest}")?, "/files/css/site.css")?);

    // A constraint or a space inside the braces is an error when the route is built.
    let error = path("/users/{id:[0-9]+}").expect_err("a constraint is not part of a name");
    assert!(error.to_string().contains("Matcher::filter"));
    assert!(path("/users/{id:int}").is_err());
    assert!(path("/users/{ id }").is_err());
    let error = path("/users/{id:\\d{4}}").expect_err("a constraint with braces is an error too");
    assert!(error.to_string().contains("Matcher::filter"));

    // The constraint as a filter on the raw value.
    let user = path("/users/{id}")?.filter(|captures| {
        captures
            .get("id")
            .is_some_and(|id| id.bytes().all(|byte| byte.is_ascii_digit()))
    });
    assert!(accepts(&user, "/users/42")?);
    assert!(!accepts(&user, "/users/alice")?);
    Ok(())
}
```

A parameter never matches an empty segment, so the filter needs no separate check for an empty
value. Names can still use characters such as `-`, `_`, `.` and non-ASCII letters, as in
`{user-id}` or `{é}`.

## Pattern rules and limits

Patterns are checked when you call `path`, which returns a `DefinitionError` for:

- a pattern that does not start with `/`, or that contains `?` or `#`;
- an unclosed `{` or an unmatched `}`;
- a parameter name containing `:` or whitespace, such as `{id:[0-9]+}` or `{ id }`;
- two parameters with the same name, including a catch-all;
- a catch-all that is not at the end of the pattern;
- more than one parameter in a segment, such as `/{from}-{to}`;
- more than 25 ordinary parameters. A final catch-all does not count toward the limit.

```rust
use warded::matchers::path;

fn main() {
    for invalid in [
        "users/{id}",
        "/search?q={term}",
        "/users/{id",
        "/users/id}",
        "/users/{id:[0-9]+}",
        "/users/{ id }",
        "/files/{*rest path}",
        "/users/{id}/{*id}",
        "/files/{*rest}/edit",
        "/{from}-{to}",
    ] {
        assert!(path(invalid).is_err(), "{invalid}");
    }
    // Doubled braces are literals, also directly after a parameter.
    assert!(path("/templates/{{name}}").is_ok());
    assert!(path("/{id}{{x}}").is_ok());
}
```

Each pattern is compiled separately and tried in declaration order like any other condition, so a
literal route does not automatically win over a parameter route; whichever is declared first and
matches is selected. [Troubleshooting](./troubleshooting.md#definition-errors) lists the error
messages.
