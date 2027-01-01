# Reporting to a hub

TinyTop is complete by itself. If you run a hub, one TinyTop can also send its telemetry there, so that you see several machines on one page.

This is off until you join. TinyTop opens no port for it: it calls the hub, never the other way round, and nothing in the protocol lets a hub change a setting, run a command or read a file.

## Join

The hub makes a line that works once and for a short time. Run it on the machine:

```bash
tinytop hub join tth1,192.168.1.10,4280,<fingerprint>,<code>
```

A running daemon follows within a few seconds, and **the first report and the stored history go out at once**. So choose what is sent on the same line:

```bash
tinytop hub join <line> --mounts hide      # neutral names instead of mount paths
tinytop hub join <line> --processes on     # program names, which are off otherwise
```

`tinytop hub set` changes both later, but what the hub already has stays there. A restart is not needed.

The code in the line is a secret until it is used. `tinytop hub join -` reads the line from standard input, so that it is neither in the shell's history nor in the list of running programs.

TinyTop checks the hub's certificate before it sends the code: against the fingerprint in the line, or against the normal web authorities when the line says `public`. If another server answers at that address, nothing is sent.

## What is sent

| Sent | Default |
| --- | --- |
| CPU, memory, swap, load, disk and network activity, pressure, GPU, temperatures, fans | Every 5 seconds. The hub can suggest another interval |
| Host name, system and kernel version, cores, memory size, GPUs, file systems | Every 5 minutes, and when a sensor appears or goes |
| Finished minutes: lowest, average and highest value | As they finish. After a break, the missing ones |
| Program names with their CPU and memory use | Off. `--processes on` sends them |
| Mount paths | On. `--mounts hide` sends neutral names like `disk 3fa9c1` instead |

Never sent: command lines, users, process ids, settings, the path of the database.

When you join, the history that is already there goes along: CPU, memory, swap, load and, on Linux and macOS, the root disk as far back as the one-minute tier reaches (30 days), everything else as far as raw history reaches (3 days). Windows has no root disk, so all its disks belong to "everything else". Pressure is only sent live, because TinyTop does not store it.

## Look after it

```bash
tinytop hub status          # which hub, how it goes, what is sent
tinytop hub adopt --sqlite PATH # assign an old shared link to this database
tinytop hub set --fastest 10   # never report more often than every 10 seconds
tinytop hub leave           # stop and forget the hub
```

- **The hub is gone:** TinyTop keeps trying, at most once a minute, and sends the missing minutes later. Its own database is the buffer.
- **The hub refuses the history:** `hub status` says why, for example because the hub is older than this TinyTop. Live reports go on. Even with no new data, TinyTop retries the first refused minute after five minutes. When refusals persist it also probes one later minute on that schedule. Compare the Hub and TinyTop versions and check the Hub logs for the reported reason. Resolve any compatibility issue before local retention expires. Leave the link and local database intact. Run `tinytop hub status` again after the next retry to check the backlog and omitted count. Nothing is skipped until a later minute is accepted. If the hub recovers and accepts the oldest minute, all pending history is retried. If only later data works, the refused minutes remain in local history, their omission from the hub is logged, and `hub status` counts them.
- **The clock is set back:** the running sender replays newly completed minutes from the corrected time, even when the hub's cursor is ahead. The existing history and hub identity are preserved.
- **The hub removed this machine:** `hub status` says so. Join again with a new line, or leave.
- **The link** is next to its history database: `history.sqlite.hub-link.json` for `history.sqlite`. It holds this machine's token and stays outside `tinytop config export` and database backups. Its lock is `<database>.hub-link.json.lock`; status is `<database>.hub-link-status.json`. New joins in one folder have separate identities. A database in memory can't have a link. Commands and the daemon resolve scoped state to the same real database path, including a symbolic link in the parent directory before a database is created. Legacy links preserve the configured location: if the database file is a symlink, TinyTop continues using `hub-link.json` beside that symlink, and never silently switches to a hub beside the target. Use the daemon's configured `--sqlite` path when managing a legacy link.
- **An older `hub-link.json`:** the file contains no database identity. TinyTop preserves its former shared behavior and reports `legacySharedLink: true` in JSON status. Run `tinytop hub adopt --sqlite PATH` to choose its database explicitly. Adoption atomically writes only `hub-link-owner.json`, naming that database. The selected database continues using the original `hub-link.json` and `hub-link-status.json`; the credential is never copied. Other databases need a separate join. An unreadable or damaged owner marker disables legacy reporting. Until adoption, databases in that folder can still share the legacy link.
- **Leaving a legacy link stops its shared identity:** `hub leave` atomically marks the legacy owner record as stopped, so every database using that legacy credential stops within a few seconds. The credential stays in its original file for recovery; it is not automatically reactivated. Leaving a scoped link affects only its database. `<database>.hub-link-managed` records scoped joins and leaves and takes precedence over an older adopted owner record. Keep it after leaving to prevent fallback to an old shared credential, including after replacing an adopted link.
- **A command waits while another changes the link:** final join publication, adoption, set and leave all lock the configured legacy coordination file before the canonical database-specific file, including when editing legacy state. Set and leave refuse a changed selection or credential before writing. Check `hub status` and retry the command when it reports that the link or credential changed while waiting.
- **Who can read the link:** on Linux and macOS only its owner. TinyTop closes the file if others can read it, and refuses one that belongs to another user than the database. **On Windows** new hub links and settings tokens get a protected owner-only access list at creation, even in a shared folder. Existing credentials are tightened through their open handle before reading. Filesystems unable to enforce those rules are refused. Local administrators can still take ownership.
- **The hub's address changed:** give the hub a fixed address or a host name. A build with `--features hub-discovery` also looks for it on the local network (mDNS) and still checks the certificate.
