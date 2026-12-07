---
description: "The code changes that each Warded release needs when you upgrade, newest first."
---

# Upgrading

This page lists the releases whose upgrade needs changes to your code, newest first. Each section
says what changed and what to do. A release that is not listed needs nothing beyond the new
version, and the [changelog](./changelog.md) lists every change.

To upgrade within `0.1`, run `cargo update --package warded`. Otherwise change the version in
`Cargo.toml` and run `cargo update --workspace`. When you skip releases, apply the section of each listed release between your version and the new one,
oldest first.

## From 0.1.0-beta.6 or 0.1.0-rc.1

`0.1.0` has the same source as both apart from the version, so your code needs no change. If you
pinned the prerelease with `=`, replace the pin with `warded = "0.1.0"` to receive later `0.1.x`
fixes through `cargo update`; see [versions](./versions.md#choose-a-version-requirement).

## From 0.1.0-beta.5

The query-string helpers now follow the header helpers. `param_pair` is renamed to
`param_any_eq`, and matches as before: at least one occurrence of the key is `key=value`. The new
`param_eq` is stricter and matches only when the key occurs exactly once, like `header_eq`:

| 0.1.0-beta.5           | 0.1.0-beta.6             | Matches when                                      |
| ---------------------- | ------------------------ | ------------------------------------------------- |
| `matchers::param_pair` | `matchers::param_any_eq` | At least one occurrence of the key is `key=value` |
| (none)                 | `matchers::param_eq`     | The key occurs exactly once, as `key=value`       |

To keep your routes' behavior, replace each `param_pair` with `param_any_eq`. The compiler
reports every remaining use of the old name. `param_present` and `ParamMatcher` are unchanged.

```diff
-use warded::matchers::{exact_path, param_pair};
+use warded::matchers::{exact_path, param_any_eq};

-let export = exact_path("/search").and(param_pair("format", "csv"));
+let export = exact_path("/search").and(param_any_eq("format", "csv"));
```

Where a key should appear only once, such as `?format=csv` or `?lang=fr`, consider `param_eq`
instead. A request that repeats the key, such as `?format=json&format=csv`, then misses the route
and reaches a later one, where `param_any_eq` would have selected it. See [query
parameters](./conditions.md#query-parameters).

## From 0.1.0-beta.4

`path` refuses a parameter name that contains `:` or whitespace. Such names come from other
routers' constraint syntax, such as `{id:[0-9]+}` or `{id:int}`, or from spaces inside the
braces, as in `{ id }`. 0.1.0-beta.4 accepted them and used the whole text, such as
`id:[0-9]+`, as the capture's name, so the route matched any value. Now `path` returns a
`DefinitionError` when you build the route.

Write the plain name, read the capture by that name, and move a constraint into
[`filter`](./paths.md#refine-captures-with-filter):

```diff
-let user = path("/users/{id:[0-9]+}")?;
+let user = path("/users/{id}")?.filter(|captures| {
+    captures
+        .get("id")
+        .is_some_and(|id| id.bytes().all(|byte| byte.is_ascii_digit()))
+});
```

The compiler cannot find these patterns. Build your route table once, for example in a test, to
see each error; its message names the capture. Other patterns are unchanged. See [syntax from
other routers](./paths.md#syntax-from-other-routers).

## From 0.1.0-beta.3

The raw query-string helpers are renamed, so they can no longer be confused with the new `query()`
helper for the QUERY method. Their matching is unchanged, and the old names are gone:

| 0.1.0-beta.3                  | 0.1.0-beta.4                  |
| ----------------------------- | ----------------------------- |
| `matchers::query_pair`        | `matchers::param_pair`        |
| `matchers::query_present`     | `matchers::param_present`     |
| `matchers::QueryMatcher`      | `matchers::ParamMatcher`      |

```diff
-use warded::matchers::{exact_path, query_pair, query_present};
+use warded::matchers::{exact_path, param_pair, param_present};

-let export = exact_path("/search").and(query_pair("format", "csv"));
-let debug = exact_path("/search").and(query_present("debug"));
+let export = exact_path("/search").and(param_pair("format", "csv"));
+let debug = exact_path("/search").and(param_present("debug"));
```

The compiler reports every remaining use of the old names. `matchers::query()` is new and matches
the QUERY method; see [methods](./conditions.md#methods).

Encoding offer sets also choose differently, without a compile error, when `Accept-Encoding`
lists neither `identity` nor `*`. An `identity` offer then has no weight and is selected only
when none of the listed codings you offer is acceptable; 0.1.0-beta.3 gave it weight 1. With
the offers `br`, `gzip` and `identity`, `br;q=0.5, gzip;q=0.8` now selects `gzip`. Such requests
reach a compressed route instead of the `identity` one, so check that it sets `Content-Encoding`
and `Vary: Accept-Encoding`; see [precompressed files](./negotiation.md#serve-precompressed-files).
