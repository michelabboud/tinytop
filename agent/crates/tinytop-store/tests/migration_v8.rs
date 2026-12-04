use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use tinytop_store::{
    HistoryQuery, SqliteHistoryStore, SystemSnapshot,
    migration::{CREATE_SCHEMA_V7_SQL, SCHEMA_VERSION},
};
use tinytop_types::{
    CpuSnapshot, DiskIoSnapshot, IdentitySnapshot, LoadSnapshot, MemorySnapshot, NetworkIoSnapshot,
    PressureGroup, PressureSnapshot, RuntimeConfidence, RuntimeDetection, RuntimeKind,
    SwapSnapshot,
};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("tinytop-v8-{label}-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&path).expect("temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.path).ok();
    }
}

fn sample_with_io(read_bps: f64, rx_bps: f64) -> SystemSnapshot {
    SystemSnapshot {
        timestamp: "2026-12-04T08:00:00Z".to_string(),
        filesystems_captured_at_ms: Some(1_000),
        identity: IdentitySnapshot {
            hostname: "host".to_string(),
            platform: "linux".to_string(),
            arch: "x86_64".to_string(),
            distro: "Ubuntu".to_string(),
            kernel: "6.18.0".to_string(),
            runtime: RuntimeDetection {
                kind: RuntimeKind::Linux,
                confidence: RuntimeConfidence::High,
                reason: "fixture".to_string(),
            },
            uptime_seconds: 100,
        },
        cpu: CpuSnapshot {
            usage_percent: 20.0,
            cores: 8,
            times: None,
        },
        memory: MemorySnapshot {
            total_bytes: 16_000,
            available_bytes: 8_000,
            used_bytes: 8_000,
            used_percent: 50.0,
        },
        swap: SwapSnapshot {
            total_bytes: 4_000,
            free_bytes: 4_000,
            used_bytes: 0,
            used_percent: 0.0,
        },
        load: LoadSnapshot {
            one: 1.0,
            five: 0.8,
            fifteen: 0.5,
            runnable: Some(1),
            total_threads: Some(100),
            last_pid: Some(1000),
        },
        pressure: PressureGroup {
            cpu: PressureSnapshot::default(),
            memory: PressureSnapshot::default(),
            io: PressureSnapshot::default(),
        },
        filesystems: Vec::new(),
        processes: Vec::new(),
        gpus: Vec::new(),
        sensors: Vec::new(),
        disk_io: Some(DiskIoSnapshot {
            read_bytes_per_sec: read_bps,
            write_bytes_per_sec: read_bps / 2.0,
            read_iops: 120.0,
            write_iops: 60.0,
        }),
        network_io: Some(NetworkIoSnapshot {
            rx_bytes_per_sec: rx_bps,
            tx_bytes_per_sec: rx_bps / 4.0,
            rx_packets_per_sec: 400.0,
            tx_packets_per_sec: 150.0,
        }),
    }
}

#[tokio::test]
async fn v7_database_migrates_cleanly_to_v8_and_persists_and_prunes_io_samples() {
    let dir = TempDir::new("migrate-v7-to-v8");
    let db_path = dir.path.join("history.sqlite");
    let db_url = format!("sqlite://{}", db_path.display());

    // Build a genuine schema v7 database first.
    let opts = SqliteConnectOptions::new()
        .filename(&db_path)
        .create_if_missing(true);
    let raw_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .expect("raw v7 pool");
    for group in CREATE_SCHEMA_V7_SQL {
        sqlx::raw_sql(group)
            .execute(&raw_pool)
            .await
            .expect("apply v7 group");
    }
    let version_before: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&raw_pool)
        .await
        .expect("v7 version");
    assert_eq!(version_before, 7);
    raw_pool.close().await;

    // Connect with SqliteHistoryStore — should migrate v7 -> v8 atomically.
    let store = SqliteHistoryStore::connect(&db_url)
        .await
        .expect("connect should migrate v7 to v8");
    assert_eq!(store.user_version().await.expect("version"), SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 8);
    assert_eq!(store.integrity_check().await.expect("integrity"), "ok");

    // Persist two samples with Disk I/O and Network I/O and verify round-trip.
    store
        .insert_snapshot(10_000, &sample_with_io(2_000_000.0, 800_000.0))
        .await
        .expect("insert 1");
    store
        .insert_snapshot(20_000, &sample_with_io(4_000_000.0, 1_600_000.0))
        .await
        .expect("insert 2");

    let history = store
        .read_history(HistoryQuery {
            since_ms: Some(0),
            until_ms: None,
            limit: Some(10),
        })
        .await
        .expect("read history");
    assert_eq!(history.len(), 2);
    assert_eq!(
        history[0]
            .snapshot
            .disk_io
            .as_ref()
            .map(|d| d.read_bytes_per_sec),
        Some(2_000_000.0)
    );
    assert_eq!(
        history[1]
            .snapshot
            .network_io
            .as_ref()
            .map(|n| n.rx_bytes_per_sec),
        Some(1_600_000.0)
    );

    // Pruning L1 at cutoff 15_000 removes the older io_samples and net_samples too.
    assert_eq!(store.count_io_rows_older_than(15_000).await.expect("io"), 1);
    assert_eq!(
        store.count_net_rows_older_than(15_000).await.expect("net"),
        1
    );
    let pruned = store.prune_raw_history(15_000).await.expect("prune");
    assert_eq!(pruned, 1);
    assert_eq!(store.count_io_rows_older_than(15_000).await.expect("io"), 0);
    assert_eq!(
        store.count_net_rows_older_than(15_000).await.expect("net"),
        0
    );
    assert_eq!(store.count_io_rows_older_than(30_000).await.expect("io"), 1);
    assert_eq!(
        store.count_net_rows_older_than(30_000).await.expect("net"),
        1
    );

    store.close().await.expect("close");
}
