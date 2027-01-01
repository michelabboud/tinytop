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
