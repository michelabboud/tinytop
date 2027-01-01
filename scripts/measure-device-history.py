"""Measure the proposed device rollups in isolated in-memory SQLite databases."""
import sqlite3
from contextlib import closing

# Mirror default tier retention in retention_ladder.rs, with optional tiers enabled.
TIERS = (("1m", 1, 30), ("5m", 5, 90), ("1h", 60, 730))
START_MS = 1_798_761_600_000
CHANNELS_PER_CHIP = 5


def measure(sensors, hottest):
    with closing(sqlite3.connect(":memory:")) as db:
        db.execute("PRAGMA foreign_keys=ON")
        db.execute("""CREATE TABLE device_series(
          series_id INTEGER PRIMARY KEY, metric TEXT NOT NULL, device TEXT NOT NULL,
          UNIQUE(metric,device))""")
        chips = sensors // CHANNELS_PER_CHIP
        db.executemany("INSERT INTO device_series VALUES(?, 'sensor', ?)", [
            (i + 1, f"hwmon-chip-{i // CHANNELS_PER_CHIP}-temp{i % CHANNELS_PER_CHIP + 1}")
            for i in range(sensors)
        ] + ([(sensors+i+1, f"hwmon-chip-{i}") for i in range(chips)] if hottest else []))
        sizes = []
        for tier, minutes, days in TIERS:
            table = f"device_rollups_{tier}"
            db.execute(f"""CREATE TABLE {table}(
               bucket_start_ms INTEGER NOT NULL,
               series_id INTEGER NOT NULL REFERENCES device_series(series_id),
               min REAL NOT NULL, avg REAL NOT NULL, max REAL NOT NULL, samples INTEGER NOT NULL,
               PRIMARY KEY(series_id, bucket_start_ms)) WITHOUT ROWID""")
            per_chip = hottest and minutes > 1
            buckets = days * 1440 // minutes
            # Time-major insertion, with fractional, non-integral samples.
            db.execute(f"""WITH RECURSIVE ticks(n) AS (
              VALUES(0) UNION ALL SELECT n+1 FROM ticks WHERE n+1 < ?)
              INSERT INTO {table} SELECT ? + n * ?, series_id,
                  40.25+n%8, 41.75+n%8, 43.125+n%8, ?
              FROM ticks CROSS JOIN device_series WHERE (series_id > ?) = ?""",
                       (buckets, START_MS, minutes * 60000, minutes * 12, sensors, per_chip))
            count = db.execute(f"SELECT count(*) FROM {table}").fetchone()[0]
            if count != buckets * (chips if per_chip else sensors):
                raise RuntimeError(f"Unexpected row count for {tier}")
            sizes.append(db.execute("SELECT sum(pgsize) FROM dbstat WHERE name=?", (table,)).fetchone()[0])
        total = db.execute("SELECT sum(pgsize) FROM dbstat").fetchone()[0]
        print(sensors, "hottest" if hottest else "all", *sizes, total-sum(sizes), total)


if __name__ == "__main__":
    print("SQLite", sqlite3.sqlite_version)
    print("sensors policy 1m_bytes 5m_bytes 1h_bytes metadata_and_index_bytes total_bytes")
    for channels in (5, 60):
        for aggregate in (False, True):
            measure(channels, aggregate)
