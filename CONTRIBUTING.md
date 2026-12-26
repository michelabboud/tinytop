# Contributing to TinyTop

Use Rust 1.95 or newer with rustfmt and Clippy, and a current Node.js LTS.
Run these commands from the checkout root on a feature branch.

```sh
npm test
cargo fmt --manifest-path agent/Cargo.toml --all -- --check
cargo clippy --manifest-path agent/Cargo.toml --workspace --locked --all-targets -- -D warnings
cargo test --manifest-path agent/Cargo.toml --workspace --locked
cargo build --manifest-path agent/Cargo.toml --locked --release -p tinytop
```

Use a disposable SQLite file and an unused loopback port for manual checks.
The [operations guide](docs/guides/OPERATIONS.md) explains backups and service control.
For cockpit changes, run `node tests/browser/mobile-cockpit.mjs` with Playwright and Chromium installed.
Include the regression case, tested platforms and any skipped checks in the pull request.

Use your own verified Git identity or GitHub noreply address. Maintainer automation
uses `29182417+michelabboud@users.noreply.github.com`. Credit co-authors with
a `Co-Authored-By` trailer where applicable. Never commit real telemetry or secrets.

Coordinate version changes with the maintainer. Source checkpoint tags follow
`checkpoint/<VERSION>` from the root VERSION file. Only the release process creates
`v<VERSION>`. Package manager hashes track published assets separately.
See [release builds](docs/guides/RELEASE_BUILDS.md).
