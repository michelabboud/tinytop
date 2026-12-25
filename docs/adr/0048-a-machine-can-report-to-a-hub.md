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
- Program names come from the operating system, as a field of their own in the snapshot. They are never worked out from the command line: Windows and macOS paths hold spaces, so a piece of a path, such as the user's name, would be taken for the program.

### Whom the machine trusts

- **The first question is asked without trust.** To join, the machine asks the server for its certificate authority with certificate checks switched off, and tells it nothing. Only an authority whose SHA-256 is in the join line is used. The code, the token and all data travel over a second connection that accepts nothing but that authority. The join line is therefore what must be kept safe on its way from the hub to the machine.
- **Every private hub has the same name**, `tinytop-hub.internal`, in its certificate. The name says nothing about which hub it is. The authority does, and each hub has its own. In return a hub can change its address without a new certificate.
- **The hub can replace the authorities at any time** with a reply to a report. The list comes over a connection that the current ones verified, so it is as trustworthy as they are. It must parse as certificates, and the machine keeps the old list until a connection has worked with the new one. If the new list doesn't fit the hub, the old one is used again, and the new one is tried when the old one stops fitting. Without this, one wrong reply would lock the machine out until its owner joins again.
- **A hub with a public certificate is checked against the web's authorities.** It can't hand out authorities of its own.
- **Joining sends the history from before the join**, without asking. The guide and the output of `hub join` say so, and `--mounts` and `--processes` can be chosen on the join line itself, because the first report goes out within seconds.
- **The link file decides where the data goes.** On Linux and macOS it is refused when it belongs to another user than the database, and closed when others can read it. On Windows it has the access rules of its folder: private under `%LOCALAPPDATA%`, but not when `TINYTOP_HISTORY_DB` points to a shared folder.

### What the machine does with a hub that misbehaves

- `nextMinuteMs` must be a whole minute between 0 and the present. Otherwise no history is sent until the hub names a possible one.
- When a hub accepts minutes and still asks for the same or earlier ones, the pause doubles from one second to five minutes. One step back is normal, after a restore from a backup.
- A refused block is halved until one minute is left. A refused minute is left out only when the hub takes a later one. Three in a row that are refused for the same reason mean that the hub refuses this machine's history as such, for example because it is older. Then nothing is skipped, `hub status` says why, and one minute asks again every five minutes.
- A block that times out, or fails with 408 or 5xx, is halved too. After a 429 the machine waits at least one second and keeps its connection.
- `Summary`, the five numbers of a series in a minute, is a list and not an object, so it can't get a sixth number without a new protocol version. Everything else ignores fields that it doesn't know.

### Versions

- `tinytop-link` states ranges (`serde = "1.0.228"`), not the exact pins of the other crates. A library with exact pins forces them on every program that uses it, and Cargo can't put two different exact pins of one crate in the same program: a hub that pins `sha2 =0.11.3` could not be built with a `tinytop-link` that pins `sha2 =0.11.0`. `Cargo.lock` still fixes what the released binaries contain.
- It has its own version. `tinytop` requires exactly that version, and a release publishes `tinytop-link` before `tinytop`, or skips it when that version is already on crates.io. The release stops before it publishes anything if the source changed and the version did not.

## Consequences

- One new crate to publish with TinyTop. Its dependencies are already in the tree (`getrandom` becomes a direct one). mDNS search is a build feature that is off by default, because it would add a new dependency.
- `cargo install tinytop` without `--locked` can pick newer patch versions of the dependencies of `tinytop-link`.
- After an outage longer than raw history, only the main percentages can be filled in.
- Anyone who reads this code can write a hub. That is fine: security rests on the token and the pinned certificate.

## Alternatives

- **OTLP to a collector:** no gap filling, and it needs a second service on the receiving side.
- **The hub polls each machine:** every machine would have to open its API to the network.
