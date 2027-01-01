use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use sqlx::SqlitePool;
use tinytop_store::{
    DashboardSettings, SqliteHistoryStore,
    ladder::{Stat, Tier, TierBucket},
    maintenance::{LadderConfig, maintain_with_config},
};
use tinytop_types::{
    CpuSnapshot, CpuTimes, FilesystemSnapshot, IdentitySnapshot, LoadSnapshot, MemorySnapshot,
    PressureGroup, PressureSnapshot, ProcessSnapshot, RuntimeConfidence, RuntimeDetection,
    RuntimeKind, SwapSnapshot, SystemSnapshot,
};

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 24 * 60 * MINUTE_MS;

struct TempDatabase {
    dir: PathBuf,
    url: String,
}

impl TempDatabase {
    fn new(prefix: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time should be after epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "tinytop-ladder-{prefix}-{}-{stamp}",
            std::process::id()
        ));
        assert!(dir.starts_with(std::env::temp_dir()));
        std::fs::create_dir_all(&dir).expect("temp dir should be created");
        let path = dir.join("history.sqlite");
        let url = format!("sqlite://{}", path.display());
        Self { dir, url }
    }

    async fn store(&self) -> SqliteHistoryStore {
        SqliteHistoryStore::connect(&self.url)
            .await
            .expect("fixture store should connect")
    }

    async fn pool(&self) -> SqlitePool {
        SqlitePool::connect(&self.url)
            .await
            .expect("fixture verification pool should connect")
    }
}

impl Drop for TempDatabase {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn config() -> LadderConfig {
    LadderConfig {
        l1_keep_ms: 365 * DAY_MS,
        l2_keep_ms: 365 * DAY_MS,
        l3: Some(365 * DAY_MS),
        l4: Some(730 * DAY_MS),
        detail_interval_ms: MINUTE_MS,
        process_fast_keep_ms: DAY_MS,
        poll_interval_ms: 1_500,
    }
}

fn bucket(start: i64, resolution_ms: i64, count: i64, value: f64) -> TierBucket {
    let stat = Stat {
        avg: value,
        min: value,
        max: value,
    };
    TierBucket {
        bucket_start_ms: start,
        first_captured_at_ms: start,
        newest_captured_at_ms: start + resolution_ms - 1,
        sample_count: count,
        cpu: stat,
        memory: stat,
        swap: stat,
        load: stat,
        root_used: Some(stat),
    }
}

async fn fill_remaining_hour(store: &SqliteHistoryStore) {
    for minute in 1..60_i64 {
        let captured_at_ms = minute * MINUTE_MS;
        store
            .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 10.0))
            .await
            .expect("ancestor coverage sample should insert");
    }
}

#[tokio::test]
async fn decimation_regression_completed_minute_keeps_its_sample_count() {
    // Break caught: pruning L1 rebuilds the cutoff minute from its surviving
    // tail, corrupting a completed L2 aggregate that previously represented 40 rows.
    let fixture = TempDatabase::new("decimation");
    let store = fixture.store().await;
    for minute in 0..3_i64 {
        for sample_index in 0..40_i64 {
            let captured_at_ms = minute * MINUTE_MS + sample_index * 1_500;
            store
                .insert_snapshot(
                    captured_at_ms,
                    &snapshot(captured_at_ms, 10.0 + minute as f64),
                )
                .await
                .expect("fixture sample should insert");
        }
    }
    let before = store
        .read_tier_buckets(Tier::L2, 0, 2 * MINUTE_MS)
        .await
        .expect("completed minute buckets before maintenance");
    assert_eq!(before.len(), 2);
    assert_eq!(before[0].sample_count, 40);
    assert_eq!(before[1].sample_count, 40);

    let mut settings = config();
    settings.l1_keep_ms = 90_000;
    maintain_with_config(&store, &settings, 3 * MINUTE_MS + 5_000)
        .await
        .expect("maintenance should run");

    let after = store
        .read_tier_buckets(Tier::L2, 0, 2 * MINUTE_MS)
        .await
        .expect("completed minute buckets after maintenance");
    assert_eq!(after.len(), 2);
    assert_eq!(after[0].sample_count, 40);
    assert_eq!(
        after[1].sample_count, 40,
        "bucket 1 sample_count collapsed from 40 to {}",
        after[1].sample_count
    );
    assert_eq!(after[0].cpu.avg, before[0].cpu.avg);
    assert_eq!(after[1].cpu.avg, before[1].cpu.avg);
}

#[tokio::test]
async fn insert_rebuilds_its_minute_with_min_and_max() {
    // Break caught: the insert path updates averages and maxima but leaves the
    // v1 minimum columns NULL or computes the wrong extrema.
    let fixture = TempDatabase::new("minute-extrema");
    let store = fixture.store().await;
    for (captured_at_ms, cpu) in [(1_000, 10.0), (2_000, 50.0), (3_000, 30.0)] {
        store
            .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, cpu))
            .await
            .expect("fixture sample should insert");
    }

    let rows = store
        .read_tier_buckets(Tier::L2, 0, MINUTE_MS)
        .await
        .expect("minute bucket should read");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].sample_count, 3);
    assert_eq!(rows[0].cpu.min, 10.0);
    assert_eq!(rows[0].cpu.max, 50.0);
    assert_eq!(rows[0].cpu.avg, 30.0);
}

#[tokio::test]
async fn l2_rows_survive_their_horizon_until_l3_has_folded_them() {
    // Break caught: expired L2 rows are deleted before the first L3 promotion
    // establishes a watermark proving the same data was saved coarsely.
    let fixture = TempDatabase::new("promote-before-prune");
    let store = fixture.store().await;
    for minute in 0..20_i64 {
        store
            .upsert_tier_bucket(
                Tier::L2,
                &bucket(minute * MINUTE_MS, MINUTE_MS, 40, minute as f64),
            )
            .await
            .expect("L2 fixture bucket should upsert");
    }
    let mut settings = config();
    settings.l2_keep_ms = 5 * MINUTE_MS;
    settings.l4 = None;
    let now_ms = 20 * MINUTE_MS;

    let first = maintain_with_config(&store, &settings, now_ms)
        .await
        .expect("first maintenance pass should run");
    assert_eq!(first.pruned[1], 0);
    assert_eq!(first.promoted_l3, 3);
    assert_eq!(
        store
            .read_tier_buckets(Tier::L2, 0, 20 * MINUTE_MS)
            .await
            .expect("L2 rows after first pass")
            .len(),
        20
    );
    assert_eq!(
        store
            .read_tier_buckets(Tier::L3, 0, 20 * MINUTE_MS)
            .await
            .expect("L3 rows after first pass")
            .len(),
        3
    );
    assert_eq!(
        store
            .history_state_get::<i64>("l3FoldedUntilMs")
            .await
            .expect("L3 watermark should read"),
        Some(15 * MINUTE_MS)
    );

    let second = maintain_with_config(&store, &settings, now_ms)
        .await
        .expect("second maintenance pass should run");
    assert_eq!(second.pruned[1], 15);
    assert_eq!(
        store
            .read_tier_buckets(Tier::L2, 0, 20 * MINUTE_MS)
            .await
            .expect("L2 rows after second pass")
            .len(),
        5
    );
}

#[tokio::test]
async fn promotion_is_bounded_per_call() {
    // Break caught: a long outage makes one maintenance tick fold an unbounded
    // backlog, or the 50-bucket cap prevents later ticks from converging.
    let fixture = TempDatabase::new("bounded-promotion");
    let store = fixture.store().await;
    for minute in 0..2_880_i64 {
        store
            .upsert_tier_bucket(
                Tier::L2,
                &bucket(minute * MINUTE_MS, MINUTE_MS, 1, minute as f64),
            )
            .await
            .expect("L2 fixture bucket should upsert");
    }
    let mut settings = config();
    settings.l4 = None;
    let now_ms = 2 * DAY_MS + 3_000;
    let mut promoted = 0;
    let mut calls = 0;
    loop {
        let report = maintain_with_config(&store, &settings, now_ms)
            .await
            .expect("maintenance pass should run");
        assert!(report.promoted_l3 <= 50);
        promoted += report.promoted_l3;
        calls += 1;
        if report.promoted_l3 == 0 {
            break;
        }
        assert!(calls < 20, "bounded promotion should converge");
    }

    assert_eq!(promoted, 576);
    assert_eq!(
        store
            .read_tier_buckets(Tier::L3, 0, 2 * DAY_MS)
            .await
            .expect("all L3 buckets should read")
            .len(),
        576
    );
}

#[tokio::test]
async fn maintenance_error_carries_promotions_completed_before_prune_failure() {
    let fixture = TempDatabase::new("partial-report-after-prune-failure");
    let store = fixture.store().await;
    store
        .insert_snapshot(1_000, &snapshot(1_000, 10.0))
        .await
        .expect("raw row for forced prune failure should insert");
    for minute in 0..5_i64 {
        store
            .upsert_tier_bucket(Tier::L2, &bucket(minute * MINUTE_MS, MINUTE_MS, 40, 10.0))
            .await
            .expect("L2 promotion fixture should upsert");
    }
    let pool = fixture.pool().await;
    sqlx::query(
        r#"
        CREATE TRIGGER force_raw_prune_failure
        BEFORE DELETE ON metric_samples
        BEGIN
          SELECT RAISE(FAIL, 'forced prune failure');
        END
        "#,
    )
    .execute(&pool)
    .await
    .expect("fixture trigger should be created");
    pool.close().await;

    let mut settings = config();
    settings.l1_keep_ms = 1;
    settings.l4 = None;
    let error = maintain_with_config(&store, &settings, 5 * MINUTE_MS + 3_000)
        .await
        .expect_err("forced raw prune failure should be reported");

    assert!(error.report.promoted_l3 > 0);
    assert!(error.to_string().contains("forced prune failure"));
}

#[tokio::test]
async fn late_write_refolds_ancestors() {
    // Break caught: a late raw write repairs its L2 minute but leaves already
    // promoted L3 and L4 ancestors frozen with stale counts and averages.
    let fixture = TempDatabase::new("late-write");
    let store = fixture.store().await;
    let wall_clock_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("test time should follow the epoch")
        .as_millis() as i64;
    let hour_start_ms = wall_clock_ms
        .saturating_sub(2 * 60 * MINUTE_MS)
        .div_euclid(60 * MINUTE_MS)
        * 60
        * MINUTE_MS;
    for minute in 0..60_i64 {
        let captured_at_ms = hour_start_ms + minute * MINUTE_MS;
        store
            .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 10.0))
            .await
            .expect("fixture sample should insert");
    }
    let settings = config();
    let now_ms = hour_start_ms + 60 * MINUTE_MS + 3_000;
    maintain_with_config(&store, &settings, now_ms)
        .await
        .expect("first promotion pass should run");
    let before_l3 = store
        .read_tier_buckets(Tier::L3, hour_start_ms, hour_start_ms + 5 * MINUTE_MS)
        .await
        .expect("L3 ancestor before late write")
        .remove(0);
    let before_l4 = store
        .read_tier_buckets(Tier::L4, hour_start_ms, hour_start_ms + 60 * MINUTE_MS)
        .await
        .expect("L4 ancestor before late write")
        .remove(0);

    store
        .insert_snapshot(
            hour_start_ms + 30_000,
            &snapshot(hour_start_ms + 30_000, 90.0),
        )
        .await
        .expect("late sample should insert and refold ancestors");

    let after_l3 = store
        .read_tier_buckets(Tier::L3, hour_start_ms, hour_start_ms + 5 * MINUTE_MS)
        .await
        .expect("L3 ancestor after late write")
        .remove(0);
    let after_l4 = store
        .read_tier_buckets(Tier::L4, hour_start_ms, hour_start_ms + 60 * MINUTE_MS)
        .await
        .expect("L4 ancestor after late write")
        .remove(0);
    assert_eq!(after_l3.sample_count, before_l3.sample_count + 1);
    assert_eq!(after_l4.sample_count, before_l4.sample_count + 1);
    assert!(after_l3.cpu.avg > before_l3.cpu.avg);
    assert!(after_l4.cpu.avg > before_l4.cpu.avg);
}

#[tokio::test]
async fn late_write_merges_retained_l4_when_l2_and_l3_sources_are_pruned() {
    let fixture = TempDatabase::new("late-write-pruned-l4-sources");
    let store = fixture.store().await;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("test time should follow the epoch")
        .as_millis() as i64;
    let captured_at_ms = now_ms.saturating_sub(100 * DAY_MS);
    let hour_start_ms = captured_at_ms.div_euclid(60 * MINUTE_MS) * 60 * MINUTE_MS;
    store
        .upsert_tier_bucket(Tier::L4, &bucket(hour_start_ms, 60 * MINUTE_MS, 200, 10.0))
        .await
        .expect("retained L4 bucket should upsert");
    store
        .upsert_tier_bucket(Tier::L2, &bucket(hour_start_ms, MINUTE_MS, 200, 10.0))
        .await
        .expect("L2 source fixture should upsert before pruning");
    store
        .upsert_tier_bucket(Tier::L3, &bucket(hour_start_ms, 5 * MINUTE_MS, 200, 10.0))
        .await
        .expect("L3 source fixture should upsert before pruning");
    assert_eq!(
        store
            .prune_rollups(Tier::L2, hour_start_ms + 60 * MINUTE_MS)
            .await
            .expect("L2 source should prune"),
        1
    );
    assert_eq!(
        store
            .prune_rollups(Tier::L3, hour_start_ms + 60 * MINUTE_MS)
            .await
            .expect("L3 source should prune"),
        1
    );
    store
        .history_state_set("l3FoldedUntilMs", &(hour_start_ms + 60 * MINUTE_MS), now_ms)
        .await
        .expect("L3 watermark should be set");
    store
        .history_state_set("l4FoldedUntilMs", &(hour_start_ms + 60 * MINUTE_MS), now_ms)
        .await
        .expect("L4 watermark should be set");

    store
        .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 90.0))
        .await
        .expect("late sample should merge into retained L4");

    let retained = store
        .read_tier_buckets(Tier::L4, hour_start_ms, hour_start_ms + 60 * MINUTE_MS)
        .await
        .expect("retained L4 bucket should read")
        .remove(0);
    assert_eq!(retained.sample_count, 201);
}

#[tokio::test]
async fn second_replay_past_l3_horizon_does_not_double_count_retained_l4() {
    // Break caught: replaying an existing raw row merges it into a retained L4 bucket again
    // when both finer source tiers are beyond their retention horizons.
    let fixture = TempDatabase::new("replay-past-l3-horizon-l4");
    let store = fixture.store().await;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("test time should follow the epoch")
        .as_millis() as i64;
    let captured_at_ms = now_ms.saturating_sub(100 * DAY_MS);
    let hour_start_ms = captured_at_ms.div_euclid(60 * MINUTE_MS) * 60 * MINUTE_MS;
    store
        .upsert_tier_bucket(Tier::L4, &bucket(hour_start_ms, 60 * MINUTE_MS, 200, 10.0))
        .await
        .expect("retained L4 bucket should upsert");
    store
        .upsert_tier_bucket(Tier::L2, &bucket(hour_start_ms, MINUTE_MS, 200, 10.0))
        .await
        .expect("L2 source fixture should upsert before pruning");
    store
        .upsert_tier_bucket(Tier::L3, &bucket(hour_start_ms, 5 * MINUTE_MS, 200, 10.0))
        .await
        .expect("L3 source fixture should upsert before pruning");
    assert_eq!(
        store
            .prune_rollups(Tier::L2, hour_start_ms + 60 * MINUTE_MS)
            .await
            .expect("L2 source should prune"),
        1
    );
    assert_eq!(
        store
            .prune_rollups(Tier::L3, hour_start_ms + 60 * MINUTE_MS)
            .await
            .expect("L3 source should prune"),
        1
    );
    store
        .history_state_set("l3FoldedUntilMs", &(hour_start_ms + 60 * MINUTE_MS), now_ms)
        .await
        .expect("L3 watermark should be set");
    store
        .history_state_set("l4FoldedUntilMs", &(hour_start_ms + 60 * MINUTE_MS), now_ms)
        .await
        .expect("L4 watermark should be set");

    store
        .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 90.0))
        .await
        .expect("late sample should merge into retained L4");
    let after_first = store
        .read_tier_buckets(Tier::L4, hour_start_ms, hour_start_ms + 60 * MINUTE_MS)
        .await
        .expect("retained L4 bucket should read after first insert")
        .remove(0);
    assert_eq!(after_first.sample_count, 201);

    store
        .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 90.0))
        .await
        .expect("second replay should update the existing raw row");
    let after_second = store
        .read_tier_buckets(Tier::L4, hour_start_ms, hour_start_ms + 60 * MINUTE_MS)
        .await
        .expect("retained L4 bucket should read after second replay")
        .remove(0);
    assert_eq!(after_second.sample_count, 201);

    store
        .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 90.0))
        .await
        .expect("third replay should update the existing raw row");
    let after_third = store
        .read_tier_buckets(Tier::L4, hour_start_ms, hour_start_ms + 60 * MINUTE_MS)
        .await
        .expect("retained L4 bucket should read after third replay")
        .remove(0);
    assert_eq!(after_third.sample_count, 201);
}

#[tokio::test]
async fn late_write_merges_retained_l3_when_l2_source_is_pruned() {
    let fixture = TempDatabase::new("late-write-pruned-l3-source");
    let store = fixture.store().await;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("test time should follow the epoch")
        .as_millis() as i64;
    let captured_at_ms = now_ms.saturating_sub(40 * DAY_MS);
    let l3_start_ms = captured_at_ms.div_euclid(5 * MINUTE_MS) * 5 * MINUTE_MS;
    store
        .upsert_tier_bucket(Tier::L3, &bucket(l3_start_ms, 5 * MINUTE_MS, 120, 10.0))
        .await
        .expect("retained L3 bucket should upsert");
    store
        .upsert_tier_bucket(Tier::L2, &bucket(l3_start_ms, MINUTE_MS, 120, 10.0))
        .await
        .expect("L2 source fixture should upsert before pruning");
    assert_eq!(
        store
            .prune_rollups(Tier::L2, l3_start_ms + 5 * MINUTE_MS)
            .await
            .expect("L2 source should prune"),
        1
    );
    store
        .history_state_set("l3FoldedUntilMs", &(l3_start_ms + 5 * MINUTE_MS), now_ms)
        .await
        .expect("L3 watermark should be set");
    store
        .history_state_set("l4Enabled", &false, now_ms)
        .await
        .expect("L4 should be disabled for the one-rung fixture");

    store
        .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 90.0))
        .await
        .expect("late sample should merge into retained L3");

    let retained = store
        .read_tier_buckets(Tier::L3, l3_start_ms, l3_start_ms + 5 * MINUTE_MS)
        .await
        .expect("retained L3 bucket should read")
        .remove(0);
    assert_eq!(retained.sample_count, 121);
}

#[tokio::test]
async fn second_replay_past_l2_horizon_does_not_double_count_retained_l3() {
    // Break caught: replaying an existing raw row merges it into a retained L3 bucket again
    // when the L2 source is beyond its retention horizon.
    let fixture = TempDatabase::new("replay-past-l2-horizon-l3");
    let store = fixture.store().await;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("test time should follow the epoch")
        .as_millis() as i64;
    let captured_at_ms = now_ms.saturating_sub(40 * DAY_MS);
    let l3_start_ms = captured_at_ms.div_euclid(5 * MINUTE_MS) * 5 * MINUTE_MS;
    store
        .upsert_tier_bucket(Tier::L3, &bucket(l3_start_ms, 5 * MINUTE_MS, 120, 10.0))
        .await
        .expect("retained L3 bucket should upsert");
    store
        .upsert_tier_bucket(Tier::L2, &bucket(l3_start_ms, MINUTE_MS, 120, 10.0))
        .await
        .expect("L2 source fixture should upsert before pruning");
    assert_eq!(
        store
            .prune_rollups(Tier::L2, l3_start_ms + 5 * MINUTE_MS)
            .await
            .expect("L2 source should prune"),
        1
    );
    store
        .history_state_set("l3FoldedUntilMs", &(l3_start_ms + 5 * MINUTE_MS), now_ms)
        .await
        .expect("L3 watermark should be set");
    store
        .history_state_set("l4Enabled", &false, now_ms)
        .await
        .expect("L4 should be disabled for the one-rung fixture");

    store
        .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 90.0))
        .await
        .expect("late sample should merge into retained L3");
    let after_first = store
        .read_tier_buckets(Tier::L3, l3_start_ms, l3_start_ms + 5 * MINUTE_MS)
        .await
        .expect("retained L3 bucket should read after first insert")
        .remove(0);
    assert_eq!(after_first.sample_count, 121);

    store
        .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 90.0))
        .await
        .expect("second replay should update the existing raw row");
    let after_second = store
        .read_tier_buckets(Tier::L3, l3_start_ms, l3_start_ms + 5 * MINUTE_MS)
        .await
        .expect("retained L3 bucket should read after second replay")
        .remove(0);
    assert_eq!(after_second.sample_count, 121);
    assert_eq!(after_second.cpu.avg, after_first.cpu.avg);

    store
        .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 90.0))
        .await
        .expect("third replay should update the existing raw row");
    let after_third = store
        .read_tier_buckets(Tier::L3, l3_start_ms, l3_start_ms + 5 * MINUTE_MS)
        .await
        .expect("retained L3 bucket should read after third replay")
        .remove(0);
    assert_eq!(after_third.sample_count, 121);
    assert_eq!(after_third.cpu.avg, after_first.cpu.avg);
}

#[tokio::test]
async fn late_write_into_a_pruned_minute_merges_instead_of_rebuilding() {
    let fixture = TempDatabase::new("late-write-pruned-minute");
    let store = fixture.store().await;
    for sample_index in 0..40_i64 {
        let captured_at_ms = sample_index * 1_500;
        store
            .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 10.0))
            .await
            .expect("fixture sample should insert");
    }
    fill_remaining_hour(&store).await;

    let now_ms = 60 * MINUTE_MS + 5_000;
    let mut settings = config();
    settings.l1_keep_ms = now_ms - MINUTE_MS;
    maintain_with_config(&store, &settings, now_ms)
        .await
        .expect("maintenance should promote and prune the completed minute");

    let pool = fixture.pool().await;
    let raw_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM metric_samples WHERE captured_at_ms >= 0 AND captured_at_ms < 60000",
    )
    .fetch_one(&pool)
    .await
    .expect("raw minute count after pruning");
    pool.close().await;
    assert_eq!(raw_count, 0);

    let before_l2 = store
        .read_tier_buckets(Tier::L2, 0, MINUTE_MS)
        .await
        .expect("L2 bucket before late write")
        .remove(0);
    let before_l3 = store
        .read_tier_buckets(Tier::L3, 0, 5 * MINUTE_MS)
        .await
        .expect("L3 bucket before late write")
        .remove(0);
    let before_l4 = store
        .read_tier_buckets(Tier::L4, 0, 60 * MINUTE_MS)
        .await
        .expect("L4 bucket before late write")
        .remove(0);
    assert_eq!(before_l2.sample_count, 40);
    assert_eq!(before_l3.sample_count, 44);
    assert_eq!(before_l4.sample_count, 99);

    store
        .insert_snapshot(10_000, &snapshot(10_000, 90.0))
        .await
        .expect("late sample should merge into the frozen minute");

    let after_l2 = store
        .read_tier_buckets(Tier::L2, 0, MINUTE_MS)
        .await
        .expect("L2 bucket after late write")
        .remove(0);
    let after_l3 = store
        .read_tier_buckets(Tier::L3, 0, 5 * MINUTE_MS)
        .await
        .expect("L3 bucket after late write")
        .remove(0);
    let after_l4 = store
        .read_tier_buckets(Tier::L4, 0, 60 * MINUTE_MS)
        .await
        .expect("L4 bucket after late write")
        .remove(0);
    assert_eq!(after_l2.sample_count, 41);
    assert!((after_l2.cpu.avg - (10.0 * 40.0 + 90.0) / 41.0).abs() < 1e-9);
    assert_eq!(after_l2.cpu.min, 10.0);
    assert_eq!(after_l2.cpu.max, 90.0);
    assert_eq!(after_l3.sample_count, before_l3.sample_count + 1);
    assert_eq!(after_l4.sample_count, before_l4.sample_count + 1);
}

#[tokio::test]
async fn replay_of_a_represented_pruned_timestamp_is_counted_only_once() {
    let fixture = TempDatabase::new("replay-pruned-timestamp");
    let store = fixture.store().await;
    for sample_index in 0..40_i64 {
        let captured_at_ms = sample_index * 1_500;
        store
            .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 10.0))
            .await
            .expect("original minute sample should insert");
    }
    store
        .prune_raw_history(MINUTE_MS)
        .await
        .expect("original raw minute should be pruned");

    let replayed_at_ms = 15_000;
    store
        .insert_snapshot(replayed_at_ms, &snapshot(replayed_at_ms, 90.0))
        .await
        .expect("first replay is indistinguishable from a late write");
    let after_first = store
        .read_tier_buckets(Tier::L2, 0, MINUTE_MS)
        .await
        .expect("minute bucket after first replay")
        .remove(0);
    assert_eq!(after_first.sample_count, 41);

    store
        .insert_snapshot(replayed_at_ms, &snapshot(replayed_at_ms, 90.0))
        .await
        .expect("second replay should upsert the existing raw row");
    let after_second = store
        .read_tier_buckets(Tier::L2, 0, MINUTE_MS)
        .await
        .expect("minute bucket after second replay")
        .remove(0);
    assert_eq!(after_second.sample_count, 41);
}

#[tokio::test]
async fn late_write_into_the_boundary_minute_merges_instead_of_rebuilding() {
    let fixture = TempDatabase::new("late-write-boundary-minute");
    let store = fixture.store().await;
    for sample_index in 0..40_i64 {
        let captured_at_ms = sample_index * 1_500;
        store
            .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 10.0))
            .await
            .expect("fixture sample should insert");
    }
    fill_remaining_hour(&store).await;

    let now_ms = 60 * MINUTE_MS + 5_000;
    let mut settings = config();
    settings.l1_keep_ms = now_ms - 36_000;
    maintain_with_config(&store, &settings, now_ms)
        .await
        .expect("maintenance should promote and partially prune the boundary minute");

    let pool = fixture.pool().await;
    let raw_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM metric_samples WHERE captured_at_ms >= 0 AND captured_at_ms < 60000",
    )
    .fetch_one(&pool)
    .await
    .expect("raw boundary-minute count after pruning");
    pool.close().await;
    assert_eq!(raw_count, 16);

    let before_l2 = store
        .read_tier_buckets(Tier::L2, 0, MINUTE_MS)
        .await
        .expect("L2 boundary bucket before late write")
        .remove(0);
    let before_l3 = store
        .read_tier_buckets(Tier::L3, 0, 5 * MINUTE_MS)
        .await
        .expect("L3 boundary bucket before late write")
        .remove(0);
    let before_l4 = store
        .read_tier_buckets(Tier::L4, 0, 60 * MINUTE_MS)
        .await
        .expect("L4 boundary bucket before late write")
        .remove(0);
    assert_eq!(before_l2.sample_count, 40);
    assert_eq!(before_l3.sample_count, 44);
    assert_eq!(before_l4.sample_count, 99);

    store
        .insert_snapshot(10_000, &snapshot(10_000, 90.0))
        .await
        .expect("late sample should merge into the frozen boundary minute");

    let after_l2 = store
        .read_tier_buckets(Tier::L2, 0, MINUTE_MS)
        .await
        .expect("L2 boundary bucket after late write")
        .remove(0);
    let after_l3 = store
        .read_tier_buckets(Tier::L3, 0, 5 * MINUTE_MS)
        .await
        .expect("L3 boundary bucket after late write")
        .remove(0);
    let after_l4 = store
        .read_tier_buckets(Tier::L4, 0, 60 * MINUTE_MS)
        .await
        .expect("L4 boundary bucket after late write")
        .remove(0);
    assert_eq!(after_l2.sample_count, 41);
    assert!((after_l2.cpu.avg - (10.0 * 40.0 + 90.0) / 41.0).abs() < 1e-9);
    assert_eq!(after_l2.cpu.min, 10.0);
    assert_eq!(after_l2.cpu.max, 90.0);
    assert_eq!(after_l3.sample_count, before_l3.sample_count + 1);
    assert_eq!(after_l4.sample_count, before_l4.sample_count + 1);
}

#[tokio::test]
async fn l4_forever_never_prunes_l4() {
    // Break caught: keepDays=0 is interpreted as an immediate cutoff instead
    // of the explicit forever sentinel.
    let fixture = TempDatabase::new("l4-forever");
    let store = fixture.store().await;
    store
        .upsert_tier_bucket(Tier::L4, &bucket(0, 60 * MINUTE_MS, 2_400, 10.0))
        .await
        .expect("ancient L4 fixture bucket should upsert");
    let mut settings = config();
    settings.l3 = None;
    settings.l4 = Some(0);

    let report = maintain_with_config(&store, &settings, 10 * 365 * DAY_MS)
        .await
        .expect("maintenance should preserve forever L4");
    assert_eq!(report.expired_l4, 0);
    assert_eq!(
        store
            .read_tier_buckets(Tier::L4, 0, 60 * MINUTE_MS)
            .await
            .expect("forever L4 rows should read")
            .len(),
        1
    );
}

#[tokio::test]
async fn disabled_tier_is_neither_written_nor_pruned() {
    // Break caught: disabling L3 mutates its dormant table, or prevents L4 from
    // folding directly from the nearest enabled finer tier (L2).
    let fixture = TempDatabase::new("disabled-tier");
    let store = fixture.store().await;
    store
        .upsert_tier_bucket(Tier::L3, &bucket(0, 5 * MINUTE_MS, 999, 99.0))
        .await
        .expect("dormant L3 fixture bucket should upsert");
    store
        .history_state_set("l3FoldedUntilMs", &(60 * MINUTE_MS), 0)
        .await
        .expect("fixture should represent a formerly enabled L3 watermark");
    for minute in 0..60_i64 {
        store
            .upsert_tier_bucket(Tier::L2, &bucket(minute * MINUTE_MS, MINUTE_MS, 40, 10.0))
            .await
            .expect("L2 fixture bucket should upsert");
    }
    let mut settings = config();
    settings.l3 = None;

    maintain_with_config(&store, &settings, 60 * MINUTE_MS + 3_000)
        .await
        .expect("maintenance should fold L4 directly from L2");

    let l3 = store
        .read_tier_buckets(Tier::L3, 0, 5 * MINUTE_MS)
        .await
        .expect("dormant L3 row should read");
    assert_eq!(l3.len(), 1);
    assert_eq!(l3[0].sample_count, 999);
    let l4 = store
        .read_tier_buckets(Tier::L4, 0, 60 * MINUTE_MS)
        .await
        .expect("direct L2 to L4 row should read");
    assert_eq!(l4.len(), 1);
    assert_eq!(l4[0].sample_count, 2_400);
    let coverage = store
        .history_coverage(&DashboardSettings::default())
        .await
        .expect("coverage should reflect disabled tier state");
    assert!(!coverage.tiers[2].enabled);
    assert!(coverage.tiers[3].enabled);

    store
        .insert_snapshot(30_000, &snapshot(30_000, 90.0))
        .await
        .expect("late sample should respect the disabled tier state");
    let l3_after_late_write = store
        .read_tier_buckets(Tier::L3, 0, 5 * MINUTE_MS)
        .await
        .expect("dormant L3 row after late write should read");
    assert_eq!(l3_after_late_write.len(), 1);
    assert_eq!(l3_after_late_write[0].sample_count, 999);
}

#[tokio::test]
async fn detail_rows_written_at_detail_interval() {
    // Break caught: process detail ignores its cadence, or filesystem rows are
    // recounted despite a same-stamp cache replacement writing no filesystem row.
    let fixture = TempDatabase::new("detail-cadence");
    let store = fixture.store().await;
    for captured_at_ms in [0, 1_500, 61_000] {
        store
            .insert_snapshot(captured_at_ms, &snapshot(captured_at_ms, 10.0))
            .await
            .expect("fixture sample should insert");
    }
    let mut replacement = snapshot(61_000, 20.0);
    replacement.filesystems[0].used_percent = 77.0;
    replacement.processes[0].cpu_percent = 88.0;
    store
        .insert_snapshot(61_000, &replacement)
        .await
        .expect("same-timestamp detail should upsert with its raw sample");
    let report = maintain_with_config(&store, &config(), 62_000)
        .await
        .expect("maintenance should report the latest detail write");
    assert_eq!(report.detail_rows, 4);

    let pool = fixture.pool().await;
    let fs_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples")
        .fetch_one(&pool)
        .await
        .expect("filesystem detail count");
    let process_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM process_samples")
        .fetch_one(&pool)
        .await
        .expect("process detail count");
    assert_eq!(
        fs_rows, 1,
        "unchanged enumerations and same-stamp replacements write no filesystem row"
    );
    assert_eq!(process_rows, 2);
    let cached_fs_percent: f64 = sqlx::query_scalar("SELECT used_percent FROM fs_volume_samples")
        .fetch_one(&pool)
        .await
        .expect("cached filesystem detail value");
    let newest_process_cpu: f64 =
        sqlx::query_scalar("SELECT cpu_percent FROM process_samples WHERE captured_at_ms = 61000")
            .fetch_one(&pool)
            .await
            .expect("replacement process detail value");
    assert_eq!(cached_fs_percent, 50.0);
    assert_eq!(newest_process_cpu, 88.0);
    pool.close().await;
}

#[tokio::test]
async fn maintenance_reports_fast_and_detail_prunes() {
    // Break caught: maintenance logs process-detail deletion counts without
    // reporting them, conflates deleted detail rows with rows written, or
    // leaves the command dictionary orphaned after both process tiers prune.
    let fixture = TempDatabase::new("reported-process-prunes");
    let store = fixture.store().await;
    store
        .insert_snapshot(0, &snapshot(0, 10.0))
        .await
        .expect("aged snapshot should insert");
    let pool = fixture.pool().await;
    let mut transaction = pool.begin().await.expect("orphan fixture should begin");
    for index in 0..1_004_i64 {
        sqlx::query("INSERT INTO process_commands (command) VALUES (?)")
            .bind(format!("orphan-command-{index}"))
            .execute(&mut *transaction)
            .await
            .expect("orphan command should insert");
    }
    transaction
        .commit()
        .await
        .expect("orphan fixture should commit");
    pool.close().await;
    let mut settings = config();
    settings.l2_keep_ms = 10;
    settings.process_fast_keep_ms = 10;

    let report = maintain_with_config(&store, &settings, 1_000)
        .await
        .expect("maintenance should report process prunes");

    assert_eq!(report.detail_rows, 2);
    assert_eq!(
        report.detail_rows_pruned, 1,
        "the newest filesystem row is the carry-forward floor"
    );
    assert_eq!(report.process_fast_rows, 1);
    assert_eq!(report.orphan_commands, 1_005);
    let pool = fixture.pool().await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM process_commands")
            .fetch_one(&pool)
            .await
            .expect("command count should read"),
        0
    );
    pool.close().await;
}

#[tokio::test]
async fn same_timestamp_process_replacement_keeps_same_stamp_filesystems() {
    let fixture = TempDatabase::new("detail-replacement-members");
    let store = fixture.store().await;
    let captured_at_ms = 61_000;
    let mut original = snapshot(captured_at_ms, 10.0);
    let mut second_filesystem = original.filesystems[0].clone();
    second_filesystem.mount = "/data".to_string();
    second_filesystem.filesystem = "/dev/data".to_string();
    original.filesystems.push(second_filesystem);
    let mut second_process = original.processes[0].clone();
    second_process.pid = 43;
    second_process.command = "worker".to_string();
    original.processes.push(second_process);

    store
        .insert_snapshot(captured_at_ms, &original)
        .await
        .expect("original detail members should insert");

    let mut replacement = original;
    replacement.filesystems.truncate(1);
    replacement.processes.truncate(1);
    store
        .insert_snapshot(captured_at_ms, &replacement)
        .await
        .expect("same-timestamp detail members should replace the original set");

    let filesystems = store
        .read_history_filesystems(
            tinytop_store::HistoryQuery {
                since_ms: Some(captured_at_ms),
                until_ms: Some(captured_at_ms),
                limit: Some(10),
            },
            None,
        )
        .await
        .expect("replacement filesystem detail should read");
    let processes = store
        .read_history_processes(tinytop_store::HistoryQuery {
            since_ms: Some(captured_at_ms),
            until_ms: Some(captured_at_ms),
            limit: Some(10),
        })
        .await
        .expect("replacement process detail should read");

    assert_eq!(
        filesystems.len(),
        2,
        "the same enumeration stamp must not rewrite filesystem membership"
    );
    assert_eq!(filesystems[0].mount, "/");
    assert_eq!(processes.captures.len(), 1);
    assert_eq!(processes.captures[0].processes.len(), 1);
    assert_eq!(processes.captures[0].processes[0].pid, 42);
}

#[tokio::test]
async fn legacy_l2_null_minima_fall_back_to_averages() {
    // Break caught: a pre-v1 rollup whose additive minimum columns are NULL
    // cannot be promoted because the tier reader rejects NULL as f64.
    let fixture = TempDatabase::new("legacy-minima");
    let store = fixture.store().await;
    let pool = fixture.pool().await;
    sqlx::query(
        r#"
        INSERT INTO metric_rollups_1m (
          bucket_start_ms, first_captured_at_ms, newest_captured_at_ms, sample_count,
          avg_cpu_usage_percent, max_cpu_usage_percent,
          avg_memory_used_percent, max_memory_used_percent,
          avg_swap_used_percent, max_swap_used_percent,
          avg_load_percent, max_load_percent, avg_root_used_percent
        ) VALUES (0, 1, 59_999, 40, 10, 20, 30, 40, 50, 60, 70, 80, 90)
        "#,
    )
    .execute(&pool)
    .await
    .expect("legacy L2 fixture row should insert");
    pool.close().await;

    let rows = store
        .read_tier_buckets(Tier::L2, 0, MINUTE_MS)
        .await
        .expect("legacy L2 row should read");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cpu.min, 10.0);
    assert_eq!(rows[0].memory.min, 30.0);
    assert_eq!(rows[0].swap.min, 50.0);
    assert_eq!(rows[0].load.min, 70.0);
    assert_eq!(rows[0].root_used.map(|stat| stat.min), Some(90.0));
    assert_eq!(rows[0].root_used.map(|stat| stat.max), Some(90.0));
}

#[tokio::test]
async fn history_coverage_reports_every_tier() {
    // Break caught: the storage coverage response reports only legacy L1/L2 totals.
    let fixture = TempDatabase::new("ladder-coverage");
    let store = fixture.store().await;
    store
        .insert_snapshot(1_000, &snapshot(1_000, 10.0))
        .await
        .expect("raw fixture sample should insert");
    store
        .upsert_tier_bucket(Tier::L3, &bucket(0, 5 * MINUTE_MS, 40, 10.0))
        .await
        .expect("L3 fixture bucket should upsert");
    store
        .upsert_tier_bucket(Tier::L4, &bucket(0, 60 * MINUTE_MS, 40, 10.0))
        .await
        .expect("L4 fixture bucket should upsert");

    let coverage = store
        .history_coverage(&DashboardSettings::default())
        .await
        .expect("ladder coverage should read");
    assert_eq!(
        coverage
            .tiers
            .iter()
            .map(|tier| (tier.tier.as_str(), tier.bucket_count))
            .collect::<Vec<_>>(),
        vec![("l1", 1), ("l2", 1), ("l3", 1), ("l4", 1)]
    );
    assert_eq!(coverage.tiers[0].resolution_ms, 1_500);
    assert_eq!(coverage.tiers[1].resolution_ms, MINUTE_MS);
    assert_eq!(coverage.tiers[2].resolution_ms, 5 * MINUTE_MS);
    assert_eq!(coverage.tiers[3].resolution_ms, 60 * MINUTE_MS);
}

fn snapshot(captured_at_ms: i64, cpu: f64) -> SystemSnapshot {
    SystemSnapshot {
        timestamp: format!("fixture-{captured_at_ms}"),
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
async fn prune_detail_history_batched_respects_batch_limit_and_time_budget_and_resumes_gone_mounts()
{
    // Break caught: detail pruning deletes unboundedly in one giant transaction,
    // ignores its time budget, or drops a gone mount's marker before draining
    // its fs_samples rows.
    let fixture = TempDatabase::new("detail-batched-budget");
    let store = fixture.store().await;
    let pool = fixture.pool().await;

    // Seed 12 expired rows for active volume 1 ("/") (timestamps 1..=12),
    // 12 rows + 3 mount events (ending in present=0) for gone mount "/ephemeral" on volume 2,
    // and 12 expired minute-tier process rows.
    let mut tx = pool.begin().await.expect("seed tx");
    sqlx::query("INSERT INTO process_commands (command_id, command) VALUES (1, 'worker')")
        .execute(&mut *tx)
        .await
        .expect("seed command");
    sqlx::query(
        "INSERT INTO fs_volumes (volume_id, filesystem, fs_type, size_bytes, mount_scope)
         VALUES (1, '/dev/sda1', 'ext4', 100, ''), (2, '/dev/sdb1', 'ext4', 100, '')",
    )
    .execute(&mut *tx)
    .await
    .expect("seed volumes");
    sqlx::query("INSERT INTO fs_mounts (mount, volume_id, present) VALUES ('/', 1, 1), ('/ephemeral', 2, 0)")
        .execute(&mut *tx)
        .await
        .expect("seed mounts");
    for ts in 1_i64..=12 {
        sqlx::query(
            "INSERT INTO fs_volume_samples (volume_id, captured_at_ms, used_bytes, available_bytes, used_percent)
             VALUES (1, ?1, ?2, 50, 50.0)",
        )
        .bind(ts * 1_000)
        .bind(ts)
        .execute(&mut *tx)
        .await
        .expect("seed active fs_volume_samples");
        sqlx::query(
            "INSERT INTO fs_volume_samples (volume_id, captured_at_ms, used_bytes, available_bytes, used_percent)
             VALUES (2, ?1, ?2, 50, 50.0)",
        )
        .bind(ts * 1_000)
        .bind(ts)
        .execute(&mut *tx)
        .await
        .expect("seed gone fs_volume_samples");
        sqlx::query(
            "INSERT INTO process_samples (captured_at_ms, rank, pid, command_id, cpu_percent, memory_percent, rss_bytes)
             VALUES (?1, 0, 42, 1, 1.0, 1.0, 100)",
        )
        .bind(ts * 1_000)
        .execute(&mut *tx)
        .await
        .expect("seed process_samples");
    }
    for (ts, volume_id, present) in [
        (1_000_i64, Some(2_i64), 1_i64),
        (5_000, Some(2), 1),
        (12_000, None, 0),
    ] {
        sqlx::query(
            "INSERT INTO fs_mount_events (captured_at_ms, mount, volume_id, present) VALUES (?1, '/ephemeral', ?2, ?3)",
        )
        .bind(ts)
        .bind(volume_id)
        .bind(present)
        .execute(&mut *tx)
        .await
        .expect("seed gone mount events");
    }
    sqlx::query(
        "INSERT INTO fs_mount_events (captured_at_ms, mount, volume_id, present) VALUES (1000, '/', 1, 1)",
    )
    .execute(&mut *tx)
    .await
    .expect("seed active mount event");
    tx.commit().await.expect("commit seed");

    let cutoff_ms = 100_000;
    let first = store
        .prune_detail_history_batched(cutoff_ms, 5, Some(std::time::Instant::now()))
        .await
        .expect("bounded pass should succeed");
    assert!(
        first.budget_exhausted,
        "already-elapsed deadline must stop after the first batch"
    );
    assert_eq!(first.deleted, 5, "must delete at most one 5-row batch");

    let gone_events_after_first: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM fs_mount_events WHERE mount = '/ephemeral'")
            .fetch_one(&pool)
            .await
            .expect("count gone events");
    assert_eq!(
        gone_events_after_first, 3,
        "gone-mount events must stay intact until an unbudgeted/follow-up pass reaches them"
    );

    let rest = store
        .prune_detail_history_batched(cutoff_ms, 5, None)
        .await
        .expect("follow-up pass should drain remaining expired rows");
    assert!(!rest.budget_exhausted);

    let active_fs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples WHERE volume_id = 1")
            .fetch_one(&pool)
            .await
            .expect("count active fs");
    let gone_fs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples WHERE volume_id = 2")
            .fetch_one(&pool)
            .await
            .expect("count gone fs");
    let gone_volumes: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM fs_volumes WHERE volume_id = 2")
            .fetch_one(&pool)
            .await
            .expect("count gone volumes");
    let gone_events: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM fs_mount_events WHERE mount = '/ephemeral'")
            .fetch_one(&pool)
            .await
            .expect("count gone events");
    let remaining_proc: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM process_samples")
        .fetch_one(&pool)
        .await
        .expect("count process_samples");

    assert_eq!(
        active_fs, 1,
        "active volume keeps its newest carry-forward floor"
    );
    assert_eq!(
        gone_fs, 0,
        "orphaned gone-mount volume samples must be completely drained"
    );
    assert_eq!(
        gone_volumes, 0,
        "orphaned gone-mount volume row must be removed"
    );
    assert_eq!(
        gone_events, 0,
        "gone mount events must be completely drained"
    );
    assert_eq!(remaining_proc, 0, "expired process_samples must be drained");
    pool.close().await;
}

// Per-thread scheduler CPU time, independent of wall-clock scheduling
// delays. Only count SQLx workers in the current test process.
#[cfg(target_os = "linux")]
fn sqlite_worker_ns() -> Option<u64> {
    let mut sum = 0_u64;
    for entry in std::fs::read_dir("/proc/self/task").ok()? {
        let task = entry.ok()?.path();
        if std::fs::read_to_string(task.join("comm"))
            .ok()?
            .starts_with("sqlx-sqlite")
        {
            let stats = std::fs::read_to_string(task.join("schedstat")).ok()?;
            sum += stats.split_whitespace().next()?.parse::<u64>().ok()?;
        }
    }
    (sum > 0).then_some(sum)
}

/// Reproducible, opt-in steady-state writer profile. No live database or
/// collector is involved. Allow 4 GiB of temporary space for the WAL and indexes.
#[tokio::test]
#[ignore = "writes about 1 GiB of synthetic history and measures wall time"]
async fn profile_populated_history_writer() {
    use std::time::Instant;

    let fixture = TempDatabase::new("profile");
    let store = fixture.store().await;
    let pool = fixture.pool().await;
    let now = 1_800_000_000_000_i64;
    let settings = config();
    for key in ["l3FoldedUntilMs", "l4FoldedUntilMs"] {
        store.history_state_set(key, &now, now).await.unwrap();
    }
    for phase in ["empty", "populated"] {
        if phase == "populated" {
            // 500,000 minutes with 20 processes per capture. Seed in chunks
            // to keep the WAL bounded and preserve both command indexes.
            sqlx::raw_sql(
                "WITH RECURSIVE ranks(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ranks WHERE i<20)
                 INSERT INTO process_commands(command_id,command) SELECT i+100,'task-'||i FROM ranks;",
            ).execute(&pool).await.unwrap();
            for batch in 0..50 {
                let start = now - (50 - batch) * 10_000 * MINUTE_MS;
                sqlx::query(
                    "WITH RECURSIVE minutes(t) AS (VALUES(?1) UNION ALL
                     SELECT t+60000 FROM minutes WHERE t<?1+9999*60000)
                     INSERT INTO metric_rollups_1m
                     SELECT t,t,t+59000,40,10,50,60,90,0,0,1,3,20,5,40,0,0,10,30 FROM minutes",
                )
                .bind(start)
                .execute(&pool)
                .await
                .unwrap();
                sqlx::query(
                    "INSERT INTO process_samples
                     (captured_at_ms,rank,pid,cpu_percent,memory_percent,rss_bytes,
                      parent_pid,started_at_ms,command_id,swap_bytes,cpu_rank)
                     SELECT bucket_start_ms,command_id-101,command_id+1234,1.5,2.5,123456789,
                     1234,?1,command_id,123456,command_id-101
                     FROM metric_rollups_1m CROSS JOIN process_commands
                     WHERE bucket_start_ms>=?1 AND bucket_start_ms<?1+600000000 AND command_id BETWEEN 101 AND 120",
                ).bind(start).execute(&pool).await.unwrap();
            }
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM process_samples WHERE captured_at_ms < ?")
                    .bind(now)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(count, 10_000_000);
            // Same populated fixture, no expired rows. Compare only
            // predicate cost so insert/maintenance timing stays independent.
            for statement in [
                "DELETE FROM metric_rollups_1m WHERE bucket_start_ms + 60000 <= 0",
                "DELETE FROM metric_rollups_1m WHERE bucket_start_ms <= -60000",
            ] {
                let mut elapsed = Vec::new();
                for _ in 0..20 {
                    let start = Instant::now();
                    let result = sqlx::query(statement).execute(&pool).await.unwrap();
                    elapsed.push(start.elapsed().as_micros());
                    assert_eq!(result.rows_affected(), 0);
                }
                elapsed.sort_unstable();
                eprintln!("{statement} us p50={} p95={}", elapsed[9], elapsed[18]);
            }
            for plan in [
                "EXPLAIN QUERY PLAN DELETE FROM metric_rollups_1m WHERE bucket_start_ms + 60000 <= 0",
                "EXPLAIN QUERY PLAN DELETE FROM metric_rollups_1m WHERE bucket_start_ms <= -60000",
                "EXPLAIN QUERY PLAN DELETE FROM process_samples WHERE rowid IN (SELECT rowid FROM process_samples WHERE captured_at_ms < 0 ORDER BY captured_at_ms,rank LIMIT 1000)",
            ] {
                let rows: Vec<(i64, i64, i64, String)> =
                    sqlx::query_as(plan).fetch_all(&pool).await.unwrap();
                eprintln!("{plan} {rows:?}");
            }
        }
        let bytes: i64 = sqlx::query_scalar(
            "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let mut writes = Vec::new();
        let mut upkeep = Vec::new();
        #[cfg(target_os = "linux")]
        let mut cpu_start = None;
        for tick in 0..44 {
            #[cfg(target_os = "linux")]
            if tick == 4 {
                cpu_start = sqlite_worker_ns();
            }
            let at = now + (if phase == "populated" { 300_000 } else { 0 }) + tick * 1500;
            let data = snapshot(at, 10.0);
            let begin = Instant::now();
            store.insert_snapshot(at, &data).await.unwrap();
            let elapsed = begin.elapsed();
            let begin = Instant::now();
            maintain_with_config(&store, &settings, at).await.unwrap();
            if tick >= 4 {
                writes.push(elapsed.as_micros());
                upkeep.push(begin.elapsed().as_micros());
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(ns) = cpu_start.and_then(|start| sqlite_worker_ns()?.checked_sub(start)) {
            eprintln!("{phase} SQLx worker CPU us/tick={}", ns / 40_000);
        }
        for (step, mut samples) in [("write", writes), ("maintenance", upkeep)] {
            samples.sort_unstable();
            eprintln!(
                "{phase} {bytes} bytes, {step} us p50={} p95={}",
                samples[19], samples[37]
            );
        }
    }
    pool.close().await;
    store.close().await.unwrap();
}

#[tokio::test]
async fn rollup_preview_and_prune_agree_at_bucket_end_and_missing_watermark() {
    // Break caught: saturating subtraction can expire a retained bucket
    // when the dependent tier has no watermark.
    let fixture = TempDatabase::new("indexed-cutoffs");
    let store = fixture.store().await;
    for tier in [Tier::L2, Tier::L3, Tier::L4] {
        let width = tier.resolution_ms();
        for start in [i64::MIN, -width, 0] {
            store
                .upsert_tier_bucket(tier, &bucket(start, width, 1, 10.0))
                .await
                .unwrap();
        }
        for (end, expected) in [
            (i64::MIN, 0),
            (i64::MIN + width, 1),
            (-1, 0),
            (0, 1),
            (width - 1, 0),
            (width, 1),
        ] {
            assert_eq!(
                store.count_rows_older_than(tier, end).await.unwrap(),
                expected
            );
            assert_eq!(
                store.prune_rollups(tier, end).await.unwrap(),
                expected as u64
            );
        }
    }
}
