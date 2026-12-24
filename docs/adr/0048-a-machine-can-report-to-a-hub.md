# ADR 0048: A machine can report to a hub

- Status: Proposed
- Date: 2026-12-24

## Context

People with several machines want one page for all of them. TinyTop has push exports (OTLP, files, webhooks), but none of them fills gaps after an outage, sends sensors with their limits, or lets a receiver tell machines apart safely.

## Decision

- TinyTop gets a small client: `tinytop hub join|status|set|leave` and one background loop. It is off until the owner joins.
- The protocol is a crate of its own, `tinytop-link`, with its own version number: join line, requests, replies, and the sending loop. It defines its own types and does not reuse `SystemSnapshot`, so data that must stay on the machine has no field to travel in.
- The machine always calls the hub, over HTTPS. The join line carries the fingerprint of the hub's certificate authority. The token is only good for sending this machine's data.
- The link file sits next to the database and not in it, so `config export` and `db backup` can't carry the token along.
- Minutes come from the existing one-minute tier and from raw rows. There is no new table and no schema change. The hub says which minute it wants next, so TinyTop keeps no queue.

## Consequences

- One new crate to publish with TinyTop. Its dependencies are already in the tree (`getrandom` becomes a direct one). mDNS search is a build feature that is off by default, because it would add a new dependency.
- After an outage longer than raw history, only the main percentages can be filled in.
- Anyone who reads this code can write a hub. That is fine: security rests on the token and the pinned certificate.

## Alternatives

- **OTLP to a collector:** no gap filling, and it needs a second service on the receiving side.
- **The hub polls each machine:** every machine would have to open its API to the network.
