# Hub link dependency vetting, 2026-12-25

For `tinytop-link` and `tinytop hub` (ADR 0048). Versions, licences and downloads come from the crates.io API, advisories from the RustSec database on 2026-12-24.

| Crate | Version | Why | In the tree before? |
| --- | --- | --- | --- |
| `getrandom` | 0.4.3 | Random bytes for a salt and for spreading retries | Yes, now a direct dependency |
| `mdns-sd` | 0.23.1 (2026-12-18) | Finds a hub again on the local network. Young release, 5 M downloads in 90 days, no advisory. Only with `--features hub-discovery`, which is off by default | No |
| `tempfile` | 3.27.0 | Tests only | No |

`reqwest`, `flate2`, `sha2`, `serde`, `serde_json` and `tokio` keep the versions that TinyTop already pins. All licences are MIT or Apache-2.0.
