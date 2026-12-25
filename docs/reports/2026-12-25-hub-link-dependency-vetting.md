# Hub link dependency vetting, 2026-12-25

For `tinytop-link` and `tinytop hub` (ADR 0048). Versions, licences, dates and downloads (90 days) come from the crates.io API and advisories from OSV.dev, which includes the RustSec database, both on 2026-12-25.

## Direct dependencies

| Crate | Version | Latest stable | Why | Licence | Health | In the tree before? |
| --- | --- | --- | --- | --- | --- | --- |
| `getrandom` | 0.4.3 | 0.4.4 (2026-12-07) | Random bytes for a salt and for spreading retries | MIT or Apache-2.0 | rust-random project, since 2019, 1.1 billion downloads | Yes, now a direct dependency |
| `mdns-sd` | 0.23.1 | 0.23.1 (2026-12-18) | Finds a hub again on the local network. Only with `--features hub-discovery`, which is off by default | Apache-2.0 or MIT | One main maintainer, since 2021, 90 releases, 5.1 million downloads. This release is a week old | No |
| `tempfile` | 3.27.0 | 3.27.0 (2026-03-11) | Tests only | MIT or Apache-2.0 | Since 2015, 333 million downloads | No |
| `rustls` | 0.23.48 | 0.23.49 (2026-12-18) | Tests only: the hub's side of a TLS connection | Apache-2.0, ISC or MIT | rustls project, 369 million downloads | Yes, through `reqwest` |
| `tokio-rustls` | 0.26.6 | 0.26.6 (2026-09-28) | Tests only: the same, on Tokio | MIT or Apache-2.0 | rustls project, 313 million downloads | Yes, through `reqwest` |

`reqwest`, `flate2`, `sha2`, `serde`, `serde_json` and `tokio` keep the versions that TinyTop already pins. `getrandom` and `rustls` stay at the version that is in `Cargo.lock` already, so that there is one of each and an update stays a change of its own.

No version above has a known advisory.

## New crates that come along

All of them come with `mdns-sd`, except `fastrand`, which `tempfile` needs too. The released binaries are built without `hub-discovery` and contain none of them.

| Crate | Version | Licence | Health |
| --- | --- | --- | --- |
| `if-addrs` | 0.15.0 (latest 0.16.0) | MIT or BSD-3-Clause | Since 2020, 14 million downloads |
| `socket-pktinfo` | 0.4.3 | MIT | Since 2024, 10 releases, 4.2 million downloads |
| `fastrand` | 2.5.0 | Apache-2.0 or MIT | smol project, since 2020, 391 million downloads |

## Alternatives

- **Instead of `getrandom`:** `rand` is larger and uses it underneath. The settings token reads `/dev/urandom` itself and falls back to the standard library's hash seeds, which is not a source to build on twice.
- **Instead of `mdns-sd`:** `libmdns` (0.10.1, 2025-09-06, 96,000 downloads) can only announce and not search. `simple-mdns` (0.7.0, 2026-05-15) has 2,900 downloads. `zeroconf` (0.18.0, 2026-04-07) needs Avahi or Bonjour installed and has no standard licence entry. Leaving discovery out is the default.
- **Instead of `rustls` and `tokio-rustls` in the tests:** `axum-server` or `hyper` with TLS would add crates, and the tests need a server that misbehaves on purpose. No tests of the certificate checks was the state before, and the review of the pull request named it a gap.
- **Certificates for the tests:** `rcgen` can make them at run time, but brings 18 more crates into `Cargo.lock`. The tests use files that `tests/certificates/make.sh` made once with OpenSSL. Their keys are public and protect nothing.
