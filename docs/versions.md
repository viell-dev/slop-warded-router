---
description: "How Warded numbers its releases, what each 0.1.x release keeps, and how to choose a version requirement."
---

# Versions

Warded uses [Semantic Versioning](https://semver.org/) with prerelease stages. The version this
site describes is shown in the navigation bar.

## Release stages

The first release line is `0.1`, and `0.1.0` is its first stable release. Its prereleases passed
through three stages:

- **Alpha:** the scope and core behavior were still changing.
- **Beta:** the agreed features of the first release were in place, and work concentrated on
  fixes, documentation and polish. A beta could still change public names or behavior when that
  fixed a real problem; [upgrading](./upgrading.md) lists every such change.
- **Release candidate:** a build intended to become the stable release unchanged. `0.1.0-rc.1`
  became `0.1.0` with only its version changed.

## Choose a version requirement

Install with a plain requirement such as `0.1.1`, as [getting
started](./getting-started.md#install) does. Cargo reads it as `^0.1.1`: any `0.1.x` release from
`0.1.1` on, never `0.2.0` and never a prerelease, so `cargo update` brings in fixes, including
security fixes, without breaking your code.

To choose every upgrade yourself, pin the exact version with `=`, as in `warded = "=0.1.1"`. A
later prerelease, such as one of `0.2.0`, needs that exact pin, because a prerelease can still
change public names or behavior.

The [crates.io version list](https://crates.io/crates/warded/versions) shows every published
version, and this command describes the latest one:

```sh
cargo info warded
```

## What a 0.1 release keeps

Every `0.1.x` release keeps:

- the public API;
- the documented routing, capture, negotiation and dispatch behavior;
- the feature names `tower` and `negotiation`;
- the minimum supported Rust version, 1.99.1.

An intentional breaking change waits for 0.2.0. Fixing a defect can still change behavior that
contradicted the documentation.

## Documentation for each version

- **This site** describes the latest installable release. Its `version.json` file, at the root of
  the site, names the version and the commit the site was built from.
- **The API reference** on [docs.rs](https://docs.rs/warded) exists for every published version;
  use its version menu to pick another one.
- **The README** on [crates.io](https://crates.io/crates/warded) matches each published version.
- **Unreleased changes** are listed under _Unreleased_ in the [changelog on the default
  branch](https://github.com/viell-dev/slop-warded-router/blob/main/CHANGELOG.md#unreleased). This
  site's [changelog](./changelog.md) ends at the release it describes. To try unreleased changes,
  depend on a commit as [getting started](./getting-started.md#try-the-repository-examples) shows.

## Security fixes

Security fixes land on the default branch and ship in a new release of the current line. See the
[security policy](https://github.com/viell-dev/slop-warded-router/security/policy) for how to
report a vulnerability.
