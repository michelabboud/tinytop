# Device history storage measurement

2027-01-01 · [Plan](../plans/2027-01-01-long-range-device-history.md), task 0

Run `python3 scripts/measure-device-history.py` with SQLite dbstat support.
SQLite 3.45.1 created four independent in-memory databases. Each used the
proposed WITHOUT ROWID key, fractional readings, 5 channels per chip and
time-ordered writes. The 1-minute tier retains 30 days, the 5-minute tier 90
days, and the hourly tier 730 days. Both optional tiers were enabled. All
cases include 12,288 bytes for the schema, series table and its unique index.

| Channels | Coarse tiers | 1 minute (bytes) | 5 minutes (bytes) | 1 hour (bytes) | Total (bytes) |
| ---: | --- | ---: | ---: | ---: | ---: |
| 5 | Every channel | 10,149,888 | 6,090,752 | 4,239,360 | 20,492,288 |
| 5 | Hottest per chip | 10,149,888 | 1,253,376 | 860,160 | 12,275,712 |
| 60 | Every channel | 121,823,232 | 73,216,000 | 49,717,248 | 244,768,768 |
| 60 | Hottest per chip | 121,823,232 | 14,471,168 | 10,063,872 | 146,370,560 |

Coarser chip summaries saved about 40% in both cases but lost per-channel
identity. Keep all channels in the design for now. Both full-channel tests
fit the estimates of 22 MB and 260 MB. The sensor-only totals exclude
raw history, the write-ahead log, free pages after pruning and all unrelated
tables. No live data was accessed or migrated.

## Mixed-device and retention check

The same script also builds two disposable databases with every sensor
retained. It adds load, memory and temperature for each GPU, total disk
reads and writes, and network traffic in each direction. The series have
distinct values so a fold across devices changes the expected mean.

[Ubuntu 24.04 CI, job 164766900953](https://github.com/michelabboud/tinytop/actions/runs/53206989730/job/164766900953)
ran the script on SQLite 3.45.1 at merge candidate `2c6a60b`
(`7fed8ad` plus `178b8d4`). Both histories retained their target row counts.

| Sensors | GPUs | Series | Starting bytes | Final bytes | Free bytes after pruning | Late samples | Expired rows |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 5 | 1 | 12 | 48,390,144 | 48,394,240 | 8,192 | 288 | 21,024 |
| 60 | 2 | 70 | 283,238,400 | 283,279,360 | 4,096 | 1,680 | 122,640 |

Each scenario starts with all three tiers at capacity. It then advances
one day in 1,440 transactions, one per simulated minute. Every hour, after
both coarse tiers have been written, one delayed reading per series
changes the first minute. The script refolds its five-minute and hourly
parents and compares the result to the 60 individual minutes. The late
reading raises the maximum to 91.25 and the sample count from 720 to 721.
An unweighted average of five-minute means would fail this check.

SQLite used the primary key for both range reads and per-series pruning
in all three tiers. All 1,968 late readings yielded the expected sample
count, weighted mean, minimum and maximum. Starting and final bytes
measure occupied pages via `dbstat`. Free pages are shown separately.

Allow about 283 MB of additional occupied storage for the larger workload
before raw history, journal space or migration overhead. This in-memory
experiment establishes storage and fold behavior. File-backed throughput,
migration recovery and hardware-specific variation remain outside this
experiment. No production migration ran.
