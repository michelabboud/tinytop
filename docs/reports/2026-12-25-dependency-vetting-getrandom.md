# Dependency Vetting: `getrandom`

Date: 2026-12-25

## Decision

TinyTop pins `getrandom = "=0.4.4"` as a direct dependency of the `tinytop`
binary crate. It fills the 256 random bits of the settings token
([ADR 0046](../adr/0046-settings-token.md)) on every platform.

Before this, Unix read `/dev/urandom`, and Windows used the seeds that the
standard library gives each new thread's `RandomState`. Those seeds come from
the operating system today, but the standard library documents no such promise,
and they were the only randomness behind a long-lived credential on Windows.

## What was checked

| Question | Finding (2026-12-25) | Source |
| --- | --- | --- |
| Latest stable version | 0.4.4, released 2026-12-07, not yanked | crates.io API |
| Minimum Rust version | 1.85; the workspace requires 1.95 | crates.io API |
| License | MIT OR Apache-2.0 | crates.io API |
| Known vulnerabilities | None for `getrandom` or `r-efi` in OSV; `cargo audit` with a freshly fetched RustSec database (1,691 advisories, 293 crates) exits 0 | api.osv.dev, `cargo audit` 0.22.2 |
| Maintenance | `rust-random/getrandom`, not archived, last push 2026-12-07, 5 open issues and pull requests | GitHub API |
| Adoption | About 3.2 billion downloads, 8,346 dependent crates; `rand` is built on it | crates.io API |
| Windows source | `ProcessPrng` from `bcryptprimitives.dll`, with its return value checked | `src/backends/windows.rs` at v0.4.4 |
| macOS and Linux sources | `CCRandomGenerateBytes`; `getrandom(2)`, falling back to `/dev/urandom` | changelog and docs at v0.4.4 |

## Effect on the dependency tree

`getrandom` 0.4.3 was already in `agent/Cargo.lock` through `rand` and
`quinn-proto`. The pin moves that entry to 0.4.4 and, with it, `r-efi` 6.0.0 to
7.2.0, which is compiled only for UEFI targets. No package is added. The older
0.2 and 0.3 entries belong to other crates and are unchanged. No optional
feature is enabled.

## Alternatives

- **A small `ProcessPrng` or `BCryptGenRandom` binding of our own.** No new
  direct dependency, but it adds `unsafe` code for a job that a crate already in
  the build does, and it could only be tested on Windows.
- **`rand`.** It is a layer on top of `getrandom`; the token needs only bytes
  from the operating system.
- **`aws-lc-rs`, already present through `rustls`.** It ties the token to the TLS
  provider that `reqwest` happens to choose.
- **Keep the thread seeds.** They stay only as a last resort that is logged when
  the operating system's source fails.
