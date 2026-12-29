# PackWatch peer transport and dependency assessment

Written December 29, 2026. Scope: `packwatch/mesh.rs` and its state, cursor and test submodules.
Implementation remains subject to the coordinator's exact-candidate checks and independent security review.
This report does not establish native platform, physical LAN, performance, release or deployment acceptance.

## Decision and threat boundary

Use TLS 1.3 with mutual certificate authentication through rustls/WebPKI, explicitly pinned self-signed certificates and a fixed application protocol. Operators exchange offers through a trusted channel, inspect their fingerprint, endpoint and advertised check IDs, and confirm independently on both machines. A certificate hash is the observer identity. Exact certificate equality is required after the standard TLS verifier succeeds. There is no custom signature, certificate verifier, encryption protocol, remote command or shell facility.

An unauthenticated LAN participant cannot read results or submit observations. A paired participant has read access to the local check IDs selected in this machine's original offer. It cannot select new probe destinations, change configuration, request process details, execute actions or forward commands. A trusted peer can lie about its own observations; pairing establishes identity and authorization, not truth. Correlated observers do not establish independent physical failure zones.

Configuration accepts private IPv4 ranges, IPv6 unique-local addresses and loopback only, with a nonzero port. Unspecified, public, multicast, broadcast, mapped-public and DNS endpoints are rejected. This is deliberately narrower than automatic discovery or public Internet transport. The listener is separate from the existing dashboard.

## Dependency vetting

Live crates.io API metadata was checked on December 29, 2026, including release/yank status. Select the latest stable release; rustls `0.24.0-dev.4` is a prerelease and was excluded. No external generator or new build tool is required.

| Dependency | Exact version and selected features | Reason |
| --- | --- | --- |
| rustls | `=0.23.49`, defaults off, `aws_lc_rs`, `std` | Maintained TLS stack, standard WebPKI validation, already present transitively through the HTTP client |
| tokio-rustls | `=0.26.6`, defaults off, `aws_lc_rs` | Maintained Tokio stream adapter, already present transitively; avoids blocking network I/O |
| rcgen | `=0.14.12`, defaults off, `aws_lc_rs`, `crypto` | Generates the local self-signed identity and matching private key without an OpenSSL executable or handwritten certificate encoding |

Tokio also needs its explicit `io-util` feature for bounded asynchronous frame reads and writes. Existing getrandom, serde/serde_json, SHA-256, time and platform privacy helpers supply random request/offer IDs, serialization, certificate fingerprints, timestamps and private files. Cryptographic provider selection is explicit and consistent across both TLS configurations. TLS 1.2, certificate compression, early application data and session resumption are unused. No third-party source is vendored.

The [rustls releases](https://github.com/rustls/rustls/releases) show active maintenance and security fixes through the selected stable release. Historical advisories include incorrect handshake encryption boundaries in versions through 0.23.44 and fixes in 0.23.46 affecting optional certificate compression, debug secret exposure and ECH handling. Version 0.23.49 includes those corrections. The [security policy](https://github.com/rustls/rustls/security) and [issue tracker](https://github.com/rustls/rustls/issues) were inspected; disabling unused protocol features reduces exposure but does not replace the coordinator's lockfile advisory audit.

The [Tokio adapter security page](https://github.com/rustls/tokio-rustls/security) and [rcgen security page](https://github.com/rustls/rcgen/security) listed no published advisories at inspection. That is a limited observation, not a guarantee. Their [adapter issues](https://github.com/rustls/tokio-rustls/issues) and [certificate generator issues](https://github.com/rustls/rcgen/issues) show ongoing work; notable rcgen discussions include future API changes and nonessential certificate extensions. The selected path creates ordinary server/client authentication certificates and does not use name constraints or a certificate authority hierarchy.

Adoption is substantial: the [Tokio adapter package assessment](https://gitranks.com/package/crates/tokio_rustls) identifies hundreds of established direct users, while an [independent rcgen review](https://thecratedigest.com/en/crates/rcgen-crate-review) inspected its source, successful builds and maintenance. These outside reviews covered earlier snapshots; the registry and upstream release records establish the selected versions. MIT/Apache-2.0 licensing is compatible with this repository.

Alternatives considered: native-tls/OpenSSL adds platform-dependent backend behavior and packaging requirements; QUIC adds transport and reachability complexity unnecessary for four fixed LAN peers; Noise requires designing and maintaining certificate-equivalent identity, authorization and handshake policy. Existing HTTP TLS dependencies make rustls the narrower integration. rcgen earns its direct dependency because the standard library and existing dependencies cannot generate an X.509 identity safely. A separate OpenSSL command would add an executable dependency and platform-specific provisioning.

## Pairing, identity and revocation

`MeshIdentity::load_or_create(private_dir)` creates one `identity.json` containing a P-256 key and a certificate valid for one year, allowing five minutes of initial clock skew. Existing identities are loaded intact and validated against their private key. The observer ID is the complete lowercase SHA-256 certificate fingerprint. This type intentionally implements neither Debug nor Serialize.

`MeshStore::create_offer` records the original offer in `trust.json`. Offers expire within ten minutes, have a random 256-bit ID, contain only public certificate material, a fixed endpoint and advertised IDs, and allow an empty check list for heartbeat-only pairing. Both machines create offers, exchange them through standard input and confirm the fingerprint and full contents through an operator-controlled channel. `pair` requires a pending local offer and the remote offer plus explicit fingerprint confirmation. Local offers and imported remote offers are consumed once. Editing an offer does not change this machine's original inbound grant. A one-sided import does not cause the other machine to grant access.

The store allows 32 peers, 32 pending offers and 256 unexpired consumed-offer receipts. Expired pairing material is discarded only as part of a subsequent state update. Replaying still-valid consumed material after revocation fails. Once material expires it remains unusable regardless of receipt retention. Peer replacement requires revocation and fresh offers and confirmation. Every pairing creates a new internal grant ID, so re-pairing the same certificate invalidates previously fetched batches and in-flight sessions. `invalidate_offers` clears pending offers when local configuration changes and is a no-op when no trust file exists.

Revocation atomically removes the pin. The listener rebuilds TLS trust for each connection, checks the exact certificate against current trust after authentication and checks the grant before responding. Fetch and cursor acceptance reload current trust before returning or consuming data. There is no reusable TLS session or long-lived stream that can continue using an old authorization. A final write already handed to the operating system cannot be recalled; removed grants prevent later sessions, batches and observations from being accepted. The runtime must remove revoked observations from its active cache as part of its own trust refresh.

Certificate/key rotation requires preserving the old private sidecars as authorized backup, provisioning a new identity and explicitly re-pairing every observer. There is no automatic trust migration or key replacement. The current CLI should report certificate/TLS failure rather than silently regenerate identity. Native rotation, filesystem behavior and Windows ACL evidence remain platform qualification work.

## Persistence and parsing

The directory may contain existing configuration, SQLite and other files. Only mesh-owned names are touched. Unix requires owner-only directories and files, verifies the effective owner through a fresh private probe, rejects symbolic links, unexpected ownership and multiple hard links, and checks the opened inode before reading secrets. Windows uses the existing native protected-owner ACL helper for credential creation and reads. Unsupported privacy enforcement fails rather than creating public credentials.

Identity and trust are bounded to 1 MiB each. Writes serialize through `.mesh.lock`, sync a fresh private temporary, atomically publish, and sync the containing directory on Unix. Initial identity publication cannot replace an existing identity. Broken symlinks count as existing paths and are refused rather than replaced. Crash leftovers remain private; normal completion removes only its own disposable temporary. Sidecars live on a local writable filesystem; blocking filesystem failures are outside the asynchronous network deadline.

Messages use a four-byte big-endian size and JSON body. Bodies are capped at 64 KiB before allocation, with strict version and field validation. Check IDs are 1–48 ASCII letters, digits, underscore, period or hyphen. Check lists are unique and capped at 64. Reason codes are bounded lowercase snake_case values, with no target URLs, credentials, response bodies or process details. Each authenticated request completes or times out within two seconds including connection/TLS/body work; the listener allows eight simultaneous sessions. Each peer gets at most one admitted request per second and a token bucket replenished at 5 KiB/s, charged for inbound and outbound application frames, with a 64 KiB frame-sized burst ceiling. Large first responses may need a subsequent poll after the bucket fills. TLS/TCP overhead is outside that application-byte budget. Rejection logs are sampled at powers of two to bound repetitive hostile-input logging.

## Freshness and incident seam

Each request has a fresh operating-system-random nonce, echoed by the response and authenticated by TLS, plus certificate-bound observer identity and protocol version. Replayed responses from a previous request fail binding. Snapshots carry only locally collected results. Age comes from `std::time::Instant`, never a peer wall clock. Each result keeps its actual completion Instant; serializing an old snapshot cannot reset its age. Fetch adds the complete round-trip duration to the advertised age as a conservative bound, preserving wall time for display only. Expired results become `stale/observation_expired`.

Missing requested local results are explicit `unknown/check_not_ready`, not a transport failure. A successful empty-check request establishes reachability only. It does not establish scheduler health or application readiness. The runtime decides which local heartbeat/check results support those claims.

Call `ObservationCursor::accept(&store, &batch, freshness)` before evaluating peer incident counters. The cursor rejects repeated/reordered sequence numbers, old configuration revisions, retired boots, stale results, future receipt times and revoked/replaced grants. It adds time spent waiting after receipt. It retains at most 32 peers, 64 check cursors per peer and 128 retired boots per grant; boot-history exhaustion fails closed and requires fresh pairing. Grant replacement resets the cursor. Configuration revisions must be monotonically increasing for the lifetime of an observer's identity. The runtime must persist incident state and require fresh authenticated polls after restart; this bounded in-memory cursor does not independently establish restart recovery correctness.

## Verification handoff

The transport owner formatted the owned Rust files. Build/test execution is owned by the integrating coordinator and was not run by this lane. Focused tests cover identity preservation, explicit scoped one-use pairing, invalid and expired offers, configuration invalidation, endpoint restrictions, request/response binding, missing checks, stale snapshot age, ordering/revision/boot handling, revocation/re-pair, traffic limits, private file rejection, broken symlinks, oversized framing, a loopback mutual TLS exchange and rejection of a wrong pinned server.

Run `cargo test -p tinytop packwatch::mesh::tests` from `agent/`, then the integrated lint, audit and acceptance gates. A passing loopback test establishes only automated local transport behavior. Two physical machines, address changes, partitions, shutdown races, native Windows/macOS permission semantics, firewall setup and the specified traffic/CPU/RSS budgets still require their planned runtime evidence. No live agent, service, port registration, remote host, release or deployment was changed by this lane.
