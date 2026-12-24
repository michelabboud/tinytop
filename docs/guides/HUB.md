# Reporting to a hub

TinyTop is complete by itself. If you run a hub, one TinyTop can also send its telemetry there, so that you see several machines on one page.

This is off until you join. TinyTop opens no port for it: it calls the hub, never the other way round, and nothing in the protocol lets a hub change a setting, run a command or read a file.

## Join

The hub makes a line that works once and for a short time. Run it on the machine:

```bash
tinytop hub join tth1,192.168.1.10,4280,<fingerprint>,<code>
```

A running daemon follows within a few seconds. A restart is not needed.

TinyTop checks the hub's certificate before it sends the code: against the fingerprint in the line, or against the normal web authorities when the line says `public`. If another server answers at that address, nothing is sent.

## What is sent

| Sent | Default |
| --- | --- |
| CPU, memory, swap, load, disk and network activity, pressure, GPU, temperatures, fans | Every 5 seconds. The hub can suggest another interval |
| Host name, system and kernel version, cores, memory size, GPUs, file systems | Every 5 minutes, and when a sensor appears or goes |
| Finished minutes: lowest, average and highest value | As they finish. After a break, the missing ones |
| Program names with their CPU and memory use | Off: `tinytop hub set --processes on` |
| Mount paths | On. `tinytop hub set --mounts hide` sends neutral names instead |

Never sent: command lines, users, process ids, settings, the path of the database.

When you join, the history that is already there goes along: CPU, memory, swap, load and the root disk as far back as the one-minute tier reaches (30 days), everything else as far as raw history reaches (3 days). Pressure is only sent live, because TinyTop does not store it.

## Look after it

```bash
tinytop hub status          # which hub, how it goes, what is sent
tinytop hub set --fastest 10   # never report more often than every 10 seconds
tinytop hub leave           # stop and forget the hub
```

- **The hub is gone:** TinyTop keeps trying, at most once a minute, and sends the missing minutes later. Its own database is the buffer.
- **The hub removed this machine:** `hub status` says so. Join again with a new line, or leave.
- **The link** is one file next to the history database, `hub-link.json`, that only its owner can read. It holds the token for this machine. It is not part of `tinytop config export` or of a database backup.
- **The hub's address changed:** give the hub a fixed address or a host name. A build with `--features hub-discovery` also looks for it on the local network (mDNS) and still checks the certificate.
