use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::Value as JsonValue;
use sqlx::{Row, SqlitePool, sqlite::SqliteConnectOptions, sqlite::SqlitePoolOptions};
use tinytop_store::{
    HistoryQuery, SqliteHistoryStore, StoreError,
    migration::{CREATE_SCHEMA_V6_SQL, SCHEMA_VERSION},
    pre_v6_image_path,
};
use tinytop_types::{
    CpuSnapshot, FilesystemSnapshot, IdentitySnapshot, LoadSnapshot, MemorySnapshot, PressureGroup,
    PressureSnapshot, RuntimeConfidence, RuntimeDetection, RuntimeKind, SwapSnapshot,
    SystemSnapshot,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDatabase {
    dir: PathBuf,
    path: PathBuf,
    url: String,
}

impl TempDatabase {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "tinytop-v7-{label}-{}-{nanos}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("history.sqlite");
        let url = format!("sqlite://{}", path.display());
        Self { dir, path, url }
    }

    async fn raw_pool(&self, create: bool) -> SqlitePool {
        let options = SqliteConnectOptions::new()
            .filename(&self.path)
            .create_if_missing(create);
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("raw pool")
    }
}

impl Drop for TempDatabase {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn apply_v6_schema(pool: &SqlitePool) {
    for group in CREATE_SCHEMA_V6_SQL {
        sqlx::raw_sql(group)
            .execute(pool)
            .await
            .expect("v6 DDL group");
    }
}

async fn user_version(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await
        .expect("user_version")
}

async fn table_info(
    pool: &SqlitePool,
    table: &str,
) -> Vec<(i64, String, String, i64, Option<String>, i64)> {
    let sql = match table {
        "fs_volumes" => "PRAGMA table_info(fs_volumes)",
        "fs_mounts" => "PRAGMA table_info(fs_mounts)",
        "fs_volume_samples" => "PRAGMA table_info(fs_volume_samples)",
        "fs_mount_events" => "PRAGMA table_info(fs_mount_events)",
        other => panic!("unsupported table {other}"),
    };
    sqlx::query(sql)
        .fetch_all(pool)
        .await
        .expect("table_info")
        .into_iter()
        .map(|row| {
            (
                row.get("cid"),
                row.get("name"),
                row.get("type"),
                row.get("notnull"),
                row.get("dflt_value"),
                row.get("pk"),
            )
        })
        .collect()
}

async fn index_names(pool: &SqlitePool, table: &str) -> Vec<String> {
    let sql = match table {
        "fs_volumes" => "PRAGMA index_list(fs_volumes)",
        "fs_mounts" => "PRAGMA index_list(fs_mounts)",
        "fs_volume_samples" => "PRAGMA index_list(fs_volume_samples)",
        "fs_mount_events" => "PRAGMA index_list(fs_mount_events)",
        other => panic!("unsupported index table {other}"),
    };
    let mut names: Vec<String> = sqlx::query(sql)
        .fetch_all(pool)
        .await
        .expect("index_list")
        .into_iter()
        .map(|row| row.get("name"))
        .collect();
    names.sort();
    names
}

fn make_fs(
    mount: &str,
    filesystem: &str,
    fs_type: &str,
    size_bytes: u64,
    used_bytes: u64,
) -> FilesystemSnapshot {
    let available_bytes = size_bytes.saturating_sub(used_bytes);
    let used_percent = if size_bytes > 0 {
        (used_bytes as f64 / size_bytes as f64) * 100.0
    } else {
        0.0
    };
    FilesystemSnapshot {
        filesystem: filesystem.to_string(),
        fs_type: fs_type.to_string(),
        size_bytes,
        used_bytes,
        available_bytes,
        used_percent,
        mount: mount.to_string(),
        read_only: false,
        inode_used_percent: Some(12.5),
        inode_used: Some(1_000),
        inode_total: Some(8_000),
    }
}

fn make_snapshot(fs_stamp_ms: i64, filesystems: Vec<FilesystemSnapshot>) -> SystemSnapshot {
    SystemSnapshot {
        timestamp: "2026-12-04T00:00:00.000Z".to_string(),
        filesystems_captured_at_ms: Some(fs_stamp_ms),
        identity: IdentitySnapshot {
            hostname: "v7-host".to_string(),
            platform: "linux".to_string(),
            arch: "x86_64".to_string(),
            distro: "Ubuntu 24.04".to_string(),
            kernel: "6.6.87".to_string(),
            runtime: RuntimeDetection {
                kind: RuntimeKind::Wsl,
                confidence: RuntimeConfidence::High,
                reason: "fixture".to_string(),
            },
            uptime_seconds: 100,
        },
        cpu: CpuSnapshot {
            usage_percent: 15.0,
            cores: 8,
            times: None,
        },
        memory: MemorySnapshot {
            total_bytes: 16_000_000_000,
            available_bytes: 12_000_000_000,
            used_bytes: 4_000_000_000,
            used_percent: 25.0,
        },
        swap: SwapSnapshot {
            total_bytes: 4_000_000_000,
            free_bytes: 4_000_000_000,
            used_bytes: 0,
            used_percent: 0.0,
        },
        load: LoadSnapshot {
            one: 0.5,
            five: 0.4,
            fifteen: 0.3,
            runnable: Some(1),
            total_threads: Some(100),
            last_pid: Some(500),
        },
        pressure: PressureGroup {
            cpu: PressureSnapshot {
                some: None,
                full: None,
            },
            memory: PressureSnapshot {
                some: None,
                full: None,
            },
            io: PressureSnapshot {
                some: None,
                full: None,
            },
        },
        filesystems,
        processes: Vec::new(),
        gpus: Vec::new(),
        sensors: Vec::new(),
        disk_io: None,
        network_io: None,
    }
}

async fn seed_populated_v6(pool: &SqlitePool) {
    sqlx::query("PRAGMA journal_mode = WAL")
        .execute(pool)
        .await
        .expect("wal mode");
    apply_v6_schema(pool).await;
    sqlx::query(
        r#"
        INSERT INTO host_identity (
          identity_id, first_seen_ms, hostname, platform, arch, distro, kernel,
          runtime_kind, runtime_confidence, runtime_reason
        ) VALUES (1, 1000, 'v6-host', 'linux', 'x86_64', 'Ubuntu', '6.6', 'WSL', 'high', 'fixture')
        "#,
    )
    .execute(pool)
    .await
    .expect("seed identity");

    for (sample_id, ts) in [(1_i64, 1_000_i64), (2, 2_000), (3, 3_000)] {
        sqlx::query(
            r#"
            INSERT INTO metric_samples (
              sample_id, captured_at_ms, snapshot_timestamp, hostname, runtime_kind,
              cpu_usage_percent, cpu_cores, memory_used_percent, memory_used_bytes,
              memory_total_bytes, swap_used_percent, swap_used_bytes, swap_total_bytes,
              load_one, load_five, load_fifteen, load_percent, runnable_threads,
              total_threads, root_used_percent, identity_id, uptime_seconds,
              memory_available_bytes, swap_free_bytes, last_pid, filesystems_captured_at_ms
            ) VALUES (
              ?1, ?2, '2026-12-04T00:00:00Z', 'v6-host', 'WSL',
              10.0, 8, 25.0, 4000, 16000, 0.0, 0, 4000,
              0.5, 0.4, 0.3, 6.25, 1, 100, 50.0, 1, 100, 12000, 4000, 500, ?2
            )
            "#,
        )
        .bind(sample_id)
        .bind(ts)
        .execute(pool)
        .await
        .expect("seed metric_sample");
    }

    // Seed:
    // - 3 bind mounts of /dev/sdd (ext4, 1000 GiB) at t=1000
    // - 2 equal-sized tmpfs mounts (/run, /dev/shm) at t=1000 with different used_bytes
    // - 2 equal-sized ramfs mounts (/r1, /r2) at t=1000 with different used_bytes
    // - 2 equal-sized overlay mounts (/o1, /o2) at t=1000 with different used_bytes
    // - /data on /dev/sdb (100 GiB) at t=1000, unmounted at t=2000, remounted resized (200 GiB) at t=3000
    type SeedFsRow<'a> = (i64, &'a str, &'a str, &'a str, i64, i64, i64, f64);
    let fs_rows: &[SeedFsRow<'_>] = &[
        (
            1_000, "/", "/dev/sdd", "ext4", 1_000_000, 500_000, 500_000, 50.0,
        ),
        (
            1_000,
            "/mnt/wsl/docker-desktop-bind-mounts/a",
            "/dev/sdd",
            "ext4",
            1_000_000,
            500_100,
            499_900,
            50.01,
        ),
        (
            1_000,
            "/mnt/wsl/docker-desktop-bind-mounts/b",
            "/dev/sdd",
            "ext4",
            1_000_000,
            500_200,
            499_800,
            50.02,
        ),
        (1_000, "/run", "tmpfs", "tmpfs", 64_000, 4_000, 60_000, 6.25),
        (
            1_000, "/dev/shm", "tmpfs", "tmpfs", 64_000, 20_000, 44_000, 31.25,
        ),
        (1_000, "/r1", "ramfs", "ramfs", 0, 1_000, 0, 0.0),
        (1_000, "/r2", "ramfs", "ramfs", 0, 9_000, 0, 0.0),
        (
            1_000, "/o1", "overlay", "overlay", 500_000, 100_000, 400_000, 20.0,
        ),
        (
            1_000, "/o2", "overlay", "overlay", 500_000, 250_000, 250_000, 50.0,
        ),
        (
            1_000, "/data", "/dev/sdb", "ext4", 100_000, 40_000, 60_000, 40.0,
        ),
        (
            3_000, "/data", "/dev/sdb", "ext4", 200_000, 80_000, 120_000, 40.0,
        ),
    ];
    for &(ts, mount, fs_name, fs_type, size, used, avail, pct) in fs_rows {
        sqlx::query(
            r#"
            INSERT INTO fs_samples (
              captured_at_ms, mount, filesystem, fs_type, size_bytes,
              used_bytes, available_bytes, used_percent, inode_used_percent, inode_used, inode_total
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 10.0, 100, 1000)
            "#,
        )
        .bind(ts)
        .bind(mount)
        .bind(fs_name)
        .bind(fs_type)
        .bind(size)
        .bind(used)
        .bind(avail)
        .bind(pct)
        .execute(pool)
        .await
        .expect("seed fs_samples");
    }

    for (ts, mount, present) in [
        (1_000_i64, "/", 1_i64),
        (1_000, "/mnt/wsl/docker-desktop-bind-mounts/a", 1),
        (1_000, "/mnt/wsl/docker-desktop-bind-mounts/b", 1),
        (1_000, "/run", 1),
        (1_000, "/dev/shm", 1),
        (1_000, "/r1", 1),
        (1_000, "/r2", 1),
        (1_000, "/o1", 1),
        (1_000, "/o2", 1),
        (1_000, "/data", 1),
        (2_000, "/data", 0),
        (3_000, "/data", 1),
    ] {
        sqlx::query(
            "INSERT INTO fs_mount_events (captured_at_ms, mount, present) VALUES (?1, ?2, ?3)",
        )
        .bind(ts)
        .bind(mount)
        .bind(present)
        .execute(pool)
        .await
        .expect("seed fs_mount_events");
    }
}

#[tokio::test]
async fn fresh_v7_and_migrated_v6_schemas_are_identical() {
    // Break caught: fresh v7 DDL and migrated v6→v7 DDL drift in columns or indexes.
    assert_eq!(SCHEMA_VERSION, 8);

    let fresh = TempDatabase::new("fresh-v7");
    SqliteHistoryStore::connect(&fresh.url)
        .await
        .expect("fresh v7 connect")
        .close()
        .await
        .expect("fresh close");

    let migrated = TempDatabase::new("migrated-v6");
    let pool = migrated.raw_pool(true).await;
    seed_populated_v6(&pool).await;
    pool.close().await;
    SqliteHistoryStore::connect(&migrated.url)
        .await
        .expect("migrated v6 connect")
        .close()
        .await
        .expect("migrated close");

    let fresh_pool = fresh.raw_pool(false).await;
    let migrated_pool = migrated.raw_pool(false).await;
    assert_eq!(user_version(&fresh_pool).await, 8);
    assert_eq!(user_version(&migrated_pool).await, 8);

    for pool in [&fresh_pool, &migrated_pool] {
        let legacy_exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'fs_samples'",
        )
        .fetch_one(pool)
        .await
        .expect("legacy table check");
        assert_eq!(legacy_exists, 0, "fs_samples must not exist in schema v7");
    }

    for table in [
        "fs_volumes",
        "fs_mounts",
        "fs_volume_samples",
        "fs_mount_events",
    ] {
        assert_eq!(
            table_info(&migrated_pool, table).await,
            table_info(&fresh_pool, table).await,
            "table_info mismatch on {table}"
        );
        assert_eq!(
            index_names(&migrated_pool, table).await,
            index_names(&fresh_pool, table).await,
            "index_list mismatch on {table}"
        );
    }
    fresh_pool.close().await;
    migrated_pool.close().await;
}

#[tokio::test]
async fn populated_v6_creates_verified_pre_v6_backup_and_migrates_preserving_history() {
    // Break caught: v6→v7 drops legacy rows without creating/verifying a backup,
    // merges virtual filesystems, or loses mount disappearance/resize fidelity.
    let fixture = TempDatabase::new("backup-and-migrate");
    let pool = fixture.raw_pool(true).await;
    seed_populated_v6(&pool).await;
    pool.close().await;

    let store = SqliteHistoryStore::connect(&fixture.url)
        .await
        .expect("v6 should migrate cleanly to v7");

    let backup_path = pre_v6_image_path(&fixture.path.canonicalize().expect("canonical"));
    assert!(
        backup_path.exists(),
        "verified .pre-v6.sqlite backup must exist"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&backup_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let backup_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&backup_path)
                .read_only(true),
        )
        .await
        .expect("open backup");
    assert_eq!(user_version(&backup_pool).await, 6);
    let backup_integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&backup_pool)
        .await
        .expect("backup integrity");
    assert_eq!(backup_integrity, "ok");
    let backup_fs_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_samples")
        .fetch_one(&backup_pool)
        .await
        .expect("backup fs_samples count");
    assert_eq!(backup_fs_rows, 11);
    backup_pool.close().await;

    let raw = fixture.raw_pool(false).await;
    assert_eq!(user_version(&raw).await, 8);
    // Volumes: 1 for /dev/sdd + 2 tmpfs + 2 ramfs + 2 overlay + 2 sizes of /dev/sdb = 9 volumes.
    let volume_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volumes")
        .fetch_one(&raw)
        .await
        .expect("volume count");
    assert_eq!(volume_count, 9);
    // The 3 bind-mount aliases of /dev/sdd at t=1000 collapsed to 1 volume sample row (11 -> 9 rows).
    let volume_sample_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples")
        .fetch_one(&raw)
        .await
        .expect("volume sample count");
    assert_eq!(volume_sample_count, 9);

    let marker_json: String = sqlx::query_scalar(
        "SELECT details_json FROM app_events WHERE marker_type = 'schemaMigrated' AND label = 'SQLite schema migrated from v6 to v7'",
    )
    .fetch_one(&raw)
    .await
    .expect("v7 migration marker");
    let details: JsonValue = serde_json::from_str(&marker_json).expect("marker JSON");
    assert_eq!(details["fromVersion"], 6);
    assert_eq!(details["toVersion"], 7);
    assert_eq!(details["legacyFsRows"], 11);
    assert_eq!(details["volumesInterned"], 9);
    assert_eq!(details["volumeSampleRows"], 9);

    // Verify assembled history preserves every mount, virtual fs isolation, unmount, and resize.
    let history = store
        .read_history(HistoryQuery {
            since_ms: Some(0),
            until_ms: Some(5_000),
            limit: Some(10),
        })
        .await
        .expect("read migrated history");
    assert_eq!(history.len(), 3);

    // t=1000: /data present with 100_000 size; /run and /dev/shm distinct; /r1 & /r2 distinct; /o1 & /o2 distinct;
    // "/" wins over the longer docker bind-mount paths for /dev/sdd's canonical sample (500_000).
    let t1_fs = &history[0].snapshot.filesystems;
    assert_eq!(
        t1_fs.iter().find(|f| f.mount == "/").unwrap().used_bytes,
        500_000
    );
    assert_eq!(
        t1_fs.iter().find(|f| f.mount == "/run").unwrap().used_bytes,
        4_000
    );
    assert_eq!(
        t1_fs
            .iter()
            .find(|f| f.mount == "/dev/shm")
            .unwrap()
            .used_bytes,
        20_000
    );
    assert_eq!(
        t1_fs.iter().find(|f| f.mount == "/r1").unwrap().used_bytes,
        1_000
    );
    assert_eq!(
        t1_fs.iter().find(|f| f.mount == "/r2").unwrap().used_bytes,
        9_000
    );
    assert_eq!(
        t1_fs.iter().find(|f| f.mount == "/o1").unwrap().used_bytes,
        100_000
    );
    assert_eq!(
        t1_fs.iter().find(|f| f.mount == "/o2").unwrap().used_bytes,
        250_000
    );
    assert_eq!(
        t1_fs
            .iter()
            .find(|f| f.mount == "/data")
            .unwrap()
            .size_bytes,
        100_000
    );

    // t=2000: /data disappeared.
    let t2_fs = &history[1].snapshot.filesystems;
    assert!(t2_fs.iter().all(|f| f.mount != "/data"));

    // t=3000: /data reappeared on the resized 200_000 volume.
    let t3_fs = &history[2].snapshot.filesystems;
    let t3_data = t3_fs.iter().find(|f| f.mount == "/data").unwrap();
    assert_eq!(t3_data.size_bytes, 200_000);
    assert_eq!(t3_data.used_bytes, 80_000);

    // /api/history/filesystems for /data returns both its t=1000 (100k) and t=3000 (200k) samples.
    let data_series = store
        .read_history_filesystems(
            HistoryQuery {
                since_ms: None,
                until_ms: None,
                limit: Some(10),
            },
            Some("/data"),
        )
        .await
        .expect("read_history_filesystems /data");
    assert_eq!(data_series.len(), 2);
    assert_eq!(
        (data_series[0].captured_at_ms, data_series[0].size_bytes),
        (1_000, 100_000)
    );
    assert_eq!(
        (data_series[1].captured_at_ms, data_series[1].size_bytes),
        (3_000, 200_000)
    );

    raw.close().await;
    store.close().await.expect("close");
}

#[tokio::test]
async fn existing_pre_v6_backup_refuses_migration_without_modifying_v6_file() {
    // Break caught: v6→v7 overwrites an existing .pre-v6.sqlite backup or alters the DB before checking.
    let fixture = TempDatabase::new("existing-pre-v6");
    let pool = fixture.raw_pool(true).await;
    seed_populated_v6(&pool).await;
    pool.close().await;

    let backup_path = pre_v6_image_path(&fixture.path.canonicalize().expect("canonical"));
    fs::write(&backup_path, b"do-not-overwrite").expect("seed existing backup");
    let db_before = fs::read(&fixture.path).expect("db before");

    let err = SqliteHistoryStore::connect(&fixture.url)
        .await
        .expect_err("existing .pre-v6.sqlite must refuse migration");
    assert!(
        matches!(err, StoreError::Migration { .. }),
        "expected Migration refusal, got {err:?}"
    );
    assert_eq!(
        fs::read(&backup_path).expect("backup after"),
        b"do-not-overwrite"
    );
    assert_eq!(fs::read(&fixture.path).expect("db after"), db_before);
}

#[tokio::test]
async fn bad_v6_table_shape_rolls_back_leaving_v6_untouched() {
    // Break caught: unrecognised v6 schema is partially migrated instead of refused cleanly.
    let fixture = TempDatabase::new("bad-v6-shape");
    let pool = fixture.raw_pool(true).await;
    apply_v6_schema(&pool).await;
    sqlx::query("ALTER TABLE fs_samples ADD COLUMN unexpected_col TEXT")
        .execute(&pool)
        .await
        .expect("alter shape");
    pool.close().await;

    let err = SqliteHistoryStore::connect(&fixture.url)
        .await
        .expect_err("unexpected fs_samples column must refuse migration");
    assert!(
        matches!(err, StoreError::Migration { ref reason, .. } if reason.contains("does not recognise fs_samples")),
        "expected shape refusal, got {err:?}"
    );

    let verify = fixture.raw_pool(false).await;
    assert_eq!(user_version(&verify).await, 6);
    verify.close().await;
}

#[tokio::test]
async fn three_thousand_bind_mount_aliases_collapse_to_one_volume_sample_per_capture_within_budget()
{
    // Break caught (T4 regression gate — fails on v6): 3,000 bind mounts of one
    // disk multiply volume sample rows by 3,000× and make steady-state writes slow.
    let fixture = TempDatabase::new("three-thousand-aliases");
    let store = SqliteHistoryStore::connect(&fixture.url)
        .await
        .expect("store");
    let raw = fixture.raw_pool(false).await;

    let gib = 1_073_741_824_u64;
    let build_filesystems = |sdd_used_gib: u64| {
        let mut list = Vec::with_capacity(3_002);
        list.push(make_fs(
            "/",
            "/dev/sdd",
            "ext4",
            1_000 * gib,
            sdd_used_gib * gib,
        ));
        list.push(make_fs("/mnt/c", "C:\\", "9p", 500 * gib, 200 * gib));
        for i in 0..3_000 {
            list.push(make_fs(
                &format!("/mnt/wsl/docker-desktop-bind-mounts/Ubuntu/alias-{i:04}"),
                "/dev/sdd",
                "ext4",
                1_000 * gib,
                // Real incident behavior: bind mounts reported slightly different bytes ms apart.
                sdd_used_gib * gib + (i as u64) * 4_096,
            ));
        }
        list
    };

    // Capture 1: initial mount interning (3,002 mounts → 2 volumes, 2 volume samples).
    store
        .insert_snapshot(60_000, &make_snapshot(60_000, build_filesystems(400)))
        .await
        .expect("capture 1");

    // Captures 2 & 3: steady-state writes after mounts are interned, with >1 GiB delta on /dev/sdd.
    let started = Instant::now();
    store
        .insert_snapshot(120_000, &make_snapshot(120_000, build_filesystems(402)))
        .await
        .expect("capture 2");
    store
        .insert_snapshot(180_000, &make_snapshot(180_000, build_filesystems(404)))
        .await
        .expect("capture 3");
    let steady_elapsed = started.elapsed();

    let volume_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volumes")
        .fetch_one(&raw)
        .await
        .expect("volume count");
    let sample_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples")
        .fetch_one(&raw)
        .await
        .expect("sample count");

    assert_eq!(
        volume_count, 2,
        "3,001 aliases of /dev/sdd + C:\\ must collapse to 2 volumes"
    );
    assert_eq!(
        sample_count, 4,
        "expected 3 samples for /dev/sdd + 1 unchanged sample for C:\\ (v6 would write 9,004 rows)"
    );
    assert!(
        steady_elapsed.as_secs() < 5,
        "two steady-state captures over 3,000 aliases took {:?}; expected well under 5 s",
        steady_elapsed
    );

    raw.close().await;
    store.close().await.expect("close");
}

#[tokio::test]
async fn tmpfs_ramfs_and_overlay_never_merge_even_with_identical_device_and_size() {
    // Break caught: two equal-sized tmpfs, ramfs, or overlay mounts share one volume_id.
    let fixture = TempDatabase::new("virtual-fs-isolation");
    let store = SqliteHistoryStore::connect(&fixture.url)
        .await
        .expect("store");
    let raw = fixture.raw_pool(false).await;
    let gib = 1_073_741_824_u64;

    let first = make_snapshot(
        1_000,
        vec![
            make_fs("/run", "tmpfs", "tmpfs", 10 * gib, gib),
            make_fs("/dev/shm", "tmpfs", "tmpfs", 10 * gib, 2 * gib),
            make_fs("/r1", "ramfs", "ramfs", 10 * gib, gib),
            make_fs("/r2", "ramfs", "ramfs", 10 * gib, 3 * gib),
            make_fs("/o1", "overlay", "overlay", 10 * gib, gib),
            make_fs("/o2", "overlay", "overlay", 10 * gib, 4 * gib),
        ],
    );
    store.insert_snapshot(1_000, &first).await.expect("first");

    let second = make_snapshot(
        61_000,
        vec![
            make_fs("/run", "tmpfs", "tmpfs", 10 * gib, gib),
            make_fs("/dev/shm", "tmpfs", "tmpfs", 10 * gib, 5 * gib),
            make_fs("/r1", "ramfs", "ramfs", 10 * gib, gib),
            make_fs("/r2", "ramfs", "ramfs", 10 * gib, 6 * gib),
            make_fs("/o1", "overlay", "overlay", 10 * gib, gib),
            make_fs("/o2", "overlay", "overlay", 10 * gib, 7 * gib),
        ],
    );
    store
        .insert_snapshot(61_000, &second)
        .await
        .expect("second");

    let volume_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volumes")
        .fetch_one(&raw)
        .await
        .expect("volumes");
    assert_eq!(
        volume_count, 6,
        "every tmpfs/ramfs/overlay mount must own its own volume"
    );

    let history = store
        .read_history(HistoryQuery {
            since_ms: Some(0),
            until_ms: Some(100_000),
            limit: Some(10),
        })
        .await
        .expect("history");
    assert_eq!(history.len(), 2);
    let latest = &history[1].snapshot.filesystems;
    assert_eq!(
        latest
            .iter()
            .find(|f| f.mount == "/run")
            .unwrap()
            .used_bytes,
        gib
    );
    assert_eq!(
        latest
            .iter()
            .find(|f| f.mount == "/dev/shm")
            .unwrap()
            .used_bytes,
        5 * gib
    );
    assert_eq!(
        latest.iter().find(|f| f.mount == "/r1").unwrap().used_bytes,
        gib
    );
    assert_eq!(
        latest.iter().find(|f| f.mount == "/r2").unwrap().used_bytes,
        6 * gib
    );
    assert_eq!(
        latest.iter().find(|f| f.mount == "/o1").unwrap().used_bytes,
        gib
    );
    assert_eq!(
        latest.iter().find(|f| f.mount == "/o2").unwrap().used_bytes,
        7 * gib
    );

    raw.close().await;
    store.close().await.expect("close");
}

#[tokio::test]
async fn change_threshold_and_heartbeat_gate_volume_sample_writes_and_honor_custom_settings() {
    // Break caught: sub-threshold writes still spam rows, heartbeat fails to fire,
    // or changing the settings has no effect on live writes.
    let fixture = TempDatabase::new("threshold-and-heartbeat");
    let store = SqliteHistoryStore::connect(&fixture.url)
        .await
        .expect("store");
    let raw = fixture.raw_pool(false).await;
    let mib = 1_048_576_u64;
    let gib = 1_024 * mib;
    let min = 60_000_i64;

    // Default settings: 1 GiB threshold, 15 min heartbeat.
    // t=0: first capture always writes (row 1).
    store
        .insert_snapshot(
            0,
            &make_snapshot(
                0,
                vec![make_fs("/", "/dev/sdd", "ext4", 500 * gib, 100 * gib)],
            ),
        )
        .await
        .expect("t=0");
    // t=5m, +500 MiB (< 1 GiB, < 15m): suppressed.
    store
        .insert_snapshot(
            5 * min,
            &make_snapshot(
                5 * min,
                vec![make_fs(
                    "/",
                    "/dev/sdd",
                    "ext4",
                    500 * gib,
                    100 * gib + 500 * mib,
                )],
            ),
        )
        .await
        .expect("t=5m");
    let count_after_small: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples")
        .fetch_one(&raw)
        .await
        .expect("count");
    assert_eq!(
        count_after_small, 1,
        "sub-threshold delta before heartbeat must be suppressed"
    );

    // t=6m, +1 GiB from stored baseline (101 GiB): triggers write (row 2).
    store
        .insert_snapshot(
            6 * min,
            &make_snapshot(
                6 * min,
                vec![make_fs("/", "/dev/sdd", "ext4", 500 * gib, 101 * gib)],
            ),
        )
        .await
        .expect("t=6m");
    let count_after_large: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples")
        .fetch_one(&raw)
        .await
        .expect("count");
    assert_eq!(
        count_after_large, 2,
        "delta >= 1 GiB must write a volume sample"
    );

    // t=21m (15m since t=6m), +4 KiB (< 1 GiB, >= 15m): heartbeat triggers write (row 3).
    store
        .insert_snapshot(
            21 * min,
            &make_snapshot(
                21 * min,
                vec![make_fs(
                    "/",
                    "/dev/sdd",
                    "ext4",
                    500 * gib,
                    101 * gib + 4_096,
                )],
            ),
        )
        .await
        .expect("t=21m");
    let count_after_heartbeat: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples")
        .fetch_one(&raw)
        .await
        .expect("count");
    assert_eq!(
        count_after_heartbeat, 3,
        "elapsed >= 15m heartbeat must write a volume sample"
    );

    // Now configure custom settings: 100 MiB threshold, 5 min heartbeat.
    let mut custom = store.get_settings().await.expect("settings");
    custom.filesystems.sample_change_threshold_bytes = (100 * mib) as i64;
    custom.filesystems.sample_heartbeat_minutes = 5;
    store
        .put_settings(&custom)
        .await
        .expect("put custom settings");

    // t=22m, +120 MiB (>= 100 MiB custom threshold): writes row 4.
    store
        .insert_snapshot(
            22 * min,
            &make_snapshot(
                22 * min,
                vec![make_fs(
                    "/",
                    "/dev/sdd",
                    "ext4",
                    500 * gib,
                    101 * gib + 120 * mib,
                )],
            ),
        )
        .await
        .expect("t=22m");
    // t=27m (5m since t=22m), unchanged: custom 5m heartbeat writes row 5.
    store
        .insert_snapshot(
            27 * min,
            &make_snapshot(
                27 * min,
                vec![make_fs(
                    "/",
                    "/dev/sdd",
                    "ext4",
                    500 * gib,
                    101 * gib + 120 * mib,
                )],
            ),
        )
        .await
        .expect("t=27m");

    let final_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples")
        .fetch_one(&raw)
        .await
        .expect("final count");
    assert_eq!(final_count, 5);

    raw.close().await;
    store.close().await.expect("close");
}

#[tokio::test]
async fn pruning_gone_shared_alias_preserves_volume_while_gone_dedicated_mount_prunes_and_can_remount()
 {
    // Break caught: pruning a gone bind-mount alias deletes the still-mounted shared
    // volume, OR pruning an orphaned volume leaves a stale volume_id in writer memory
    // causing an FK error if that volume is mounted again later.
    let fixture = TempDatabase::new("prune-orphan-and-remount");
    let store = SqliteHistoryStore::connect(&fixture.url)
        .await
        .expect("store");
    let raw = fixture.raw_pool(false).await;
    let gib = 1_073_741_824_u64;

    // t=1000: "/" and "/alias" share /dev/sdd; "/usb" has its own /dev/sdc.
    store
        .insert_snapshot(
            1_000,
            &make_snapshot(
                1_000,
                vec![
                    make_fs("/", "/dev/sdd", "ext4", 500 * gib, 100 * gib),
                    make_fs("/alias", "/dev/sdd", "ext4", 500 * gib, 100 * gib),
                    make_fs("/usb", "/dev/sdc", "ext4", 64 * gib, 10 * gib),
                ],
            ),
        )
        .await
        .expect("t=1000");

    // t=2000: "/alias" and "/usb" disappear; "/" remains.
    store
        .insert_snapshot(
            2_000,
            &make_snapshot(
                2_000,
                vec![make_fs("/", "/dev/sdd", "ext4", 500 * gib, 100 * gib)],
            ),
        )
        .await
        .expect("t=2000");

    // Prune with cutoff=10_000: "/alias" and "/usb" are gone before cutoff.
    store
        .prune_detail_history_batched(10_000, 100, None)
        .await
        .expect("prune");

    let remaining_volumes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volumes")
        .fetch_one(&raw)
        .await
        .expect("volumes");
    let remaining_mounts: Vec<String> =
        sqlx::query_scalar("SELECT mount FROM fs_mounts ORDER BY mount")
            .fetch_all(&raw)
            .await
            .expect("mounts");
    let remaining_samples: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples")
        .fetch_one(&raw)
        .await
        .expect("samples");
    assert_eq!(
        remaining_volumes, 1,
        "shared /dev/sdd volume stays; orphaned /dev/sdc is pruned"
    );
    assert_eq!(remaining_mounts, ["/"]);
    assert_eq!(
        remaining_samples, 1,
        "shared /dev/sdd keeps its carry-forward floor"
    );

    // t=20_000: /usb (/dev/sdc) is plugged back in — must re-intern cleanly without FK violation!
    store
        .insert_snapshot(
            20_000,
            &make_snapshot(
                20_000,
                vec![
                    make_fs("/", "/dev/sdd", "ext4", 500 * gib, 100 * gib),
                    make_fs("/usb", "/dev/sdc", "ext4", 64 * gib, 12 * gib),
                ],
            ),
        )
        .await
        .expect("remounting pruned volume must succeed without stale volume_id cache");

    let remounted_samples = store
        .read_history_filesystems(
            HistoryQuery {
                since_ms: Some(15_000),
                until_ms: Some(25_000),
                limit: Some(10),
            },
            Some("/usb"),
        )
        .await
        .expect("read remounted /usb");
    assert_eq!(remounted_samples.len(), 1);
    assert_eq!(remounted_samples[0].used_bytes, (12 * gib) as i64);

    raw.close().await;
    store.close().await.expect("close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn racing_v6_migrators_share_one_verified_backup() {
    // Break caught: a populated v6 file seen during a longer migration
    // chain lets two writers race to publish the same pre-image.
    let fixture = TempDatabase::new("race-backup");
    let pool = fixture.raw_pool(true).await;
    seed_populated_v6(&pool).await;
    pool.close().await;
    let (first, second) = tokio::join!(
        SqliteHistoryStore::connect(&fixture.url),
        SqliteHistoryStore::connect(&fixture.url)
    );
    for store in [first, second] {
        store.expect("concurrent migration").close().await.unwrap();
    }
    let pool = fixture.raw_pool(false).await;
    assert_eq!(user_version(&pool).await, SCHEMA_VERSION);
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM app_events WHERE label='SQLite schema migrated from v6 to v7'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    assert!(pre_v6_image_path(&fixture.path.canonicalize().unwrap()).exists());
    pool.close().await;
}
