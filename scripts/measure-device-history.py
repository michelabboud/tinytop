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
            sizes.append(
                db.execute(
                    "SELECT sum(pgsize) FROM dbstat WHERE name=?", (table,)
                ).fetchone()[0]
            )
        total = db.execute("SELECT sum(pgsize) FROM dbstat").fetchone()[0]
        print(
            sensors, "hottest" if hottest else "all", *sizes, total - sum(sizes), total
        )


def mixed_history(sensors, gpus):
    """Roll a full ladder forward one day, including late samples each hour."""
    minute = 60_000
    series = (
        [("sensor", f"channel-{i}") for i in range(sensors)]
        + [
            (metric, f"gpu-{i}")
            for i in range(gpus)
            for metric in ("gpu.busy", "gpu.memory", "gpu.temperature")
        ]
        + [(metric, "") for metric in ("disk.read", "disk.write", "net.rx", "net.tx")]
    )
    count = len(series)
    ids = range(1, count + 1)
    end = START_MS - START_MS % (60 * minute)
    with closing(sqlite3.connect(":memory:")) as db:
        db.execute("PRAGMA foreign_keys=ON")
        db.execute("""CREATE TABLE device_series(
          series_id INTEGER PRIMARY KEY, metric TEXT NOT NULL, device TEXT NOT NULL,
          UNIQUE(metric,device))""")
        db.executemany("INSERT INTO device_series(metric,device) VALUES(?,?)", series)
        for tier, length, days in TIERS:
            db.execute(f"""CREATE TABLE device_rollups_{tier}(
              bucket_start_ms INTEGER NOT NULL,
              series_id INTEGER NOT NULL REFERENCES device_series(series_id),
              min REAL NOT NULL, avg REAL NOT NULL, max REAL NOT NULL, samples INTEGER NOT NULL,
              PRIMARY KEY(series_id,bucket_start_ms)) WITHOUT ROWID""")
            db.execute(
                f"""WITH RECURSIVE ticks(n) AS (
                VALUES(0) UNION ALL SELECT n+1 FROM ticks WHERE n+1 < ?)
                INSERT INTO device_rollups_{tier}
                SELECT ?+n*?,series_id,40.25+series_id/100.0,41.75+series_id/100.0,43.125+series_id/100.0,?
                FROM ticks CROSS JOIN device_series""",
                (
                    days * 1440 // length,
                    end - days * 1440 * minute,
                    length * minute,
                    length * 12,
                ),
            )
        db.commit()
        initial = db.execute("SELECT sum(pgsize) FROM dbstat").fetchone()[0]
        lookup = """SELECT min(min),sum(avg*samples)/sum(samples),max(max),sum(samples)
                    FROM device_rollups_{} WHERE series_id=? AND bucket_start_ms>=?
                    AND bucket_start_ms<?"""
        prune = "DELETE FROM device_rollups_{} WHERE series_id=? AND bucket_start_ms<?"
        for tier, _, _ in TIERS:
            for statement, args in (
                (lookup, (1, end - minute, end)),
                (prune, (1, end)),
            ):
                plan = db.execute(
                    "EXPLAIN QUERY PLAN " + statement.format(tier), args
                ).fetchone()[3]
                if "SEARCH" not in plan or "bucket_start_ms" not in plan:
                    raise RuntimeError(plan)
                print(tier, plan)

        def fold(source, target, start, length):
            for sid in ids:
                row = db.execute(
                    lookup.format(source), (sid, start, start + length * minute)
                ).fetchone()
                db.execute(
                    f"""INSERT INTO device_rollups_{target} VALUES(?,?,?,?,?,?)
                            ON CONFLICT(series_id,bucket_start_ms) DO UPDATE SET
                            min=excluded.min,avg=excluded.avg,max=excluded.max,samples=excluded.samples""",
                    (start, sid, *row),
                )

        deleted = 0
        for tick in range(1440):
            at = end + tick * minute
            with db:
                db.execute(
                    """INSERT INTO device_rollups_1m
                           SELECT ?,series_id,40.25+series_id/100.0,41.75+series_id/100.0,43.125+series_id/100.0,12 FROM device_series""",
                    (at,),
                )
                if (tick + 1) % 5 == 0:
                    fold("1m", "5m", at - 4 * minute, 5)
                if (tick + 1) % 60 == 0:
                    hour = at - 59 * minute
                    fold("5m", "1h", hour, 60)
                    # One delayed sample per series, at the start of a finished hour.
                    db.execute(
                        """UPDATE device_rollups_1m SET
                               avg=(avg*samples+91.25)/(samples+1),max=91.25,samples=samples+1
                               WHERE series_id IN (SELECT series_id FROM device_series)
                               AND bucket_start_ms=?""",
                        (hour,),
                    )
                    fold("1m", "5m", hour, 5)
                    fold("5m", "1h", hour, 60)
                    for sid in ids:
                        direct = db.execute(
                            lookup.format("1m"), (sid, hour, at + minute)
                        ).fetchone()
                        rolled = db.execute(
                            lookup.format("1h"), (sid, hour, at + minute)
                        ).fetchone()
                        expected_mean = ((41.75 + sid / 100.0) * 720 + 91.25) / 721
                        if (
                            direct[0] != 40.25 + sid / 100.0
                            or direct[2:] != (91.25, 721)
                            or abs(direct[1] - expected_mean) > 1e-10
                            or rolled[0] != direct[0]
                            or rolled[2:] != direct[2:]
                            or abs(rolled[1] - direct[1]) > 1e-10
                        ):
                            raise RuntimeError((sid, hour, direct, rolled))
                for tier, length, days in TIERS:
                    if (tick + 1) % length == 0:
                        cutoff = at + minute - days * 1440 * minute
                        deleted += db.executemany(
                            prune.format(tier), ((sid, cutoff) for sid in ids)
                        ).rowcount
        for tier, length, days in TIERS:
            count_after = db.execute(
                f"SELECT count(*) FROM device_rollups_{tier}"
            ).fetchone()[0]
            if count_after != count * (days * 1440 // length):
                raise RuntimeError((tier, count_after))
        if deleted != count * (1440 + 288 + 24):
            raise RuntimeError(deleted)
        total = db.execute("SELECT sum(pgsize) FROM dbstat").fetchone()[0]
        free = db.execute(
            "SELECT freelist_count*page_size FROM pragma_freelist_count,pragma_page_size"
        ).fetchone()[0]
        print("mixed", sensors, gpus, count, initial, total, free, deleted, count * 24)


if __name__ == "__main__":
    print("SQLite", sqlite3.sqlite_version)
    print(
        "sensors policy 1m_bytes 5m_bytes 1h_bytes metadata_and_index_bytes total_bytes"
    )
    for channels in (5, 60):
        for aggregate in (False, True):
            measure(channels, aggregate)
    print(
        "mixed sensors gpus series before_bytes after_bytes free_bytes pruned late_samples"
    )
    mixed_history(5, 1)
    mixed_history(60, 2)
