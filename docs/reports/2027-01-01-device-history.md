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
fit the estimates of 22 MB and 260 MB. Before adopting a schema, measure
mixed devices and late data under sustained writes. These numbers exclude
raw history, the write-ahead log, free pages after pruning and all unrelated
tables. No live data was accessed or migrated.

## Mixed-device and retention check

The same script also builds two disposable databases with every sensor
retained. It adds load, memory and temperature for each GPU, total disk
reads and writes, and network traffic in each direction. The series have
distinct values so a fold across devices changes the expected mean.

| Sensors | GPUs | Series | Expected late samples in 24 hours | Expected expired rows |
| ---: | ---: | ---: | ---: | ---: |
| 5 | 1 | 12 | 288 | 21,024 |
| 60 | 2 | 70 | 1,680 | 122,640 |

Each scenario starts with all three tiers at capacity. It then advances
one day in 1,440 transactions, one per simulated minute. Every hour, after
both coarse tiers have been written, one delayed reading per series
changes the first minute. The script refolds its five-minute and hourly
parents and compares the result to the 60 individual minutes. The late
reading raises the maximum to 91.25 and the sample count from 720 to 721.
An unweighted average of five-minute means would fail this check.

The script requires an indexed time range for reads and per-series
pruning. It checks final row counts at every tier and prints occupied
bytes before and after the day, free pages in bytes, expired rows and
late sample counts. The table above gives expected counts pending the
measurement run. No production migration is part of this experiment.
