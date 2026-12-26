# Restart during clock correction

Two independent OpenAI source reviewers examined 0d13a9d..75751ff.
Both held the merge. A daemon restart or reporting preference change discarded
pending replay. After the clock caught up, the sender resumed at the hub cursor
and skipped locally corrected minutes. The reviews shared a checkout and model
family. Neither ran the program.

All three new TLS cases failed against the original source, while the 31
existing cases passed. The same tests passed with [ADR 0058](../adr/0058-resume-pending-hub-replay.md).
They exercise a settings change, a replacement constructed from stale settings
and a restart after clock catch-up. The test hub retains its cursor. These
tests simulate the clock adjustment without changing any host clock.

The separate-host test addresses an ordinary disconnect. The first attempt
compared the stored last-seen timestamp before the hub flushed its ten-second
batch. The revised check allows that batch to finish before measuring the
outage, then checks for a missing CPU minute before restoring connectivity.

The 0.33.1 Linux client and 0.1.17 hub passed that separate-host exercise
through a loopback SSH tunnel. There was a single registration and one stored
row for the missing CPU minute after reconnect. Leaving kept the collector
alive. Temporary state was isolated from both hosts' normal configuration.

The 0.33.2 focused run passed 26 unit tests and 36 TLS tests, including
write failure and retry while live reports continue, plus rejection of replay
from another machine or token. A clock change entirely while the sender is
stopped remains undetectable. A failed first write is retried while running.
