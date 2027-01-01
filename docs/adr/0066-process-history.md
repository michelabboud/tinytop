# 0066 · Process identity, sampling and historical CPU

Accepted for implementation on 2027-01-01.

## Decision

Keep the process table fresh on every collection. If a manual collection or
a short timer interval crosses sysinfo's minimum CPU interval, wait only for
the time remaining. Start the timer immediately after process refresh so
that reading swap and other metrics counts toward the interval. An immediate
collection can take up to one extra CPU interval. Reusing the old table let
exited processes survive a tick. Refreshing early distorted the CPU divisor.

On Linux, confirm each new swap reading against the process start from
`/proc/<pid>/stat` after reading `status`. Compare with the start sysinfo
observed during table refresh. A missing, malformed or changed start makes
swap unknown. Sysinfo exposes seconds, so do not use or cache a swap reading
for a process born in the same second as the refresh. Retry on the next tick.
This costs an extra stat read for each known swap value scanned, including
full scans. The cache still keys quiet processes by PID and start second.

## Historical data

The first recorded `daemonStart` with version `0.15.1` is the boundary for the
old CPU divisor bug. Check the entire event history, even when the request
covers a smaller window. Emit `processCpuUnreliable: true` on affected
`/api/history` samples and `/api/history/processes` captures. A carried-forward
minute uses the process capture's own time. Keep raw numbers unchanged for
inspection. Show a warning in the table and process details, and omit these
CPU readings from the trend. Memory remains usable.

An absent marker makes no claim about accuracy. The event can be missing
after a skipped version or an import. The initial sample may precede its
daemon start event, so a first fixed sample can receive a conservative
warning. A later downgrade cannot be inferred from this boundary. A release
date would also misclassify machines upgraded at different times.

## Dashboard behavior

The saved memory preference survives visiting a CPU-only capture. Display
the actual CPU sort when the memory rank is absent, preserve explicit
column choices and announce a fallback only when requested. Keep the
disabled memory button focusable and explain why it is unavailable. Leave
unchanged status text alone while polling.
