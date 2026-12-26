//! Finished minutes as lowest, average and highest value, for a hub that
//! collects from several machines.
//!
//! The four main percentages come from the one-minute tier and reach as far back
//! as that tier. Everything else is summed up from raw rows, so it reaches back
//! as far as raw history is kept.

use sqlx::{AssertSqlSafe, Row};

use crate::{SqliteHistoryStore, StoreError, known_sensor_kinds_sql};

pub(crate) const LAST_COMMITTED_SAMPLE_MS: &str = "lastCommittedSampleMs";

/// What a row measures. `Sensor` and the `Gpu` ones have a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MinuteMetric {
    LoadOne,
    LoadFive,
    LoadFifteen,
    DiskRead,
    DiskWrite,
    NetworkReceived,
    NetworkSent,
    Sensor,
    GpuBusy,
    GpuMemory,
    GpuTemperature,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MinuteRow {
    pub minute_ms: i64,
    pub metric: MinuteMetric,
    /// The sensor's or GPU's stable id.
    pub device: Option<String>,
    pub min: f64,
    pub average: f64,
    pub max: f64,
    pub samples: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SensorDescription {
    pub stable_id: String,
    pub chip: String,
    /// `temp`, `fan`, `pwm` or `power`.
    pub kind: String,
    pub label: String,
    pub max: Option<f64>,
    pub critical: Option<f64>,
}

/// (metric, value, table, device). Only text from this list reaches the SQL.
const SOURCES: [(MinuteMetric, &str, &str, &str); 11] = [
    (MinuteMetric::LoadOne, "load_one", "metric_samples", "NULL"),
    (
        MinuteMetric::LoadFive,
        "load_five",
        "metric_samples",
        "NULL",
    ),
    (
        MinuteMetric::LoadFifteen,
        "load_fifteen",
        "metric_samples",
        "NULL",
    ),
    (
        MinuteMetric::DiskRead,
        "read_bytes_per_sec",
        "io_samples",
        "NULL",
    ),
    (
        MinuteMetric::DiskWrite,
        "write_bytes_per_sec",
        "io_samples",
        "NULL",
    ),
    (
        MinuteMetric::NetworkReceived,
        "rx_bytes_per_sec",
        "net_samples",
        "NULL",
    ),
    (
        MinuteMetric::NetworkSent,
        "tx_bytes_per_sec",
        "net_samples",
        "NULL",
    ),
    (
        MinuteMetric::Sensor,
        "value",
        "sensor_samples JOIN sensor_dim USING (sensor_id)",
        "stable_id",
    ),
    (
        MinuteMetric::GpuBusy,
        "busy_percent",
        "gpu_samples JOIN gpu_adapters USING (adapter_id)",
        "stable_id",
    ),
    (
        MinuteMetric::GpuMemory,
        "100.0 * memory_used_bytes / NULLIF(memory_total_bytes, 0)",
        "gpu_samples JOIN gpu_adapters USING (adapter_id)",
        "stable_id",
    ),
    (
        MinuteMetric::GpuTemperature,
        "temperature_c",
        "gpu_samples JOIN gpu_adapters USING (adapter_id)",
        "stable_id",
    ),
];

impl SqliteHistoryStore {
    /// The first minute at or after `since_ms` that has any history.
    pub async fn next_minute_with_history(&self, since_ms: i64) -> Result<Option<i64>, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT MIN(bucket_start_ms) FROM metric_rollups_1m WHERE bucket_start_ms >= ?",
        )
        .bind(since_ms)
        .fetch_one(&self.read_pool)
        .await?)
    }

    /// The largest stored capture timestamp. This can remain ahead of the host
    /// clock after a rollback, so it does not establish minute completeness.
    pub async fn newest_sample_ms(&self) -> Result<Option<i64>, StoreError> {
        Ok(
            sqlx::query_scalar("SELECT MAX(captured_at_ms) FROM metric_samples")
                .fetch_one(&self.read_pool)
                .await?,
        )
    }

    /// Capture time of the last committed raw sample and one-minute rollup,
    /// including exact-timestamp replacements after a clock rollback. Unlike a
    /// maximum, this watermark can move backwards and survives raw retention.
    /// Databases written before the watermark use their existing raw maximum
    /// until the next ordinary sample establishes commit order.
    pub async fn last_committed_sample_ms(&self) -> Result<Option<i64>, StoreError> {
        if let Some(committed_ms) = self
            .history_state_get::<i64>(LAST_COMMITTED_SAMPLE_MS)
            .await?
        {
            return Ok(Some(committed_ms));
        }
        self.newest_sample_ms().await
    }

    /// Everything but the main percentages, which `read_tier_buckets` has, from
    /// `since_ms` up to `until_ms`, not included.
    pub async fn read_minute_rows(
        &self,
        since_ms: i64,
        until_ms: i64,
    ) -> Result<Vec<MinuteRow>, StoreError> {
        let mut all = Vec::new();
        for (metric, value, table, device) in SOURCES {
            let sql = format!(
                "SELECT minute, device, MIN(value) AS low, AVG(value) AS average,
                        MAX(value) AS high, COUNT(value) AS samples
                 FROM (SELECT captured_at_ms / 60000 * 60000 AS minute, {device} AS device,
                              {value} AS value
                       FROM {table}
                       WHERE captured_at_ms >= ? AND captured_at_ms < ?)
                 WHERE value IS NOT NULL
                 GROUP BY minute, device
                 ORDER BY minute, device"
            );
            let rows = sqlx::query(AssertSqlSafe(sql))
                .bind(since_ms)
                .bind(until_ms)
                .fetch_all(&self.read_pool)
                .await?;
            for row in rows {
                all.push(MinuteRow {
                    minute_ms: row.try_get("minute")?,
                    metric,
                    device: row.try_get("device")?,
                    min: row.try_get("low")?,
                    average: row.try_get("average")?,
                    max: row.try_get("high")?,
                    samples: row.try_get("samples")?,
                });
            }
        }
        Ok(all)
    }

    /// Every sensor that history mentions, also one that is gone. Leaves out kinds
    /// that this version doesn't know, as the other history reads do.
    pub async fn read_sensor_descriptions(&self) -> Result<Vec<SensorDescription>, StoreError> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT stable_id, chip, kind, label, max_c, crit_c FROM sensor_dim
             WHERE kind IN ({}) ORDER BY sensor_id",
            known_sensor_kinds_sql()
        )))
        .fetch_all(&self.read_pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(SensorDescription {
                    stable_id: row.try_get("stable_id")?,
                    chip: row.try_get("chip")?,
                    kind: row.try_get("kind")?,
                    label: row.try_get("label")?,
                    max: row.try_get("max_c")?,
                    critical: row.try_get("crit_c")?,
                })
            })
            .collect()
    }

    /// Stable id and name of every GPU that history mentions.
    pub async fn read_gpu_names(&self) -> Result<Vec<(String, String)>, StoreError> {
        Ok(
            sqlx::query_as("SELECT stable_id, name FROM gpu_adapters ORDER BY adapter_id")
                .fetch_all(&self.read_pool)
                .await?,
        )
    }
}
