# PackWatch private-site exercise

December 30, 2026 · Development checkpoint 0.34.7

The [follow-on plan](../plans/packwatch-follow-on.md#p2--observe-across-private-sites)
calls for two independent sites. The earlier relay rehearsal placed both
observers on the same LAN. This exercise ran TinyTop itself at both ends of
an Internet link. The operator supplied the remote machine. No public
TinyTop listener, persistent service, Hub enrollment or host restart was
required.

## Scope and provenance

| Site | System | Release-profile binary SHA-256 |
| --- | --- | --- |
| A | Linux x86-64 in WSL 2 | `3d71f827120c4e9554fdd5e4aae9546cd0bbb97a265b56d17393a38561451643` |
| B | Remote Linux AArch64 | `6c9dba6e0acd11a70aee7ad5efa90ea9b1c2598a8fe8e8b31a4ad7bd235df652` |

Site A reused the [qualification binary](packwatch-acceptance.md).
Site B used a locked build of the merged checkpoint at `0d0b7ef`.
The two source trees differ only in three collector test guards.
Cross-compilation used Rust 1.98.1 and Zig 0.16.0 with glibc 2.31 as
the target baseline. Initial attempts failed on the target spelling,
an unsupported linker option and missing unwind symbols. The final build
used Zig's target spelling and its unwind library. These binaries are test
inputs. Repeat the checks on the proposed release artifacts.

## Topology and procedure

Each host ran two isolated watchdog-only processes. A local witness paired
only with its own site's lead. The leads paired across the Internet.
The witnesses could observe neither the other witness nor the remote lead.
A witness shares the host's power and kernel. The two hosts are separate
failure zones, but power and upstream network independence are unverified.

1. Use an empty owner-only directory per site and distinct temporary history
   files per observer. Verify each binary's digest on its destination.
   Choose free, ephemeral loopback ports. Reserve each lead's port on the
   opposite host for the private forward. Avoid conflicts with existing
   service registrations.
2. Configure ten local checks per observer. Include one loopback HTTP
   readiness endpoint, one local-only scheduler check and eight grantable
   scheduler checks. Set two failures to open and two successes to recover,
   three freshness intervals and a three-second local check timeout.
   Give each site its own loopback webhook receiver.
3. Initiate SSH from site A. Use a local and a reverse Unix socket forward
   in private directories, each pointing to the other site's loopback
   lead. Bind a loopback-only TCP adapter to each advertised remote port.
   Carry peer TLS bytes unchanged. A second pair of forwards reaches
   only the disposable readiness handlers for independent HTTP probes.
   Both probe paths share the same SSH connection. A separate session
   controls the fixtures. No dashboard or shell is available over the
   PackWatch protocol.
4. Follow the [pairing guide](../guides/PACKWATCH.md#pair-two-machines).
   Check the two certificate fingerprints separately from the exchanged
   offers, confirm each advertised address and grant only `ready` and
   `pulse0` on each direct link. Verify ten local rows and exactly three
   remote rows per direct peer, including its heartbeat. Reject any
   unexpected labels immediately and allow initial samples time to arrive.
5. Record transitions per observer. Check the receipt of both the opening
   and recovery events. A first healthy reading can precede closure of an
   incident. Require fresh checks and the configured recovery count before
   treating the outage as resolved. Withdraw the test grants and routes
   and stop the disposable observers.

## Observations and limits

At a four-second interval, disconnecting just the SSH transport left the
local readiness checks and same-site links healthy. Both leads reported
`peer_path_unknown`, stale remote data and an open incident within 12.93 s
of polling. Restarting A during the partition preserved its incident.
After the connection returned, both observers had one opening and one
recovery within 8.24 s of polling. These are observation times, including
the test harness. They are not latency guarantees.

Blocking A's outgoing peer path alone left B's reverse path and the HTTP
witness available. Holding that path for 15 seconds per connection exceeded
the 12-second freshness window. No recovery occurred until the delay was
removed. Revoking while disconnected prevented the old grant from resuming.
Changing B's endpoint also invalidated the address known to B's same-site
witness. Every party using the changed endpoint needs a fresh pairing.
An unrelated local pair on A does not depend on that endpoint.

Two early assertions sampled before all labels arrived and before the second
success closed an incident. The corrected exercise waits for complete
observations and checks transitions separately. The clock regression in
`packwatch/mesh/tests.rs` offsets the TLS verifier's time in each role,
then requires a fresh handshake at current time. No physical clock changed.

## Resource comparison

[PR 12](https://github.com/michelabboud/tinytop/pull/12) records the final
measurements, endpoint re-pairing outcome and remaining exceptions. The
figures here are **interim observations** on optimized development binaries.
The four-second run reached 1.38% of one CPU core on the ARM lead at about
five minutes. This exceeds the 1% target at that sample. At approximately
150 seconds the separate eight-second run measured 0.96% on that lead.
Neither sample establishes the 30-minute average.

Both runs add 350 ms before forwarding each cross-site peer connection,
return 503 to local webhooks during a readiness failure and resume accepting
deliveries on recovery. Samples every 30 seconds use per-process CPU time
and resident memory from Linux procfs. The totals exclude SSH, adapters,
HTTP fixtures and short-lived status commands. Per-polling-direction bytes
include the TLS request and reply and exclude SSH framing. Both directions
share a physical link. The runs overlap on shared hosts. Recorded local
sample ages establish freshness at polling time only. They cannot establish
individual probe latency or an exact missed-poll count. Treat clock skew,
event replay, platform qualification and private-network performance as
separate evidence when evaluating a release.
