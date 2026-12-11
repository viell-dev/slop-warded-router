//! Primitive matchers and optional common compositions.

use crate::{Captures, Head, MatchError, MatchResult, Matcher, TransportSecurity, match_fn};
use http::{
    Method, Version,
    header::{HeaderName, HeaderValue},
};
use std::{collections::BTreeSet, fmt};

/// A malformed static route, header, or negotiation definition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DefinitionError(pub(crate) String);
impl fmt::Display for DefinitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for DefinitionError {}

/// Match the exact method, with no path or implicit HEAD condition.
pub fn method(method: Method) -> impl Matcher + Clone {
    match_fn(move |head| head.method() == method)
}
/// Match the HTTP version observed by the application server.
pub fn version(version: Version) -> impl Matcher + Clone {
    match_fn(move |head| head.version() == version)
}

macro_rules! method_helpers {
    ($($name:ident=>$method:ident),+ $(,)?)=> {$(
        #[doc=concat!("Match only the `",stringify!($method),"` method; no path is required.")]
        pub fn $name()->impl Matcher + Clone { method(Method::$method) }
    )+};
}
method_helpers!(get=>GET,head=>HEAD,post=>POST,put=>PUT,patch=>PATCH,delete=>DELETE,options=>OPTIONS,connect=>CONNECT,trace=>TRACE,query=>QUERY);

/// A condition on explicitly supplied transport security.
///
/// The server or a middleware supplies the context as a [`TransportSecurity`] in the request's
/// extensions. When none was supplied, the security is [`TransportSecurity::Unknown`], and the
/// condition fails with [`MatchError::MissingSecurityContext`], which stops selection. Call
/// [`unknown_as_miss`](Self::unknown_as_miss) to make unknown security an ordinary miss instead.
#[derive(Clone, Copy, Debug)]
pub struct SecurityMatcher {
    required: TransportSecurity,
    unknown_is_miss: bool,
}
impl SecurityMatcher {
    /// Treat missing security context as an ordinary mismatch instead of an error.
    #[must_use]
    pub fn unknown_as_miss(mut self) -> Self {
        self.unknown_is_miss = true;
        self
    }
}
impl Matcher for SecurityMatcher {
    fn evaluate(&self, head: &Head<'_>) -> MatchResult {
        if head.security() == TransportSecurity::Unknown {
            return if self.unknown_is_miss {
                Ok(None)
            } else {
                Err(MatchError::MissingSecurityContext)
            };
        }
        Ok((head.security() == self.required).then(Captures::default))
    }
}
/// Match known HTTPS. This is not an authentication or authorization check.
///
/// Without supplied context this fails with [`MatchError::MissingSecurityContext`] instead of
/// missing; see [`SecurityMatcher`].
pub fn secured() -> SecurityMatcher {
    SecurityMatcher {
        required: TransportSecurity::Https,
        unknown_is_miss: false,
    }
}
/// Match known non-HTTPS. Unknown security is not interpreted as cleartext.
///
/// Without supplied context this fails with [`MatchError::MissingSecurityContext`] instead of
/// missing; see [`SecurityMatcher`].
pub fn unsecure() -> SecurityMatcher {
    SecurityMatcher {
        required: TransportSecurity::Unsecure,
        unknown_is_miss: false,
    }
}
/// An optional shorthand for `secured().and(post())`.
pub fn secured_post() -> impl Matcher + Clone {
    secured().and(post())
}
/// An optional shorthand for `secured().and(get().or(head()))`.
///
/// This changes applicability only. HEAD response-body rules belong to the HTTP stack.
pub fn secured_get_and_head() -> impl Matcher + Clone {
    secured().and(get().or(head()))
}

/// Match the URI path exactly, without decoding or slash normalization.
pub fn exact_path(path: impl Into<String>) -> ExactPath {
    ExactPath(path.into())
}

/// An owned, exact raw path condition, including paths read from configuration.
#[derive(Clone, Debug)]
pub struct ExactPath(String);

impl Matcher for ExactPath {
    fn evaluate(&self, head: &Head<'_>) -> MatchResult {
        Ok((head.uri().path() == self.0).then(Captures::default))
    }
}

/// A compiled path pattern, evaluated independently of all other route patterns.
#[derive(Clone, Debug)]
pub struct PathMatcher {
    router: matchit::Router<()>,
    // Declared names for placeholder parameters, in ascending order of their
    // position in matchit's parameter list. Usually empty.
    renamed: Box<[(usize, String)]>,
}
impl Matcher for PathMatcher {
    fn evaluate(&self, head: &Head<'_>) -> MatchResult {
        let Ok(found) = self.router.at(head.uri().path()) else {
            return Ok(None);
        };
        let mut captures = Captures::default();
        let mut renamed = self.renamed.iter().peekable();
        for (index, (name, value)) in found.params.iter().enumerate() {
            let name = renamed
                .next_if(|(position, _)| *position == index)
                .map_or(name, |(_, declared)| declared.as_str());
            captures.insert(name, value)?;
        }
        Ok(Some(captures))
    }
}
/// Match a path pattern such as `/orders/{id}` or `/assets/{*rest}`, capturing its parameters.
///
/// `{name}` captures one segment, or part of one, and a final `{*name}` captures the rest of
/// the path. `{{` and `}}` are literal braces, also directly after a parameter. Captured values
/// keep their raw percent encoding.
///
/// A capture name cannot contain `:` or whitespace. Captures take no type or pattern
/// constraint, so constraint syntax from other routers, such as `{id:[0-9]+}`, is a definition
/// error; check a captured value with [`Matcher::filter`] instead. Outside braces, `:` and `*`
/// are literal text: `/articles/:slug` matches only that exact path.
///
/// Each route compiles its own pattern, so a static path in a later route never takes
/// precedence over an earlier route; declaration order decides. At most 25 ordinary parameters
/// are supported, and a final catch-all does not count toward that limit. A pattern beyond it
/// returns a definition error.
///
/// ```
/// use warded::matchers::path;
///
/// assert!(path("/users/{id}").is_ok());
/// assert!(path("/users/{id:[0-9]+}").is_err());
/// assert!(path("/users/{ id }").is_err());
/// ```
pub fn path(pattern: impl Into<String>) -> Result<PathMatcher, DefinitionError> {
    let pattern = pattern.into();
    if !pattern.starts_with('/') || pattern.contains(['?', '#']) {
        return Err(DefinitionError(
            "a path pattern must start with / and contain no query or fragment".into(),
        ));
    }
    // Preflight before insertion: matchit 0.9.2's normalize_params panics on its
    // 26th ordinary parameter. Catch-alls are not normalized. Revisit this guard
    // when adopting an upstream version that returns an error or lifts the limit.
    // Check decoded capture names and unmatched closers on the declared pattern.
    // Names also exclude ':' and whitespace, which matchit would accept.
    // The closer check began as containment for the escape-marker defect below;
    // the placeholder repair now avoids that defect, so it is defence in depth.
    // matchit remains responsible for validating the name and pattern grammar.
    let mut names = BTreeSet::new();
    let mut ordinary_parameters = 0;
    let mut chars = pattern.char_indices().peekable();
    let mut capture: Option<(usize, String)> = None;
    let mut repairs = Vec::new();
    // Other routers' constraint syntax, such as `{id:[0-9]+}` or `{id:int}`, would otherwise
    // become part of the name and match any value.
    let constrained = |name: &str| {
        let declared = name.strip_prefix('*').unwrap_or(name);
        (declared.contains(':') || declared.chars().any(char::is_whitespace)).then(|| {
            DefinitionError(format!(
                "capture name {declared:?} contains ':' or whitespace; captures take no type or \
                 pattern constraint, so check the value with Matcher::filter",
            ))
        })
    };
    while let Some((offset, character)) = chars.next() {
        let escaped = matches!(character, '{' | '}')
            && chars.peek().is_some_and(|&(_, next)| next == character);
        if escaped {
            chars.next();
        }
        match (capture.as_mut(), character, escaped) {
            (Some((start, name)), '}', false) => {
                if let Some(error) = constrained(name) {
                    return Err(error);
                }
                let catch_all = name.starts_with('*');
                if !catch_all {
                    ordinary_parameters += 1;
                    if ordinary_parameters > 25 {
                        return Err(DefinitionError(
                            "path patterns support at most 25 ordinary named parameters".into(),
                        ));
                    }
                }
                let name = name.strip_prefix('*').unwrap_or(name).to_owned();
                if !names.insert(name.clone()) {
                    return Err(DefinitionError(format!("duplicate capture name: {name}")));
                }
                let end = offset + 1;
                // In matchit 0.9.2, a length-changing splice fails to move an
                // escaped opener exactly at the end of the parameter.
                if !catch_all && name.len() != 1 && pattern[end..].starts_with("{{") {
                    repairs.push((*start..end, names.len() - 1, name));
                }
                capture = None;
            }
            (Some((_, name)), character, _) => name.push(character),
            (None, '{', false) => capture = Some((offset, String::new())),
            (None, '}', false) => {
                return Err(DefinitionError(
                    "unmatched closing brace in path pattern".into(),
                ));
            }
            _ => {}
        }
    }
    // A constraint with its own braces, such as `{id:[0-9]{2}}`, leaves the capture open,
    // because its `}}` reads as an escaped brace. Name the constraint rather than leaving
    // matchit's generic error about the unclosed parameter.
    if let Some(error) = capture.as_ref().and_then(|(_, name)| constrained(name)) {
        return Err(error);
    }
    let invalid_pattern = |error| DefinitionError(format!("{pattern:?}: {error}"));
    let mut router = matchit::Router::new();
    if repairs.is_empty() {
        router
            .insert(pattern.as_str(), ())
            .map_err(invalid_pattern)?;
        return Ok(PathMatcher {
            router,
            renamed: Box::default(),
        });
    }

    let mut rewritten = String::with_capacity(pattern.len());
    let mut original_names = Vec::with_capacity(repairs.len());
    let mut copied = 0;
    for (range, index, name) in repairs {
        // Let matchit validate the original name in isolation before replacing
        // it. With no suffix here, normalization cannot lose an escape marker.
        matchit::Router::new()
            .insert(format!("/{}", &pattern[range.clone()]), ())
            .map_err(invalid_pattern)?;
        rewritten.push_str(&pattern[copied..range.start]);
        rewritten.push_str("{a}");
        copied = range.end;
        original_names.push((index, name));
    }
    rewritten.push_str(&pattern[copied..]);
    router.insert(rewritten, ()).map_err(invalid_pattern)?;
    Ok(PathMatcher {
        router,
        renamed: original_names.into_boxed_slice(),
    })
}

fn header_definition(
    name: &str,
    value: &[u8],
) -> Result<(HeaderName, HeaderValue), DefinitionError> {
    Ok((
        HeaderName::try_from(name).map_err(|e| DefinitionError(e.to_string()))?,
        HeaderValue::from_bytes(value).map_err(|e| DefinitionError(e.to_string()))?,
    ))
}
/// Require exactly one field value, equal to the requested bytes.
///
/// Header names are case insensitive. Repeated fields miss, even when equal.
pub fn header_eq(name: &str, value: impl AsRef<[u8]>) -> Result<HeaderMatcher, DefinitionError> {
    let (name, value) = header_definition(name, value.as_ref())?;
    Ok(HeaderMatcher {
        name,
        condition: HeaderCondition::ExactlyOne(value),
    })
}
/// Require at least one exact raw value among possibly repeated fields.
pub fn header_any_eq(
    name: &str,
    value: impl AsRef<[u8]>,
) -> Result<HeaderMatcher, DefinitionError> {
    let (name, value) = header_definition(name, value.as_ref())?;
    Ok(HeaderMatcher {
        name,
        condition: HeaderCondition::Any(value),
    })
}
/// Match field presence without interpreting its values.
pub fn header_present(name: &str) -> Result<HeaderMatcher, DefinitionError> {
    let name = HeaderName::try_from(name).map_err(|e| DefinitionError(e.to_string()))?;
    Ok(HeaderMatcher {
        name,
        condition: HeaderCondition::Present,
    })
}

/// An owned condition on one raw header field.
#[derive(Clone, Debug)]
pub struct HeaderMatcher {
    name: HeaderName,
    condition: HeaderCondition,
}

#[derive(Clone, Debug)]
enum HeaderCondition {
    ExactlyOne(HeaderValue),
    Any(HeaderValue),
    Present,
}

impl Matcher for HeaderMatcher {
    fn evaluate(&self, head: &Head<'_>) -> MatchResult {
        let matched = match &self.condition {
            HeaderCondition::ExactlyOne(value) => {
                let mut values = head.headers().get_all(&self.name).iter();
                values.next() == Some(value) && values.next().is_none()
            }
            HeaderCondition::Any(value) => head
                .headers()
                .get_all(&self.name)
                .iter()
                .any(|v| v == value),
            HeaderCondition::Present => head.headers().contains_key(&self.name),
        };
        Ok(matched.then(Captures::default))
    }
}

/// Require the URI query-string key exactly once, as the raw pair `key=value`.
///
/// The query string is split on `&`, and each piece at its first `=`. Nothing is decoded: `+`
/// stays a plus and `%31` stays encoded. A repeated key misses, even when every copy has this
/// value, and so does a bare `key` beside the pair. Use [`param_any_eq`] when the key may repeat.
/// This reads the URI, not the request method: [`query()`] matches the QUERY method.
pub fn param_eq(key: impl Into<String>, value: impl Into<String>) -> ParamMatcher {
    ParamMatcher {
        key: key.into(),
        condition: ParamCondition::ExactlyOne(value.into()),
    }
}
/// Require at least one raw `key=value` pair among possibly repeated query-string keys.
///
/// Pieces are split and compared as for [`param_eq`]. A bare `key` does not equal `key=` with an
/// empty value.
pub fn param_any_eq(key: impl Into<String>, value: impl Into<String>) -> ParamMatcher {
    ParamMatcher {
        key: key.into(),
        condition: ParamCondition::Any(value.into()),
    }
}
/// Require the URI query-string key exactly once, as a bare flag without `=`.
///
/// Pieces are split and compared as for [`param_eq`], so `?debug` matches `param_bare("debug")`.
/// `?debug=` and `?debug=1` miss, and so does a repeated key, even when every copy is bare.
///
/// ```
/// use http::Request;
/// use warded::{Head, Matcher, matchers::param_bare};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let debug = param_bare("debug");
/// for (uri, expected) in [("/?debug", true), ("/?debug=1", false), ("/?debug&debug=0", false)] {
///     let request = Request::builder().uri(uri).body(())?;
///     assert_eq!(debug.evaluate(&Head::from_request(&request))?.is_some(), expected);
/// }
/// # Ok(())
/// # }
/// ```
pub fn param_bare(key: impl Into<String>) -> ParamMatcher {
    ParamMatcher {
        key: key.into(),
        condition: ParamCondition::Bare,
    }
}
/// Match a raw URI query-string key, whether a bare flag or a `key=value` pair.
///
/// Use [`param_bare`] to match only the flag.
pub fn param_present(key: impl Into<String>) -> ParamMatcher {
    ParamMatcher {
        key: key.into(),
        condition: ParamCondition::Present,
    }
}

/// An owned condition on one raw URI query-string key.
#[derive(Clone, Debug)]
pub struct ParamMatcher {
    key: String,
    condition: ParamCondition,
}

#[derive(Clone, Debug)]
enum ParamCondition {
    ExactlyOne(String),
    Any(String),
    Bare,
    Present,
}

impl Matcher for ParamMatcher {
    fn evaluate(&self, head: &Head<'_>) -> MatchResult {
        // One item per piece with this key: `Some(value)` for `key=value`, `None` for a bare key.
        let mut values = head
            .uri()
            .query()
            .into_iter()
            .flat_map(|query| query.split('&'))
            .filter_map(|piece| match piece.split_once('=') {
                Some((key, value)) => (key == self.key).then_some(Some(value)),
                None => (piece == self.key).then_some(None),
            });
        let matched = match &self.condition {
            ParamCondition::ExactlyOne(expected) => {
                values.next() == Some(Some(expected.as_str())) && values.next().is_none()
            }
            ParamCondition::Any(expected) => values.any(|value| value == Some(expected.as_str())),
            ParamCondition::Bare => values.next() == Some(None) && values.next().is_none(),
            ParamCondition::Present => values.next().is_some(),
        };
        Ok(matched.then(Captures::default))
    }
}
