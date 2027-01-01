# Find PackWatch peers on the local network

**Status:** Plan approved 2027-01-01. Blocked on P1C.
**Dev mode:** production.
**Depends on:** the native checks that still hold back 0.35.0 (P1C in the [mesh plan](2026-12-28-packwatch-mesh.md)).

## Why

Pairing two machines means finding each address and port, writing both into commands, and carrying two offers across. The mesh plan allows an optional search that "may suggest candidates after manual transport qualification, with pairing still required". The [operator guide](../guides/PACKWATCH.md) says that there is no discovery today.

## Threat sketch

- Worth protecting: the trust between peers, and the fact that a machine runs a watchdog.
- Entry point: multicast messages (mDNS) that anyone on the network can send and read.
- Attackers: a device that announces itself as a peer, floods the list, or collects what machines announce.
- Rules: an announcement is a hint and never a reason to trust. Pairing keeps both offers and the fingerprint check. Nothing found is saved, contacted or paired by itself. Announcing and searching are both off by default.

## Scope

1. `tinytop packwatch discover [--seconds 5]` listens once, lists candidates and exits.
2. `tinytop packwatch announce on|off` lets a machine with an enabled listener be found.
3. An announcement holds the port, the protocol version and a short form of the fingerprint. It holds no check names, zones, operating system or TinyTop version.
4. The list marks machines that are already paired, and those whose known address has changed.

**Not in scope:** automatic pairing, following a peer to a new address by itself, search across networks, and a list in the dashboard.

## Design

- Reuse `mdns-sd`, which `tinytop-link` already has as an optional, vetted dependency for finding a hub that moved. Put it behind a feature of its own, because the two searches have different purposes.
- Service type `_tinytop-pack._tcp`. The host name in an mDNS record normally shows the machine's name. Use a random name for each run instead.
- Check every address with `validate_endpoint` in `packwatch/mesh.rs`, which allows private and loopback addresses only. Show at most 32 candidates, and clean all text before it reaches a terminal.
- Announce only on the interface that the listener uses, and stop when the listener stops.

## Tasks

| # | Task | Files | Evidence |
| --- | --- | --- | --- |
| 1 | ADR: what an announcement may say | `docs/adr/` | Security review |
| 2 | Search and list | new `packwatch/discovery.rs`, `cli.rs` | False, oversized and flooding announcements stay bounded, and public addresses are dropped |
| 3 | Announce with the listener | `packwatch/runtime.rs`, config | Off by default. A packet capture shows only the three fields |
| 4 | Two physical machines, and Windows with WSL | none | Both found and then paired with the normal steps. A machine with the feature off stays silent |
| 5 | Guide | `docs/guides/PACKWATCH.md` | The steps were followed as written |

Tasks run in this order.

## Risks

- **Being recognised.** The fingerprint stays the same, so someone on the network can recognise a machine over time. That is the price of marking known peers, and a reason to keep announcing off by default.

## Implementation decision

Use the 12-byte service label tinytop-pack with the default 15-byte mdns-sd limit. Test real registration and discovery with the default settings. A fingerprint prefix only suggests a match. Keep mutual manual verification mandatory and never update a saved address from an announcement. Qualify Windows and WSL separately.
