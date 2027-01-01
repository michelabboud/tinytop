use tinytop_store::retention_ladder::{RetentionLadder, TierKeep};
use tinytop_store::{
    DEFAULT_TOP_PROCESS_COUNT, DashboardSettings, DashboardThresholds, HistoryMarkerType,
    HistoryPointMode, HistoryPointsQuery, HistoryQuery, MAX_TOP_PROCESS_COUNT,
    MIN_TOP_PROCESS_COUNT, SqliteHistoryStore, StoreError,
};
use tinytop_types::{
    CpuSnapshot, CpuTimes, FilesystemSnapshot, IdentitySnapshot, LoadSnapshot, MemorySnapshot,
    PressureGroup, PressureSnapshot, ProcessSnapshot, RuntimeConfidence, RuntimeDetection,
    RuntimeKind, SwapSnapshot, SystemSnapshot,
};

#[tokio::test]
async fn sqlite_store_creates_missing_database_file() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time should be after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("tinytop-store-{stamp}"));
    std::fs::create_dir_all(&dir).expect("temp dir should be created");
    let db_path = dir.join("history.sqlite");
    let database_url = format!("sqlite://{}", db_path.display());

    let store = SqliteHistoryStore::connect(&database_url)
        .await
        .expect("store should create a missing SQLite file");
    store
        .insert_snapshot(1_000, &snapshot("2026-06-24T12:00:01Z", 10.0))
        .await
        .expect("insert should work after file creation");

    assert!(db_path.exists());
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(unix)]
#[tokio::test]
async fn history_and_backup_create_private_paths_without_changing_existing_modes() {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("tinytop-private-{}-{stamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    let unrelated = root.join("unrelated");
    fs::write(&unrelated, b"keep").unwrap();
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o644)).unwrap();

    let dir = root.join("data");
    let path = dir.join("history.sqlite");
    let store = SqliteHistoryStore::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    store
        .insert_snapshot(1_000, &snapshot("2026-06-24T12:00:01Z", 10.0))
        .await
        .unwrap();

    assert_eq!(mode(&dir), 0o700);
    for name in ["history.sqlite", "history.sqlite-wal", "history.sqlite-shm"] {
        assert_eq!(mode(&dir.join(name)), 0o600, "{name}");
    }
    let backup_dir = root.join("backups");
    let backup = backup_dir.join("history.sqlite");
    assert!(store.backup_to(&backup).await.unwrap() > 0);
    assert_eq!(mode(&backup_dir), 0o700);
    assert_eq!(mode(&backup), 0o600);
    assert!(store.backup_to(&unrelated).await.is_err());
    assert_eq!(mode(&root), 0o755);
    assert_eq!(mode(&unrelated), 0o644);
    assert_eq!(fs::read(unrelated).unwrap().as_slice(), b"keep");

    store.close().await.unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn backup_sql_failure_leaves_destination_available_for_retry() {
    let directory = std::env::temp_dir().join(format!(
        "tinytop-backup-#%23-retry-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    ));
    std::fs::create_dir(&directory).unwrap();
    let destination = directory.join("backup.sqlite");
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .unwrap();
    store.clone().close().await.unwrap();

    let error = store.backup_to(&destination).await.unwrap_err();
    assert!(matches!(error, StoreError::Sqlx(sqlx::Error::PoolClosed)));
    assert!(!destination.exists());
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);

    let retry = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .unwrap();
    assert!(retry.backup_to(&destination).await.unwrap() > 0);
    let copy = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&destination)
            .read_only(true),
    )
    .await
    .unwrap();
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&copy)
        .await
        .unwrap();
    assert!(version > 0, "the copy must contain the migrated schema");
    copy.close().await;
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    retry.close().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

fn snapshot(timestamp: &str, cpu: f64) -> SystemSnapshot {
    SystemSnapshot {
        timestamp: timestamp.to_string(),
        filesystems_captured_at_ms: None,
        identity: IdentitySnapshot {
            hostname: "devbox".to_string(),
            platform: "linux".to_string(),
            arch: "x86_64".to_string(),
            distro: "Ubuntu 24.04.2 LTS".to_string(),
            kernel: "6.8.0-52-generic".to_string(),
            runtime: RuntimeDetection {
                kind: RuntimeKind::Linux,
                confidence: RuntimeConfidence::High,
                reason: "fixture".to_string(),
            },
            uptime_seconds: 60,
        },
        cpu: CpuSnapshot {
            usage_percent: cpu,
            cores: 4,
            times: Some(CpuTimes::default()),
        },
        memory: MemorySnapshot {
            total_bytes: 100,
            available_bytes: 40,
            used_bytes: 60,
            used_percent: 60.0,
        },
        swap: SwapSnapshot {
            total_bytes: 10,
            free_bytes: 5,
            used_bytes: 5,
            used_percent: 50.0,
        },
        load: LoadSnapshot {
            one: 1.0,
            five: 2.0,
            fifteen: 3.0,
            runnable: Some(1),
            total_threads: Some(2),
            last_pid: Some(3),
        },
        pressure: PressureGroup {
            cpu: PressureSnapshot::default(),
            memory: PressureSnapshot::default(),
            io: PressureSnapshot::default(),
        },
        filesystems: vec![FilesystemSnapshot {
            filesystem: "/dev/sda1".to_string(),
            fs_type: "ext4".to_string(),
            size_bytes: 100,
            used_bytes: 50,
            available_bytes: 50,
            used_percent: 50.0,
            mount: "/".to_string(),
            read_only: false,
            inode_used_percent: Some(10.0),
            inode_used: Some(1),
            inode_total: Some(10),
        }],
        processes: vec![ProcessSnapshot {
            pid: 42,
            name: None,
            command: "tinytop".to_string(),
            cpu_percent: 1.0,
            memory_percent: 2.0,
            rss_bytes: 3,
            parent_pid: None,
            started_at: None,
            gpu_percent: None,
            swap_bytes: None,
            cpu_rank: None,
            memory_rank: None,
        }],
        gpus: Vec::new(),
        sensors: Vec::new(),
        disk_io: None,
        network_io: None,
    }
}

#[tokio::test]
async fn sqlite_store_inserts_latest_and_reads_history_oldest_first() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");

    store
        .insert_snapshot(1_000, &snapshot("2026-06-24T12:00:01Z", 10.0))
        .await
        .expect("insert first");
    store
        .insert_snapshot(2_000, &snapshot("2026-06-24T12:00:02Z", 20.0))
        .await
        .expect("insert second");

    let latest = store
        .read_history(HistoryQuery {
            limit: Some(1),
            ..HistoryQuery::default()
        })
        .await
        .expect("latest")
        .pop()
        .expect("row");
    assert_eq!(latest.captured_at_ms, 2_000);
    assert_eq!(latest.snapshot.cpu.usage_percent, 20.0);

    let stats = store.stats().await.expect("stats");
    assert_eq!(stats.sample_count, 2);
    assert_eq!(stats.oldest_captured_at_ms, Some(1_000));
    assert_eq!(stats.newest_captured_at_ms, Some(2_000));

    let integrity = store.integrity_check().await.expect("integrity check");
    assert_eq!(integrity, "ok");

    let history = store
        .read_history(HistoryQuery {
            since_ms: Some(0),
            until_ms: None,
            limit: Some(10),
        })
        .await
        .expect("history");

    assert_eq!(history.len(), 2);
    assert_eq!(history[0].captured_at_ms, 1_000);
    assert_eq!(history[1].captured_at_ms, 2_000);
}

#[tokio::test]
async fn sqlite_store_upserts_duplicate_sample_timestamps() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");

    store
        .insert_snapshot(1_000, &snapshot("2026-06-24T12:00:01Z", 10.0))
        .await
        .expect("insert first");
    store
        .insert_snapshot(1_000, &snapshot("2026-06-24T12:00:01Z", 99.0))
        .await
        .expect("upsert");

    let history = store
        .read_history(HistoryQuery {
            since_ms: Some(0),
            until_ms: None,
            limit: Some(10),
        })
        .await
        .expect("history");

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].snapshot.cpu.usage_percent, 99.0);
}

#[tokio::test]
async fn sqlite_store_persists_dashboard_settings() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time should be after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("tinytop-settings-{stamp}"));
    std::fs::create_dir_all(&dir).expect("temp dir should be created");
    let db_path = dir.join("history.sqlite");
    let database_url = format!("sqlite://{}", db_path.display());

    let store = SqliteHistoryStore::connect(&database_url)
        .await
        .expect("store should connect");

    let defaults = store
        .get_settings()
        .await
        .expect("default dashboard settings should be readable");
    assert_eq!(defaults.default_theme, "midnight");
    assert_eq!(defaults.default_layout, "standard");
    assert_eq!(defaults.default_graph_mode, "line");
    assert_eq!(defaults.default_history_window, "live");
    assert!(defaults.enabled_sections.status);
    assert!(defaults.enabled_sections.gpu);
    assert!(defaults.enabled_sections.thermals);
    assert_eq!(defaults.poll_interval_ms, 1_500);
    assert_eq!(defaults.top_process_count, 12);
    assert_eq!(defaults.top_process_count, DEFAULT_TOP_PROCESS_COUNT);

    // Eight was the previous default, so this row is also what an
    // upgraded install holds: a stored count must survive the new default.
    let mut settings = DashboardSettings {
        default_theme: "aurora".to_string(),
        default_layout: "bento".to_string(),
        default_graph_mode: "heatmap".to_string(),
        default_history_window: "1h".to_string(),
        poll_interval_ms: 3_000,
        retention_ladder: RetentionLadder {
            l1: TierKeep { keep_days: 4 },
            ..RetentionLadder::default()
        },
        top_process_count: 8,
        ..DashboardSettings::default()
    };
    settings.enabled_sections.gpu = false;
    settings.enabled_sections.thermals = false;
    store
        .put_settings(&settings)
        .await
        .expect("settings should persist");

    drop(store);
    let reopened = SqliteHistoryStore::connect(&database_url)
        .await
        .expect("store should reopen");
    let persisted = reopened
        .get_settings()
        .await
        .expect("settings should be readable after reconnect");

    assert_eq!(persisted.default_theme, "aurora");
    assert_eq!(persisted.default_layout, "bento");
    assert_eq!(persisted.default_graph_mode, "heatmap");
    assert_eq!(persisted.default_history_window, "1h");
    assert!(!persisted.enabled_sections.gpu);
    assert!(!persisted.enabled_sections.thermals);
    assert!(persisted.enabled_sections.status);
    assert_eq!(persisted.poll_interval_ms, 3_000);
    assert_eq!(persisted.retention_hours, 96);
    assert_eq!(persisted.retention_ladder.l1.keep_days, 4);
    assert_eq!(persisted.top_process_count, 8);

    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn top_process_count_outside_its_range_is_refused_and_not_stored() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("in-memory store should connect");
    let expected = format!(
        "topProcessCount must be between {MIN_TOP_PROCESS_COUNT} and {MAX_TOP_PROCESS_COUNT}"
    );
    assert_eq!(expected, "topProcessCount must be between 1 and 50");

    for rejected in [
        i64::MIN,
        -1,
        MIN_TOP_PROCESS_COUNT - 1,
        MAX_TOP_PROCESS_COUNT + 1,
        i64::MAX,
    ] {
        let candidate = DashboardSettings {
            top_process_count: rejected,
            ..DashboardSettings::default()
        };
        match store.put_settings(&candidate).await {
            Err(StoreError::Validation(message)) if message == expected => {}
            result => panic!("topProcessCount={rejected}: expected {expected:?}, got {result:?}"),
        }
    }
    assert_eq!(
        store
            .get_settings()
            .await
            .expect("settings should still read")
            .top_process_count,
        DEFAULT_TOP_PROCESS_COUNT,
        "a refused write must leave the default in place"
    );

    for accepted in [MIN_TOP_PROCESS_COUNT, MAX_TOP_PROCESS_COUNT] {
        let candidate = DashboardSettings {
            top_process_count: accepted,
            ..DashboardSettings::default()
        };
        let saved = store
            .put_settings(&candidate)
            .await
            .expect("a boundary value should be accepted");
        assert_eq!(saved.top_process_count, accepted);
    }
}

#[tokio::test]
async fn sqlite_store_persists_database_budget_settings() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");

    let defaults = store.get_settings().await.expect("settings");
    assert_eq!(defaults.target_database_bytes, 128 * 1024 * 1024);

    let settings = DashboardSettings {
        target_database_bytes: 256 * 1024 * 1024,
        ..DashboardSettings::default()
    };
    store
        .put_settings(&settings)
        .await
        .expect("settings should persist");

    let persisted = store.get_settings().await.expect("persisted settings");
    assert_eq!(persisted.target_database_bytes, 256 * 1024 * 1024);

    let too_small = DashboardSettings {
        target_database_bytes: 1024,
        ..DashboardSettings::default()
    };
    let error = store
        .put_settings(&too_small)
        .await
        .expect_err("small budget should fail validation")
        .to_string();
    assert!(error.contains("targetDatabaseBytes"));

    let too_large = DashboardSettings {
        target_database_bytes: 11 * 1024 * 1024 * 1024,
        ..DashboardSettings::default()
    };
    let error = store
        .put_settings(&too_large)
        .await
        .expect_err("large budget should fail validation")
        .to_string();
    assert!(error.contains("targetDatabaseBytes"));
}

#[tokio::test]
async fn sqlite_store_persists_load_and_critical_thresholds() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");

    let settings = DashboardSettings {
        thresholds: DashboardThresholds {
            cpu_warn: 70,
            cpu_critical: 90,
            memory_warn: 72,
            memory_critical: 92,
            disk_warn: 74,
            disk_critical: 94,
            load_warn: 65,
            load_critical: 88,
            pressure_warn: 10,
            pressure_critical: 25,
        },
        ..DashboardSettings::default()
    };

    store
        .put_settings(&settings)
        .await
        .expect("settings should persist");

    let persisted = store.get_settings().await.expect("settings");
    assert_eq!(persisted.thresholds.cpu_critical, 90);
    assert_eq!(persisted.thresholds.memory_critical, 92);
    assert_eq!(persisted.thresholds.disk_critical, 94);
    assert_eq!(persisted.thresholds.load_warn, 65);
    assert_eq!(persisted.thresholds.load_critical, 88);
    assert_eq!(persisted.thresholds.pressure_warn, 10);
    assert_eq!(persisted.thresholds.pressure_critical, 25);
}

#[tokio::test]
async fn sqlite_store_prunes_raw_history_by_cutoff() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");

    store
        .insert_snapshot(1_000, &snapshot("2026-06-24T12:00:01Z", 10.0))
        .await
        .expect("old insert");
    store
        .insert_snapshot(2_000, &snapshot("2026-06-24T12:00:02Z", 20.0))
        .await
        .expect("new insert");

    let deleted = store.prune_raw_history(1_500).await.expect("prune");
    assert_eq!(deleted, 1);

    let history = store
        .read_history(HistoryQuery {
            since_ms: Some(0),
            until_ms: None,
            limit: Some(10),
        })
        .await
        .expect("history");

    assert_eq!(history.len(), 1);
    assert_eq!(history[0].captured_at_ms, 2_000);
}

#[tokio::test]
async fn sqlite_store_tracks_one_minute_rollups_and_coverage() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");

    store
        .insert_snapshot(60_100, &snapshot("2026-06-24T12:01:00Z", 10.0))
        .await
        .expect("insert one");
    store
        .insert_snapshot(60_900, &snapshot("2026-06-24T12:01:01Z", 30.0))
        .await
        .expect("insert two");

    let coverage = store
        .history_coverage(&DashboardSettings::default())
        .await
        .expect("coverage");

    assert_eq!(coverage.sample_count, 2);
    assert_eq!(coverage.rollup_bucket_count, 1);
    assert_eq!(coverage.oldest_captured_at_ms, Some(60_100));
    assert_eq!(coverage.newest_captured_at_ms, Some(60_900));
    assert_eq!(coverage.retention_hours, 72);
    assert_eq!(coverage.rollup_retention_days, 30);
    assert_eq!(coverage.target_database_bytes, 128 * 1024 * 1024);
    assert!(coverage.database_budget_percent >= 0.0);
    assert!(coverage.database_bytes >= 0);
}

#[tokio::test]
async fn sqlite_store_reads_raw_and_rollup_history_points() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");

    store
        .insert_snapshot(60_100, &snapshot("2026-06-24T12:01:00Z", 10.0))
        .await
        .expect("insert one");
    store
        .insert_snapshot(60_900, &snapshot("2026-06-24T12:01:01Z", 30.0))
        .await
        .expect("insert two");
    store
        .insert_snapshot(120_100, &snapshot("2026-06-24T12:02:00Z", 50.0))
        .await
        .expect("insert three");

    let raw_points = store
        .read_history_points(HistoryPointsQuery {
            since_ms: Some(0),
            until_ms: None,
            limit: Some(10),
            source: HistoryPointMode::Raw,
        })
        .await
        .expect("raw points");
    assert_eq!(raw_points.len(), 3);
    assert_eq!(raw_points[0].captured_at_ms, 60_100);
    assert_eq!(raw_points[0].source.as_str(), "raw");
    assert_eq!(raw_points[0].sample_count, 1);
    assert_eq!(raw_points[2].cpu_usage_percent, 50.0);

    let rollup_points = store
        .read_history_points(HistoryPointsQuery {
            since_ms: Some(0),
            until_ms: None,
            limit: Some(10),
            source: HistoryPointMode::Rollup,
        })
        .await
        .expect("rollup points");
    assert_eq!(rollup_points.len(), 2);
    assert_eq!(rollup_points[0].source.as_str(), "rollup");
    assert_eq!(rollup_points[0].sample_count, 2);
    assert_eq!(rollup_points[0].cpu_usage_percent, 20.0);
    assert_eq!(rollup_points[1].cpu_usage_percent, 50.0);
}

#[tokio::test]
async fn sqlite_store_auto_none_limit_reads_every_matching_rollup_point() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time should be after epoch")
            .as_millis(),
    )
    .expect("current epoch milliseconds should fit in i64");

    for index in 0_i64..130 {
        let captured_at_ms = now - (129 - index) * 60_000;
        store
            .insert_snapshot(
                captured_at_ms,
                &snapshot("2026-08-29T00:00:00Z", index as f64),
            )
            .await
            .expect("rollup fixture should insert");
    }

    let points = store
        .read_history_points(HistoryPointsQuery {
            since_ms: Some(now - 2 * 86_400_000),
            until_ms: Some(now),
            limit: None,
            source: HistoryPointMode::Auto,
        })
        .await
        .expect("auto points should read");

    assert_eq!(points.len(), 130);
    assert!(points.iter().all(|point| point.source.as_str() == "rollup"));
}

#[tokio::test]
async fn process_cpu_warning_tracks_the_first_fixed_start_across_history_routes() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .unwrap();
    for at in [60_000, 120_000, 180_000] {
        store
            .insert_snapshot(at, &snapshot("2026-06-24T12:00:01Z", 10.0))
            .await
            .unwrap();
    }
    let before = store.read_history(HistoryQuery::default()).await.unwrap();
    assert!(before.iter().all(|s| !s.process_cpu_unreliable));
    for at in [180_000, 120_000] {
        store
            .record_event(
                at,
                HistoryMarkerType::DaemonStart,
                "Daemon started",
                serde_json::json!({"version": "0.15.1"}),
            )
            .await
            .unwrap();
    }
    let samples = store.read_history(HistoryQuery::default()).await.unwrap();
    let process_history = store
        .read_history_processes(HistoryQuery::default())
        .await
        .unwrap();
    for rows in [
        serde_json::to_value(&samples).unwrap(),
        serde_json::to_value(&process_history.captures).unwrap(),
    ] {
        assert_eq!(rows.as_array().unwrap().len(), 3);
        assert_eq!(rows[0]["processCpuUnreliable"], true);
        assert!(rows[1].get("processCpuUnreliable").is_none());
        assert!(rows[2].get("processCpuUnreliable").is_none());
    }
}

#[tokio::test]
async fn sqlite_store_reads_event_and_gap_history_markers() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");

    store
        .insert_snapshot(1_000, &snapshot("2026-06-24T12:00:01Z", 10.0))
        .await
        .expect("insert one");
    store
        .insert_snapshot(181_000, &snapshot("2026-06-24T12:03:01Z", 20.0))
        .await
        .expect("insert two");
    store
        .record_event(
            2_000,
            HistoryMarkerType::DaemonStart,
            "Daemon started",
            serde_json::json!({"pid": 123}),
        )
        .await
        .expect("record daemon start");
    store
        .record_event(
            3_000,
            HistoryMarkerType::SettingsChange,
            "Settings changed",
            serde_json::json!({"changed": ["pollIntervalMs"]}),
        )
        .await
        .expect("record settings change");

    let markers = store
        .read_history_markers(
            HistoryQuery {
                since_ms: Some(0),
                until_ms: None,
                limit: Some(10),
            },
            60_000,
        )
        .await
        .expect("markers");

    assert!(
        markers
            .iter()
            .any(|marker| marker.marker_type == HistoryMarkerType::DaemonStart)
    );
    assert!(
        markers
            .iter()
            .any(|marker| marker.marker_type == HistoryMarkerType::SettingsChange)
    );
    assert!(markers.iter().any(|marker| {
        marker.marker_type == HistoryMarkerType::CoverageGap
            && marker.label.contains("3m")
            && marker.details["gapMs"] == serde_json::json!(180_000)
    }));
}

fn snapshot_with_runtime(timestamp: &str, kind: RuntimeKind) -> SystemSnapshot {
    let mut snapshot = snapshot(timestamp, 10.0);
    snapshot.identity.runtime.kind = kind;
    snapshot
}

#[tokio::test]
async fn insert_snapshot_persists_canonical_runtime_kind() {
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");
    store
        .insert_snapshot(
            1_000,
            &snapshot_with_runtime("2026-06-24T12:00:01Z", RuntimeKind::Wsl),
        )
        .await
        .expect("insert wsl");
    store
        .insert_snapshot(
            2_000,
            &snapshot_with_runtime("2026-06-24T12:00:02Z", RuntimeKind::MacOs),
        )
        .await
        .expect("insert macos");

    // The store must persist the serde/JSON contract spelling, not the Rust
    // Debug spelling (M4): "WSL"/"macOS", never "Wsl"/"MacOs".
    let latest = store
        .read_history(HistoryQuery {
            limit: Some(1),
            ..HistoryQuery::default()
        })
        .await
        .expect("latest")
        .pop()
        .expect("row");
    assert_eq!(latest.snapshot.identity.runtime.kind, RuntimeKind::MacOs);
}

#[tokio::test]
async fn reconnect_migrates_legacy_debug_runtime_kind_to_canonical() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time should be after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("tinytop-store-migrate-{stamp}"));
    std::fs::create_dir_all(&dir).expect("temp dir should be created");
    let db_path = dir.join("history.sqlite");
    let database_url = format!("sqlite://{}", db_path.display());

    // 1. Seed rows through the store (writes canonical values today).
    {
        let store = SqliteHistoryStore::connect(&database_url)
            .await
            .expect("store connects");
        store
            .insert_snapshot(
                1_000,
                &snapshot_with_runtime("2026-06-24T12:00:01Z", RuntimeKind::Wsl),
            )
            .await
            .expect("insert wsl");
        store
            .insert_snapshot(
                2_000,
                &snapshot_with_runtime("2026-06-24T12:00:02Z", RuntimeKind::MacOs),
            )
            .await
            .expect("insert macos");
        store
            .insert_snapshot(
                3_000,
                &snapshot_with_runtime("2026-06-24T12:00:03Z", RuntimeKind::Linux),
            )
            .await
            .expect("insert linux");
    }

    // 2. Rewrite the two divergent rows to their pre-M4 Debug spellings.
    {
        let pool = sqlx::SqlitePool::connect(&database_url)
            .await
            .expect("verification pool connects");
        sqlx::query("UPDATE metric_samples SET runtime_kind = 'Wsl' WHERE captured_at_ms = 1000")
            .execute(&pool)
            .await
            .expect("downgrade wsl to legacy spelling");
        sqlx::query("UPDATE metric_samples SET runtime_kind = 'MacOs' WHERE captured_at_ms = 2000")
            .execute(&pool)
            .await
            .expect("downgrade macos to legacy spelling");
        pool.close().await;
    }

    // 3. Reconnecting runs the idempotent canonicalization migration.
    {
        SqliteHistoryStore::connect(&database_url)
            .await
            .expect("reconnect runs migration");
        // Idempotent: a second reconnect must not change anything.
        SqliteHistoryStore::connect(&database_url)
            .await
            .expect("second reconnect is a no-op");
    }

    // 4. Divergent rows are canonical; the already-canonical Linux row is untouched.
    {
        let pool = sqlx::SqlitePool::connect(&database_url)
            .await
            .expect("verification pool reconnects");
        let kinds: Vec<String> =
            sqlx::query_scalar("SELECT runtime_kind FROM metric_samples ORDER BY captured_at_ms")
                .fetch_all(&pool)
                .await
                .expect("select runtime kinds");
        pool.close().await;
        assert_eq!(
            kinds,
            vec!["WSL".to_string(), "macOS".to_string(), "Linux".to_string()]
        );
    }

    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn read_routes_do_not_block_while_writer_connection_is_held() {
    // Break caught: with max_connections(1), any API read queues behind a long
    // write/maintenance transaction until sqlx's acquire timeout expires (T3).
    let dir = std::env::temp_dir().join(format!(
        "tinytop-read-pool-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let db_path = dir.join("history.sqlite");
    let database_url = format!("sqlite://{}", db_path.display());

    let store = SqliteHistoryStore::connect(&database_url)
        .await
        .expect("store should connect");
    let now_ms = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("now_ms fits i64");
    store
        .insert_snapshot(now_ms, &snapshot("2026-12-04T00:00:10Z", 25.0))
        .await
        .expect("seed snapshot");

    // Hold the sole writer connection open with an active write transaction.
    let mut writer_conn = store
        .acquire_writer_for_test()
        .await
        .expect("acquire writer");
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *writer_conn)
        .await
        .expect("begin immediate on writer");

    let read_result = tokio::time::timeout(std::time::Duration::from_millis(500), async {
        let settings = store
            .get_settings()
            .await
            .expect("get_settings via read_pool");
        let stats = store.stats().await.expect("stats via read_pool");
        let coverage = store
            .history_coverage(&settings)
            .await
            .expect("history_coverage via read_pool");
        let samples = store
            .read_history(HistoryQuery {
                since_ms: Some(now_ms - 60_000),
                until_ms: None,
                limit: Some(10),
            })
            .await
            .expect("read_history via read_pool");
        let points = store
            .read_history_points(HistoryPointsQuery {
                since_ms: Some(now_ms - 60_000),
                until_ms: None,
                limit: Some(10),
                source: HistoryPointMode::Auto,
            })
            .await
            .expect("read_history_points via read_pool");
        let markers = store
            .read_history_markers(HistoryQuery::default(), 60_000)
            .await
            .expect("read_history_markers via read_pool");
        (stats, coverage, samples, points, markers)
    })
    .await
    .expect("read queries must complete immediately while the writer connection is held");

    assert_eq!(read_result.0.sample_count, 1);
    assert_eq!(read_result.1.sample_count, 1);
    assert_eq!(read_result.2.len(), 1);
    assert_eq!(read_result.3.len(), 1);
    assert!(read_result.4.is_empty());

    sqlx::query("ROLLBACK")
        .execute(&mut *writer_conn)
        .await
        .expect("rollback writer tx");
    drop(writer_conn);
    store.close().await.expect("close store");
    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn insert_snapshot_and_concurrent_promote_preserve_all_rollup_samples() {
    // B3 & B4: raw sample + 1-min rollup commit atomically and concurrent L2->L3
    // promotion serializes against late writes through writer_gate.
    let store = SqliteHistoryStore::connect("sqlite::memory:")
        .await
        .expect("store");
    let base_ms: i64 = 1_750_000_200_000; // aligned to 5-minute boundary (300_000)
    assert_eq!(base_ms % 300_000, 0);

    // Seed two samples in minute 0 and minute 1 of the 5-minute bucket.
    store
        .insert_snapshot(base_ms + 1_000, &snapshot("2026-06-24T12:00:01Z", 20.0))
        .await
        .expect("insert 1");
    store
        .insert_snapshot(base_ms + 61_000, &snapshot("2026-06-24T12:01:01Z", 40.0))
        .await
        .expect("insert 2");

    // Verify metric_rollups_1m was committed atomically with both raw inserts.
    let l2_before = store
        .read_tier_buckets(tinytop_store::ladder::Tier::L2, base_ms, base_ms + 300_000)
        .await
        .expect("read L2");
    assert_eq!(l2_before.len(), 2);
    assert_eq!(l2_before.iter().map(|b| b.sample_count).sum::<i64>(), 2);

    // Concurrently run maintenance promotion and a late sample write inside the same 5-minute bucket.
    let settings = store.get_settings().await.expect("settings");
    let now_after_bucket = base_ms + 360_000;
    let store_a = store.clone();
    let store_b = store.clone();
    let late_snap = snapshot("2026-06-24T12:02:01Z", 60.0);
    let (promote_res, write_res) = tokio::join!(
        tinytop_store::maintenance::maintain(&store_a, &settings, now_after_bucket),
        store_b.insert_snapshot(base_ms + 121_000, &late_snap)
    );
    promote_res.expect("maintenance promote should succeed");
    write_res.expect("late write should succeed");

    // Regardless of which task acquired writer_gate first, L3 must reflect all 3 samples
    // (either promoted after the write or refolded by the late write).
    let l3 = store
        .read_tier_buckets(tinytop_store::ladder::Tier::L3, base_ms, base_ms + 300_000)
        .await
        .expect("read L3");
    assert_eq!(l3.len(), 1);
    assert_eq!(l3[0].sample_count, 3);
    assert!((l3[0].cpu.avg - 40.0).abs() < 0.01);
}
