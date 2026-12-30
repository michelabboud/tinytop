# PackWatch operator guide

Development build only. Check `tinytop packwatch --help` before following this guide.
Each observer evaluates its own results and alerts. A peer can read a named
observation after pairing. It cannot configure probes, restart a service,
or obtain data from the Hub. No Hub is required.

## Start locally

Use the same account and history path for setup and the service. All
commands accept `--sqlite PATH`. Otherwise TinyTop uses `TINYTOP_HISTORY_DB`
or the platform default. Pick a new private path for a disposable drill.

```sh
tinytop packwatch profile set watchdog-only
tinytop packwatch check add agent --id pulse
tinytop packwatch check add http --id ready --url http://127.0.0.1:8080/health
tinytop packwatch policy set --interval 5 --timeout 2 --failures 3 --recoveries 2
tinytop packwatch status --json
tinytop serve
```

Replace the URL with your own readiness endpoint. Run the last command
in the foreground for testing. For regular operation use the existing
TinyTop service instead. Stop an active service before switching between
watchdog-only and combined profiles. Restart after changing profiles.
A running monitor does not start watching just because its saved profile
changed. Check the `running` flag after restart. Each path admits one
watchdog runner.

| Profile | Effective behavior |
| --- | --- |
| `monitor` | Default. Existing collection, dashboard and configured uploads. No PackWatch listener. |
| `watchdog-only` | Health checks, optional alerts and explicitly enabled peers. No telemetry collector, dashboard or Hub upload. |
| `combined` | Both engines. Existing dashboard, headless mode and telemetry settings apply independently. |

The normal `--headless` switch controls the dashboard. An explicit
PackWatch listener can still be active. Watchdog-only does not depend
on dashboard settings. An existing Hub link grants no peer permissions.

### See the first heartbeat in the dashboard

1. Stop the TinyTop service and run `tinytop packwatch profile set combined`.
2. Run `tinytop packwatch check add agent --id pulse` if you haven't
   already added it. Start TinyTop with the dashboard enabled.
3. Choose **PackWatch** in the **Settings** header. The shortcut focuses
   **Refresh health** without loading private data. Select **Refresh health**
   to fetch an authenticated snapshot. Look for **This agent / pulse**.
   If the first check is still pending, wait one interval and refresh again.

The panel shows elapsed time since the last refresh. Check ages describe
the moment of capture. After two policy intervals, a warning reminds you
to refresh manually. Dismissing **Settings** clears the private snapshot.

## Choose the signal

Use a unique public label of 1–48 ASCII letters, digits, dots, underscores
or hyphens. Only share labels suitable for the other operator to see.

- `check add agent --id pulse` records local scheduler activity. Pair
  another physical host to detect loss of the entire agent.
- `check add process --id worker --name example-worker` expects one
  exact executable name. Use `--name pid:1234` to select one PID.
  Multiple name matches are ambiguous. PID reuse can change identity.
- `check add service --id server --name nginx.service` uses systemd.
  Prefix a user unit with `user:`. Use a service name such as `EventLog`
  on Windows. The native Windows collector queries the local Service Control Manager without parsing translated output. Builds without that collector report service checks as unsupported. Use a launchd domain and label such as
  `system/com.example.worker` on macOS.
- `check add http --id edge --url https://example.org/health --expected 200`
  checks the HTTP response status. Supply `--token-env TINYTOP_PACKWATCH_PROBE_EDGE`
  to read a bearer token from that variable. Use HTTPS for credentials.
  Credentials in URLs, query strings, fragments and redirects are unsupported.
  No response bodies are shared.
- `check remove ID` retires an unshared check. Revoke its sharing grants
  before changing the target behind an existing shared label.

Prefix these commands with `tinytop packwatch`. Check and policy changes
reload on the next configuration poll. The interval is 2–1200 seconds.
The timeout is 1–60 seconds and must be shorter than the interval.
Failure and recovery thresholds range from 1 to 20. There are up to
64 local checks and 32 direct peers. Use comparable schedules across peers.
An inaccessible or expired check cannot recover an incident.

### Tune and group checks

Each `check add` accepts `--interval`, `--timeout`, `--failures` and
`--recoveries` as overrides. Omitted values follow the current policy.
Use `--privacy local-only` to exclude a check from pairing even if its ID
is named in an offer. The default `explicit-grant` still requires the
operator to name the ID in an offer. Use `check disable ID` and
`check enable ID` to pause and resume an unshared check. Changing the
definition retires its current state while retaining incident history.

Use `policy set --freshness-intervals 3` to require fresh evidence within
three intervals. The range is 2–10 and the peer window cannot exceed one
hour. The receiver uses its own polling interval. Allow for the slowest
shared check and transport latency. Age estimates include network time.
Expiration runs while the next request is waiting for capacity or a reply.

Use `zone set local workstation` and `zone set PEER_ID workstation` when
Windows and WSL share a host. Use a different label for an independent
machine. These labels stay on the observing agent. A matching label
warns that one power loss can remove both observers. Unassigned zones
leave independence unknown. Conflicting health reports describe each
observer's path. Inspect their ages and independent readiness checks
before concluding that a host failed.

Status lists startup limitations and configured capabilities. Service
manager availability still depends on the runtime account and OS.
Each retained incident lists recorded deliveries by transition, with
their attempts and outcome. Receivers should deduplicate retries.

## Pair two machines

Use addresses assigned to the two machines. TCP 4290 is the suggested
port. No port opens by default. Restrict the firewall to trusted peer
addresses. Use explicit private IPv4, IPv6 unique-local or loopback addresses.
Do not publish the listener or dashboard on the Internet.

1. Configure a watchdog profile and a check named `pulse` on both machines.
   On A run `tinytop packwatch enable --listen 192.168.1.10:4290`.
   On B use B's own address, for example `192.168.1.11:4290`.
2. On each machine run `tinytop packwatch pairing create --share pulse --expires 10m`.
   Save each JSON offer privately for this exchange. Omitting `--share` permits
   heartbeat only. A comma-separated list selects multiple local labels.
3. Exchange the entire offers over a trusted channel. Independently verify
   the other machine's fingerprint, endpoint and shared labels with its
   operator. A fingerprint copied from an unverified file provides no
   independent confirmation.
4. On A substitute A's local offer ID and B's verified fingerprint below.
   Repeat on B with the roles reversed. Each side consumes its own local
   offer and imports the other side's offer through standard input.

```sh
tinytop packwatch peer pair --offer "$LOCAL_OFFER_ID" --fingerprint "$REMOTE_SHA256" --input - < other-offer.json
tinytop packwatch status
```

5. Start both agents. Verify fresh `heartbeat/<peer-id>` and
   `peer/<peer-id>/pulse` entries. Repeat per pair to build a mesh.
   Observations travel one hop. There is no discovery, forwarding or
   automatic enrollment. A and C need their own grant to observe one another.
6. Run `tinytop packwatch peer revoke PEER_ID` locally to withdraw access.
   Remove the other end's grant too before pairing again. Offers expire
   after at most ten minutes. Changes to targets or the listener invalidate
   pending offers. Re-pair if an endpoint changes.

Certificates last one year. Before expiry, schedule a maintenance window.
Revoke grants on every machine, stop the affected runner, preserve its
private directory and provision a fresh identity with a separate private
state path. Configure the new path explicitly for the service, verify its
profile and repeat fingerprint confirmation. Preserve the old history.
Do not copy an identity between machines. There is no automatic renewal.

## Alerts and diagnosis

Set `TINYTOP_PACKWATCH_WEBHOOK` in the **service environment**. Use
HTTPS or a loopback HTTP receiver. Optional `TINYTOP_PACKWATCH_HEADERS`
uses the existing TinyTop webhook header format. Keep credentials out of
commands, URLs in shared files and logs. Run `tinytop packwatch alerts test`
to send a real test event from the CLI environment, then
`tinytop packwatch alerts on`. Verify service delivery separately with a
disposable test endpoint. `alerts off` suspends delivery.

The observer stores one opening and one recovery per check incident.
Receivers should deduplicate on `event_id`. Separate observers can alert on
the same outage. Retries are bounded and a lost acknowledgement can
produce duplicate delivery. Inspect notification counts and event history
with `status` or [refresh the dashboard snapshot](#see-the-first-heartbeat-in-the-dashboard).

A heartbeat failure means this observer cannot reach the peer. It cannot
establish whether power, routing or the agent failed. Peer observations
expire after three local intervals. A local HTTP 200 alongside a failed
external HTTP probe indicates a path problem. Compare Windows and WSL
separately, then seek confirmation from another physical machine. They
share power and hardware. User services can stop at logout or sleep.
Validate reboot, logout and service-manager coverage on the actual host.

## Report selected checks to a Hub

Reporting is optional. Use a joined machine in `combined` or `watchdog-only`
mode. Start with a working local check, for example `pulse`. A trusted Hub
administrator must enable that exact machine ID on a compatible Hub.
Ordinary telemetry continues independently. Monitor mode sends no health
reports. Watchdog-only sends no telemetry batches.

1. Run `tinytop packwatch hub preview --share pulse`. This sends nothing.
   Verify the host, port, `recipient.machine_id` and check labels. Labels are
   visible to authorized Hub readers. Avoid names containing private details.
   Local-only checks, peer reports and targets cannot be selected.
2. Give the Hub administrator the machine ID. Never share the link file.
   The administrator enables that ID using the Hub's `--packwatch-machine`
   option. Allowing a machine grants no access to peer observations.
3. Use the exact selection and confirmation from the preview. For example,
   with the preview value in the shell variable `confirmation`, run
   `tinytop packwatch hub on --share pulse --confirm "$confirmation"`.
   Use a comma-separated list for multiple labels. A new configuration,
   enrollment or destination requires a fresh preview and confirmation.
4. Run `tinytop packwatch hub status`. Verify `last_result`, age since the
   last success and skipped attempts. A local grant alone cannot establish
   delivery. An earlier Hub may return `unsupported_or_invalid_reply`.
   For `not_enabled_on_hub`, check the ID on the Hub. For
   `restored_sender_reenroll`, the sender counter is behind the Hub.
   Re-enroll and repeat the selection. Never edit the counter.
5. Run `tinytop packwatch hub off` to cancel future reports. A report already
   received remains visible until it ages out or the administrator removes
   the machine from reporting. Disable reporting on both ends to roll back.
   Protect the private reporting file alongside the rest of the health store.

The Hub shows the latest local status, bounded reason, evidence age,
incident number, transition and delivery outcome for each selected check.
The full incident history stays local. An interruption can hide transitions
that occurred between uploads. Stale evidence cannot establish recovery.
The Hub cannot restart anything or send another notification for an incident.

## Across private sites

Keep the listener on loopback behind a dedicated, authenticated tunnel or
use an explicitly routed private address. Use separate loopback ports for
the two endpoints and forward each origin's advertised port unchanged.
Ensure the tunnel restarts independently of the monitored workload.
Pair only the intended neighbors. Check one local readiness target and an
independent end-to-end path before testing an outage. A tunnel problem can
leave the application available locally. Avoid drawing conclusions about
host power from a missing heartbeat. See the [two-site exercise](../reports/packwatch-sites.md).

## Optional local recovery on Linux

Recovery starts **off**. No peer, Hub, dashboard, webhook or settings import
can turn it on. Windows and macOS continue observing. One local installation
can watch one opted-in user service for recovery. Only use this on a service
you own and have approved for automatic starts. For an isolated exercise
run `python3 scripts/packwatch-recovery-qa.py /absolute/path/to/tinytop --run`
as a regular Linux user. This reloads the user manager, creates a temporary
unit, tests it and removes it. It prints the private evidence directory.

First configure a watchdog-only or combined profile. Use two enabled checks
with at least two consecutive failures each. Keep freshness at most 60 seconds
and allow time for the recovery threshold plus one interval in under 120 seconds.
Use an unauthenticated HTTP endpoint on 127.0.0.1 or [::1] with an explicit
port, a 2xx success code and no query or fragment. The service owner must
verify that the endpoint belongs to that unit.

```sh
tinytop packwatch check add service --id app --name user:demo.service
tinytop packwatch check add http --id app-ready --url http://127.0.0.1:8080/ready
tinytop packwatch recovery preview --service app --ready app-ready
```

Review the pair. Put the exact returned `documentation` value after
`Documentation=` under [Unit] in the selected unit file. This marker binds
the unit, observer, state directory and endpoint. Use a regular file owned
by your account in ~/.config/systemd/user or your runtime systemd/user
directory. Only the owner may write it. The supported subset permits
Description, the single marker, Type=simple or exec, a direct absolute
ExecStart, Restart=no and optional WantedBy=default.target. No drop-ins,
aliases, hooks, manager retries or additional dependencies. Do not opt in
a wrapper, supervisor, interpreter running arbitrary input or a service
that controls other services. PackWatch trusts the account and installed
service code. It cannot constrain what that service does when started.

Reload with `systemctl --user daemon-reload` and verify normal operation
before continuing. Observe records local decisions without starting anything.

```sh
tinytop packwatch recovery observe --service app --ready app-ready
tinytop packwatch recovery status
tinytop packwatch recovery arm --confirm POLICY_ID
```

Use the ID returned by observe after reviewing the unit and checks. Status
shows the saved mode, budgets and recent decisions. An armed policy still
requires both fresh local incidents and a manager-confirmed unexpected
exit (code 1 through 199) from the same invocation for 60 seconds. A missing
service, an intentional stop, a signal or a remote failure cannot qualify.
PackWatch rechecks both probes and the unit, reserves an attempt and asks
the same user manager to start that unit. It never elevates privileges.
A manager success still requires fresh successful checks within 120 seconds.

**Before maintenance** run `tinytop packwatch recovery off` and verify off.
If the edit lock is busy, retry after dispatch ends. Systemd cannot atomically
check failure and start, so an operator stop in that short gap can race a
start. Off prevents future starts and cannot recall an issued one. Remove
the marker and reload the manager to withdraw permission. After configuration
changes, use off, preview and observe again.

Each service gets one attempt per incident, a 30-minute cooldown and at most
two attempts in 24 hours across policy changes. A crash, timeout or uncertain
outcome can block more starts. Inspect the local status, service journal,
readiness and clock. With recovery off and the PackWatch runner stopped, use
`tinytop packwatch recovery reconcile --unit demo.service --confirm demo.service`
only after resolving the failure. This preserves incident and time limits.
Restart observation and verify health before considering a new grant.

## Preserve and restore

`config export` includes local targets. Protect the resulting JSON.
`config import --input -` accepts this versioned format on standard input
and requires the current profile, listener and alert choices to match.
Only import trusted definitions. Pairing material is separate.

The private directory beside the selected history file has the suffix
`.packwatch`. It contains `packwatch.sqlite`, locks and optionally
`identity.json` and `trust.json`. Restrict the directory to the service
account. The event limit is seven days or 10,000 rows, whichever comes
first. Open incidents are retained separately.

`tinytop packwatch mesh off` keeps local checks active.
`tinytop packwatch disable` selects monitoring and clears the listener
address. Restart to resume normal monitoring. Both preserve pairing
and history. The private recovery grant lives in
`recovery.json`. Its audit history retains 1,024 events and the latest 100
are visible in recovery status. Budgets persist for up to 256 units without
eviction. Before rollback, turn recovery off, stop the service and back up the private
directory, settings and history together. Restore only on the same
machine under the correct account. Keep recovery off during restore.
An older snapshot can also roll back budgets. Check actual starts against
the service journal and allow a full 24 hours before rearming if uncertain. Reconcile remote revocations before
resuming. Verify normal telemetry and the Hub link after rollback.
