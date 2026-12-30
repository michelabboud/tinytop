//! Private PackWatch state, incident evaluation and durable notification outbox.
//!
//! An observation, its incident transition and its notification identity commit
//! together. Callers supply completed probe results and wall time; scheduling and
//! freshness decisions remain with the runner's monotonic clock. Opening this
//! database preserves existing observations. Only the exclusive runner calls
//! `begin_session` to invalidate cached evidence after a restart.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{
    Row, Sqlite, SqlitePool, Transaction,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteRow, SqliteSynchronous},
};

#[cfg(any(not(windows), test))]
use crate::private_files;

mod recovery;
pub use recovery::{RecoveryEvidence, RecoveryReading, RecoveryRequest};

const SCHEMA_VERSION: i64 = 2;
// "TTPW", distinguishing this database from telemetry and unrelated SQLite files.
const APPLICATION_ID: i64 = 0x5454_5057;
const HISTORY_SECONDS: i64 = 7 * 24 * 60 * 60;
const MAX_HISTORY_EVENTS: i64 = 10_000;
/// 64 local checks and 32 peers, each with 64 checks and a heartbeat.
const MAX_ACTIVE_KEYS: i64 = 64 + 32 * (64 + 1);
const MAX_PENDING_NOTIFICATIONS: i64 = 100;
const MAX_RECENT_TRANSITIONS: i64 = 100;
const MAX_RECENT_CLOSED_INCIDENTS: i64 = 100;
const MAX_KEY_BYTES: usize = 256;
const MAX_PEERS: usize = 32;
const PEER_ID_BYTES: usize = 64;
const MAX_REASON_BYTES: usize = 512;
const MAX_CONFIG_BYTES: usize = 256 * 1024;
const MAX_BATCH_RESULTS: usize = 128;
const MAX_DELIVERY_ATTEMPTS: u32 = 5;
const DELIVERY_LEASE_SECONDS: i64 = 60;
const FIRST_RETRY_SECONDS: i64 = 5;
const MAX_RETRY_SECONDS: i64 = 300;
const DATABASE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct HealthStore {
    pool: SqlitePool,
    retry_clock: Arc<Mutex<Option<(i64, Instant)>>>,
    bulk_json: bool,
}

/// A completed probe result for an atomic, revision-checked batch.
#[derive(Clone, Debug, Serialize)]
pub struct HealthResult {
    /// Monotonic deadline supplied by the observer. Never persisted or sent.
    #[serde(skip)]
    pub expires_at: Option<Instant>,
    pub key: String,
    pub state: String,
    pub reason: String,
    pub now: i64,
    /// Original observation time estimated on this machine, for state age only.
    pub sample_at: Option<i64>,
    pub failures: u32,
    pub recoveries: u32,
    pub notify: bool,
}

impl HealthResult {
    fn observation(&self) -> Observation<'_> {
        Observation {
            key: &self.key,
            state: &self.state,
            reason: &self.reason,
            now: self.now,
            sample_at: self.sample_at,
            failures: self.failures,
            recoveries: self.recoveries,
            notify: self.notify,
        }
    }
}

#[derive(Serialize)]
struct RecordedEvent<'a> {
    key: &'a str,
    state: &'a str,
    reason: &'a str,
    observed_at: i64,
    incident_id: Option<i64>,
    sequence: Option<i64>,
    transition: Option<&'static str>,
}

/// A claimed delivery. Retry with the same `dedup_key`; `attempt` protects
/// against an expired delivery completing after another worker has reclaimed it.
#[derive(Clone, Debug, Serialize)]
pub struct PendingNotification {
    pub id: i64,
    pub observer_id: String,
    pub dedup_key: String,
    pub key: String,
    pub incident_id: i64,
    pub sequence: i64,
    pub transition: String,
    pub reason: String,
    pub observed_at: i64,
    pub attempt: u32,
    pub opening_outcome: Option<String>,
}

struct Observation<'a> {
    key: &'a str,
    state: &'a str,
    reason: &'a str,
    now: i64,
    sample_at: Option<i64>,
    failures: u32,
    recoveries: u32,
    notify: bool,
}

impl Observation<'_> {
    fn validate(&self) -> Result<(), String> {
        validate_key(self.key)?;
        validate_text(self.reason, MAX_REASON_BYTES, "reason")?;
        validate_time(self.now)?;
        if let Some(sample_at) = self.sample_at {
            validate_time(sample_at)?;
        }
        if !matches!(self.state, "healthy" | "unhealthy" | "unknown" | "stale") {
            return Err("invalid PackWatch observation state".into());
        }
        if self.failures == 0 || self.recoveries == 0 {
            return Err("PackWatch incident thresholds must be positive".into());
        }
        Ok(())
    }
}

/// Latest incident per local key (including retired labels). Contains no destination, target,
/// credentials, peer data, or unbounded notification details.
pub struct LocalIncident {
    pub id: i64,
    pub sequence: i64,
    pub state: String,
    pub delivery: String,
}

impl HealthStore {
    /// Open a separate health database. Existing evidence is never invalidated
    /// here: status/configuration clients also open this store.
    pub async fn open(path: &Path) -> Result<Self, String> {
        let path = prepare_path(path)?;
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(DATABASE_TIMEOUT)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(false)
                    .foreign_keys(true)
                    .synchronous(SqliteSynchronous::Full)
                    .busy_timeout(DATABASE_TIMEOUT),
            )
            .await
            .map_err(db_error)?;
        let bulk_json = supports_bulk_json(&pool).await?;
        let store = Self {
            pool,
            retry_clock: Arc::new(Mutex::new(None)),
            bulk_json,
        };
        store.initialize().await?;
        // Validate the application and version before changing journal mode.
        sqlx::query("PRAGMA journal_mode = WAL")
            .execute(&store.pool)
            .await
            .map_err(db_error)?;
        // SQLite owns sidecar creation. Recheck the directory, database and any
        // sidecars after initialization as well as before opening the database.
        #[cfg(windows)]
        prepare_path(&path)?;
        Ok(store)
    }

    async fn initialize(&self) -> Result<(), String> {
        let mut tx = self.write_transaction().await?;
        let application: i64 = sqlx::query_scalar("PRAGMA application_id")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if application == APPLICATION_ID && version == SCHEMA_VERSION {
            tx.commit().await.map_err(db_error)?;
            return Ok(());
        }
        if application == APPLICATION_ID && version == 1 {
            // `null` marks an unknown legacy trust baseline. Its first
            // reconciliation invalidates all remote evidence before recording
            // the current sidecar grants. The migration is crash-atomic.
            sqlx::raw_sql(
                "ALTER TABLE health_meta ADD COLUMN peer_grants_json TEXT NOT NULL DEFAULT 'null';
                 PRAGMA user_version = 2;",
            )
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            return tx.commit().await.map_err(db_error);
        }
        let tables: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if application != 0 || version != 0 || tables != 0 {
            return Err(format!(
                "unsupported PackWatch database application/version ({application}/{version}); preserve the database and use a compatible TinyTop version"
            ));
        }
        sqlx::raw_sql(
            "CREATE TABLE health_meta (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                revision INTEGER NOT NULL CHECK (revision >= 0),
                config_json TEXT NOT NULL,
                observer_id TEXT NOT NULL,
                peer_grants_json TEXT NOT NULL DEFAULT '{}',
                notification_attempts INTEGER NOT NULL DEFAULT 0,
                notifications_delivered INTEGER NOT NULL DEFAULT 0,
                notifications_failed INTEGER NOT NULL DEFAULT 0,
                notifications_suppressed INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO health_meta (id, revision, config_json, observer_id)
                VALUES (1, 0, '{}', lower(hex(randomblob(16))));
            CREATE TABLE health_states (
                key TEXT PRIMARY KEY,
                state TEXT NOT NULL CHECK (state IN ('healthy', 'unhealthy', 'unknown', 'stale')),
                reason TEXT NOT NULL,
                observed_at INTEGER NOT NULL,
                consecutive_failures INTEGER NOT NULL,
                consecutive_recoveries INTEGER NOT NULL,
                incident_id INTEGER
            );
            CREATE TABLE health_incidents (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                key TEXT NOT NULL,
                opened_at INTEGER NOT NULL,
                opening_reason TEXT NOT NULL,
                state TEXT NOT NULL CHECK (state IN ('open', 'recovered', 'revoked')),
                recovered_at INTEGER,
                recovery_reason TEXT,
                transition_sequence INTEGER NOT NULL
            );
            CREATE UNIQUE INDEX health_one_open_incident ON health_incidents (key) WHERE state = 'open';
            CREATE TABLE health_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                key TEXT NOT NULL,
                state TEXT NOT NULL,
                reason TEXT NOT NULL,
                observed_at INTEGER NOT NULL,
                incident_id INTEGER,
                sequence INTEGER,
                transition TEXT
            );
            CREATE INDEX health_events_time ON health_events (observed_at);
            CREATE TABLE health_notifications (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                incident_id INTEGER NOT NULL REFERENCES health_incidents (id) ON DELETE CASCADE,
                sequence INTEGER NOT NULL,
                key TEXT NOT NULL,
                transition TEXT NOT NULL,
                reason TEXT NOT NULL,
                observed_at INTEGER NOT NULL,
                status TEXT NOT NULL CHECK (status IN ('pending', 'delivered', 'failed', 'suppressed')),
                attempts INTEGER NOT NULL DEFAULT 0,
                next_attempt_at INTEGER NOT NULL,
                detail TEXT NOT NULL DEFAULT '',
                UNIQUE (incident_id, sequence)
            );
            CREATE INDEX health_notifications_due ON health_notifications (status, next_attempt_at);
            PRAGMA application_id = 1414811735;
            PRAGMA user_version = 2;",
        )
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }

    async fn write_transaction(&self) -> Result<Transaction<'static, Sqlite>, String> {
        // Acquire SQLite's writer reservation before reading counters/revisions,
        // including when CLI and runner use separate pools/processes.
        self.pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(db_error)
    }

    /// Obtain fresh evidence from the runner without exposing a management
    /// port. Concurrent readers can share the same subsequent acknowledgement.
    pub async fn request_pulse(&self) -> Result<Option<i64>, String> {
        let ready: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='health_pulse')",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)?;
        if !ready {
            return Ok(None);
        }
        sqlx::query_scalar(
            "UPDATE health_pulse SET requested=requested+1 WHERE id=1 RETURNING requested",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)
    }
    pub async fn pulse_confirmed(&self, request: i64) -> Result<bool, String> {
        sqlx::query_scalar("SELECT confirmed>=? FROM health_pulse WHERE id=1")
            .bind(request)
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)
    }
    /// No writes during idle polls. A request arriving after our snapshot
    /// waits for the next poll, even if a previous reader is still waiting.
    pub async fn answer_pulse(&self) -> Result<(), String> {
        let requested: Option<i64> = sqlx::query_scalar(
            "SELECT requested FROM health_pulse WHERE id=1 AND requested>confirmed",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        if let Some(ticket) = requested {
            sqlx::query("UPDATE health_pulse SET confirmed=? WHERE id=1")
                .bind(ticket)
                .execute(&self.pool)
                .await
                .map_err(db_error)?;
        }
        Ok(())
    }

    /// Runner-only operation, after acquiring its exclusive process lock.
    /// Open incidents survive; cached results and incomplete streaks cannot
    /// recover them after restart without fresh completed probes.
    pub async fn begin_session(&self, now: i64) -> Result<(), String> {
        validate_time(now)?;
        let mut tx = self.write_transaction().await?;
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS health_pulse(id INTEGER PRIMARY KEY CHECK(id=1),requested INTEGER NOT NULL,confirmed INTEGER NOT NULL);
            INSERT OR IGNORE INTO health_pulse VALUES (1,0,0);")
            .execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query(
            "UPDATE health_states SET state = 'stale', reason = 'session_restart',
                consecutive_failures = 0, consecutive_recoveries = 0",
        )
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        prune(&mut tx, now).await?;
        tx.commit().await.map_err(db_error)
    }

    // Positional arguments retain the runner's small, dependency-free contract.
    #[allow(clippy::too_many_arguments)]
    pub async fn record(
        &self,
        key: &str,
        state: &str,
        reason: &str,
        now: i64,
        failures: u32,
        recoveries: u32,
        notify: bool,
    ) -> Result<(), String> {
        let observation = Observation {
            key,
            state,
            reason,
            now,
            sample_at: None,
            failures,
            recoveries,
            notify,
        };
        observation.validate()?;
        let mut tx = self.write_transaction().await?;
        record_in(&mut tx, &observation).await?;
        prune(&mut tx, now).await?;
        tx.commit().await.map_err(db_error)
    }

    /// As `record`, with an atomic configuration revision check. A probe begun
    /// before a reset cannot recreate its previous state or clear an incident.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_if_current(
        &self,
        revision: i64,
        key: &str,
        state: &str,
        reason: &str,
        now: i64,
        failures: u32,
        recoveries: u32,
        notify: bool,
    ) -> Result<(), String> {
        let observation = Observation {
            key,
            state,
            reason,
            now,
            sample_at: None,
            failures,
            recoveries,
            notify,
        };
        observation.validate()?;
        let mut tx = self.write_transaction().await?;
        check_revision(&mut tx, revision).await?;
        record_in(&mut tx, &observation).await?;
        prune(&mut tx, now).await?;
        tx.commit().await.map_err(db_error)
    }

    /// Evaluate in input order and commit the entire batch or none of it.
    /// Healthy keys without an open incident share bulk state/event writes;
    /// every entry for other keys uses the same evaluator as `record`.
    /// History is pruned once, using the final result's observation time.
    pub async fn record_batch_if_current(
        &self,
        revision: i64,
        results: &[HealthResult],
    ) -> Result<(), String> {
        if results.len() > MAX_BATCH_RESULTS {
            return Err("PackWatch result batch exceeds 128 entries".into());
        }
        for result in results {
            result.observation().validate()?;
        }
        let mut tx = self.write_transaction().await?;
        check_revision(&mut tx, revision).await?;
        // Queueing, publishing and obtaining the write lock can outlive a
        // sample. Evaluate its age only once the transaction owns the writer.
        let at = Instant::now();
        let expired = |r: &HealthResult| r.expires_at.is_some_and(|deadline| deadline <= at);
        let mut effective = std::borrow::Cow::Borrowed(results);
        if results.iter().any(expired) {
            for result in effective.to_mut().iter_mut().filter(|r| expired(r)) {
                result.state = "stale".into();
                result.reason = "observation_expired".into();
            }
        }
        let results = effective.as_ref();
        if self.bulk_json && !results.is_empty() {
            record_batch_in(&mut tx, results).await?;
        } else {
            for result in results {
                record_in(&mut tx, &result.observation()).await?;
            }
        }
        if let Some(last) = results.last() {
            prune(&mut tx, last.now).await?;
        }
        tx.commit().await.map_err(db_error)
    }

    /// Revision zero contains `{}`; type/default interpretation belongs to the
    /// configuration owner. Secrets must remain in protected credential files.
    pub async fn config(&self) -> Result<(i64, Value), String> {
        let row = sqlx::query("SELECT revision, config_json FROM health_meta WHERE id = 1")
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        let revision = row.try_get("revision").map_err(db_error)?;
        let encoded: String = row.try_get("config_json").map_err(db_error)?;
        let value = serde_json::from_str(&encoded)
            .map_err(|error| format!("invalid stored PackWatch configuration: {error}"))?;
        Ok((revision, value))
    }

    /// Reconcile the authoritative trust sidecar with durable health evidence.
    /// Callers hold their sidecar mutation lock through this operation. A crash
    /// after changing that sidecar is repaired by the next reconciliation;
    /// probes from the previous trust/configuration revision cannot write back.
    pub async fn reconcile_peers(
        &self,
        grants: &BTreeMap<String, String>,
        now: i64,
    ) -> Result<i64, String> {
        validate_time(now)?;
        if grants.len() > MAX_PEERS {
            return Err("too many PackWatch peer grants".into());
        }
        for (peer, grant) in grants {
            if !valid_peer_id(peer) || grant.is_empty() {
                return Err("invalid PackWatch peer grant identity".into());
            }
            validate_text(grant, MAX_KEY_BYTES, "peer grant")?;
        }
        // Runtime/status polling normally needs only this read. Re-read under
        // the writer reservation if anything changed to avoid lost updates.
        let row = sqlx::query("SELECT revision, peer_grants_json FROM health_meta WHERE id = 1")
            .fetch_one(&self.pool)
            .await
            .map_err(db_error)?;
        let (revision, previous) = peer_grants(&row)?;
        if previous.as_ref() == Some(grants) {
            return Ok(revision);
        }
        let mut tx = self.write_transaction().await?;
        let row = sqlx::query("SELECT revision, peer_grants_json FROM health_meta WHERE id = 1")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        let (revision, previous) = peer_grants(&row)?;
        if previous.as_ref() == Some(grants) {
            tx.commit().await.map_err(db_error)?;
            return Ok(revision);
        }
        let next_revision = revision
            .checked_add(1)
            .ok_or("PackWatch configuration revision exhausted")?;
        // Include orphaned incidents/outbox rows as well as active state, so a
        // prior interrupted trust update cannot leave deliverable old evidence.
        let keys: Vec<String> = sqlx::query_scalar(
            "SELECT key FROM health_states
             UNION SELECT key FROM health_incidents WHERE state = 'open'
             UNION SELECT key FROM health_notifications WHERE status = 'pending'",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        for key in keys {
            if let Some(peer) = key_peer(&key)
                && previous
                    .as_ref()
                    .is_none_or(|old| old.get(peer) != grants.get(peer))
            {
                reset_in(&mut tx, &key, now, "peer_trust_changed").await?;
            }
        }
        let encoded = serde_json::to_string(grants).map_err(|error| error.to_string())?;
        sqlx::query("UPDATE health_meta SET revision = ?, peer_grants_json = ? WHERE id = 1")
            .bind(next_revision)
            .bind(encoded)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        prune(&mut tx, now).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(next_revision)
    }

    pub async fn compare_exchange_config(
        &self,
        expected_revision: i64,
        value: &Value,
    ) -> Result<i64, String> {
        self.compare_exchange_reset(expected_revision, value, &[], current_time()?)
            .await
    }

    /// Replace configuration and invalidate affected keys in one transaction.
    /// Deleted state slots are reusable, so configuration churn cannot exhaust
    /// the active-key limit. Incident and delivery history remain inspectable.
    pub async fn compare_exchange_reset(
        &self,
        expected_revision: i64,
        value: &Value,
        keys: &[String],
        now: i64,
    ) -> Result<i64, String> {
        validate_time(now)?;
        if !value.is_object() {
            return Err("PackWatch configuration must be a JSON object".into());
        }
        if keys.len() > MAX_ACTIVE_KEYS as usize {
            return Err("too many PackWatch configuration reset keys".into());
        }
        for key in keys {
            validate_key(key)?;
        }
        let encoded = serde_json::to_string(value).map_err(|error| error.to_string())?;
        if encoded.len() > MAX_CONFIG_BYTES {
            return Err("PackWatch configuration exceeds its storage limit".into());
        }
        let revision = expected_revision
            .checked_add(1)
            .filter(|value| *value > 0)
            .ok_or("PackWatch configuration revision exhausted or invalid")?;
        let mut tx = self.write_transaction().await?;
        check_revision(&mut tx, expected_revision).await?;
        sqlx::query("UPDATE health_meta SET revision = ?, config_json = ? WHERE id = 1")
            .bind(revision)
            .bind(encoded)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        for key in keys {
            reset_in(&mut tx, key, now, "configuration_changed").await?;
        }
        prune(&mut tx, now).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(revision)
    }

    pub async fn reset(&self, key: &str, now: i64, reason: &str) -> Result<(), String> {
        validate_key(key)?;
        validate_time(now)?;
        validate_text(reason, MAX_REASON_BYTES, "reason")?;
        let mut tx = self.write_transaction().await?;
        reset_in(&mut tx, key, now, reason).await?;
        prune(&mut tx, now).await?;
        tx.commit().await.map_err(db_error)
    }

    /// Claim due deliveries atomically, leasing each for sixty seconds. Each
    /// claim consumes one of five attempts, even if the process dies before it
    /// can record an outcome. Opening attempts finish/exhaust before recovery.
    pub async fn pending_notifications(
        &self,
        now: i64,
        limit: u32,
    ) -> Result<Vec<PendingNotification>, String> {
        self.pending_notifications_at(now, limit, Instant::now())
            .await
    }

    fn delivery_time(&self, wall_time: i64, monotonic: Instant) -> Result<i64, String> {
        let mut clock = self
            .retry_clock
            .lock()
            .map_err(|_| "PackWatch retry clock lock poisoned")?;
        let (epoch, origin) = clock.get_or_insert((wall_time, monotonic));
        let elapsed = i64::try_from(monotonic.saturating_duration_since(*origin).as_secs())
            .unwrap_or(i64::MAX);
        Ok(epoch.saturating_add(elapsed))
    }

    async fn pending_notifications_at(
        &self,
        now: i64,
        limit: u32,
        monotonic: Instant,
    ) -> Result<Vec<PendingNotification>, String> {
        validate_time(now)?;
        let delivery_now = self.delivery_time(now, monotonic)?;
        let mut tx = self.write_transaction().await?;
        // A previous process may have persisted deadlines before a wall-clock
        // correction. Never carry more than the maximum retry wait into this
        // process. Fresh, unattempted notices have no scheduling delay.
        sqlx::query(
            "UPDATE health_notifications SET next_attempt_at = MIN(next_attempt_at,
                CASE WHEN attempts = 0 THEN ? ELSE ? END) WHERE status = 'pending'",
        )
        .bind(delivery_now)
        .bind(delivery_now.saturating_add(MAX_RETRY_SECONDS))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        let exhausted = sqlx::query(
            "UPDATE health_notifications SET status = 'failed', detail = 'delivery_lease_exhausted'
             WHERE status = 'pending' AND attempts >= ? AND next_attempt_at <= ?",
        )
        .bind(i64::from(MAX_DELIVERY_ATTEMPTS))
        .bind(delivery_now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?
        .rows_affected();
        sqlx::query(
            "UPDATE health_meta SET notifications_failed = notifications_failed + ? WHERE id = 1",
        )
        .bind(exhausted as i64)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        let rows = sqlx::query(
            "SELECT n.*, (SELECT opening.status FROM health_notifications opening
                WHERE opening.incident_id = n.incident_id AND opening.sequence = 1) AS opening_outcome
             FROM health_notifications n
             WHERE n.status = 'pending' AND n.next_attempt_at <= ? AND n.attempts < ?
                AND NOT EXISTS (SELECT 1 FROM health_notifications previous
                    WHERE previous.incident_id = n.incident_id AND previous.sequence < n.sequence
                        AND previous.status = 'pending')
             ORDER BY n.id LIMIT ?",
        )
        .bind(delivery_now)
        .bind(i64::from(MAX_DELIVERY_ATTEMPTS))
        .bind(i64::from(limit).min(MAX_PENDING_NOTIFICATIONS))
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        let mut notifications = Vec::with_capacity(rows.len());
        let observer_id: String =
            sqlx::query_scalar("SELECT observer_id FROM health_meta WHERE id = 1")
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        for row in rows {
            let id: i64 = row.try_get("id").map_err(db_error)?;
            let incident_id: i64 = row.try_get("incident_id").map_err(db_error)?;
            let sequence: i64 = row.try_get("sequence").map_err(db_error)?;
            let attempts: i64 = row.try_get("attempts").map_err(db_error)?;
            let attempt = u32::try_from(attempts + 1)
                .map_err(|_| "invalid stored PackWatch notification attempt")?;
            sqlx::query(
                "UPDATE health_notifications SET attempts = ?, next_attempt_at = ? WHERE id = ?",
            )
            .bind(i64::from(attempt))
            .bind(delivery_now.saturating_add(DELIVERY_LEASE_SECONDS))
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            notifications.push(PendingNotification {
                id,
                observer_id: observer_id.clone(),
                dedup_key: format!("packwatch:{observer_id}:{incident_id}:{sequence}"),
                key: row.try_get("key").map_err(db_error)?,
                incident_id,
                sequence,
                transition: row.try_get("transition").map_err(db_error)?,
                reason: row.try_get("reason").map_err(db_error)?,
                observed_at: row.try_get("observed_at").map_err(db_error)?,
                attempt,
                opening_outcome: if sequence == 1 {
                    None
                } else {
                    row.try_get("opening_outcome").map_err(db_error)?
                },
            });
        }
        sqlx::query(
            "UPDATE health_meta SET notification_attempts = notification_attempts + ? WHERE id = 1",
        )
        .bind(notifications.len() as i64)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        prune(&mut tx, now).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(notifications)
    }

    pub async fn finish_notification(
        &self,
        id: i64,
        attempt: u32,
        delivered: bool,
        now: i64,
        detail: &str,
    ) -> Result<(), String> {
        self.finish_notification_at(id, attempt, delivered, now, detail, Instant::now())
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_notification_at(
        &self,
        id: i64,
        attempt: u32,
        delivered: bool,
        now: i64,
        detail: &str,
        monotonic: Instant,
    ) -> Result<(), String> {
        validate_time(now)?;
        validate_text(detail, MAX_REASON_BYTES, "delivery detail")?;
        let delivery_now = self.delivery_time(now, monotonic)?;
        let mut tx = self.write_transaction().await?;
        let row = sqlx::query("SELECT attempts, status FROM health_notifications WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or("unknown PackWatch notification")?;
        let stored_attempt: i64 = row.try_get("attempts").map_err(db_error)?;
        let status: String = row.try_get("status").map_err(db_error)?;
        if attempt == 0 || stored_attempt != i64::from(attempt) {
            return Err("stale PackWatch notification attempt".into());
        }
        if status == "delivered" && delivered {
            tx.commit().await.map_err(db_error)?;
            return Ok(());
        }
        if status != "pending" {
            return Err("PackWatch notification is no longer pending".into());
        }
        let next_status = if delivered {
            "delivered"
        } else if attempt >= MAX_DELIVERY_ATTEMPTS {
            "failed"
        } else {
            "pending"
        };
        let retry = FIRST_RETRY_SECONDS
            .saturating_mul(1_i64 << attempt.min(MAX_DELIVERY_ATTEMPTS).saturating_sub(1))
            .min(MAX_RETRY_SECONDS);
        sqlx::query("UPDATE health_notifications SET status = ?, next_attempt_at = ?, detail = ? WHERE id = ?")
            .bind(next_status)
            .bind(delivery_now.saturating_add(retry))
            .bind(detail)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query(
            "UPDATE health_meta SET notifications_delivered = notifications_delivered + ?,
                notifications_failed = notifications_failed + ? WHERE id = 1",
        )
        .bind(i64::from(delivered))
        .bind(i64::from(next_status == "failed"))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        prune(&mut tx, now).await?;
        tx.commit().await.map_err(db_error)
    }

    /// The dashboard truncates closed incidents globally. Reporting instead
    /// needs the most recent transition for each local key, even if
    /// an unrelated check has flapped many times. Never infer recovery when
    /// the last transition was a revocation.
    pub async fn local_incidents(&self) -> Result<BTreeMap<String, LocalIncident>, String> {
        let rows = sqlx::query(
            "SELECT i.key, i.id, i.state, i.transition_sequence, n.status
             FROM health_incidents i
             JOIN (SELECT key, MAX(id) latest FROM health_incidents
                   WHERE key GLOB 'local/*' GROUP BY key) recent ON recent.latest = i.id
             LEFT JOIN health_notifications n ON n.incident_id = i.id
                  AND n.sequence = i.transition_sequence
             WHERE i.state IN ('open','recovered')",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        rows.into_iter()
            .map(|row| {
                let key: String = row.try_get("key").map_err(db_error)?;
                let id: i64 = row.try_get("id").map_err(db_error)?;
                let sequence: i64 = row.try_get("transition_sequence").map_err(db_error)?;
                let status: Option<String> = row.try_get("status").map_err(db_error)?;
                Ok((
                    key,
                    LocalIncident {
                        id,
                        sequence,
                        state: row.try_get("state").map_err(db_error)?,
                        delivery: status.unwrap_or_else(|| "unknown".into()),
                    },
                ))
            })
            .collect()
    }

    /// A consistent snapshot. Ages are nonnegative despite wall-clock rollback;
    /// the runner alone determines whether a result has actually become stale.
    pub async fn status(&self) -> Result<Value, String> {
        let now = current_time()?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let meta = sqlx::query("SELECT * FROM health_meta WHERE id = 1")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        let states = sqlx::query("SELECT * FROM health_states ORDER BY key")
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?
            .into_iter()
            .map(|row| state_json(row, now))
            .collect::<Result<Vec<_>, _>>()?;
        let incident_rows = sqlx::query(
            "SELECT * FROM health_incidents WHERE state = 'open' OR id IN (
                SELECT id FROM health_incidents WHERE state <> 'open' ORDER BY id DESC LIMIT ?)
             ORDER BY id DESC",
        )
        .bind(MAX_RECENT_CLOSED_INCIDENTS)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        let notice_rows = sqlx::query(
            "SELECT incident_id, sequence, transition, attempts, status FROM health_notifications
             WHERE incident_id IN (
                SELECT id FROM health_incidents WHERE state = 'open' OR id IN (
                    SELECT id FROM health_incidents WHERE state <> 'open' ORDER BY id DESC LIMIT ?))
             ORDER BY incident_id, sequence",
        )
        .bind(MAX_RECENT_CLOSED_INCIDENTS)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        let mut outcomes: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
        for row in notice_rows {
            let incident_id: i64 = row.try_get("incident_id").map_err(db_error)?;
            outcomes.entry(incident_id).or_default().push(json!({
                "sequence": row.try_get::<i64, _>("sequence").map_err(db_error)?,
                "transition": row.try_get::<String, _>("transition").map_err(db_error)?,
                "attempts": row.try_get::<i64, _>("attempts").map_err(db_error)?,
                "status": row.try_get::<String, _>("status").map_err(db_error)?,
            }));
        }
        let incidents = incident_rows
            .into_iter()
            .map(|row| {
                let id: i64 = row.try_get("id").map_err(db_error)?;
                incident_json(row, outcomes.remove(&id).unwrap_or_default())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let transitions = sqlx::query(
            "SELECT * FROM health_events WHERE transition IS NOT NULL ORDER BY id DESC LIMIT ?",
        )
        .bind(MAX_RECENT_TRANSITIONS)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(event_json)
        .collect::<Result<Vec<_>, _>>()?;
        let pending: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM health_notifications WHERE status = 'pending'",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        let result = json!({
            "schema_version": SCHEMA_VERSION,
            "observer_id": meta.try_get::<String, _>("observer_id").map_err(db_error)?,
            "configuration_revision": meta.try_get::<i64, _>("revision").map_err(db_error)?,
            "as_of": now,
            "states": states,
            "incidents": incidents,
            "transitions": transitions,
            "notifications": {
                "pending": pending,
                "delivered": meta.try_get::<i64, _>("notifications_delivered").map_err(db_error)?,
                "failed": meta.try_get::<i64, _>("notifications_failed").map_err(db_error)?,
                "suppressed": meta.try_get::<i64, _>("notifications_suppressed").map_err(db_error)?,
                "attempts": meta.try_get::<i64, _>("notification_attempts").map_err(db_error)?,
            }
        });
        tx.commit().await.map_err(db_error)?;
        Ok(result)
    }
}

type PeerGrantMap = BTreeMap<String, String>;

fn peer_grants(row: &SqliteRow) -> Result<(i64, Option<PeerGrantMap>), String> {
    let revision = row.try_get("revision").map_err(db_error)?;
    let encoded: String = row.try_get("peer_grants_json").map_err(db_error)?;
    let grants = serde_json::from_str(&encoded)
        .map_err(|error| format!("invalid stored PackWatch peer grants: {error}"))?;
    Ok((revision, grants))
}

fn valid_peer_id(peer: &str) -> bool {
    peer.len() == PEER_ID_BYTES
        && peer
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn key_peer(key: &str) -> Option<&str> {
    let peer = key.strip_prefix("heartbeat/").or_else(|| {
        key.strip_prefix("peer/")
            .and_then(|suffix| suffix.split_once('/').map(|(peer, _)| peer))
    })?;
    valid_peer_id(peer).then_some(peer)
}

async fn check_revision(tx: &mut Transaction<'_, Sqlite>, expected: i64) -> Result<(), String> {
    let current: i64 = sqlx::query_scalar("SELECT revision FROM health_meta WHERE id = 1")
        .fetch_one(&mut **tx)
        .await
        .map_err(db_error)?;
    if expected < 0 || current != expected {
        return Err(format!(
            "PackWatch configuration revision conflict: expected {expected}, current {current}"
        ));
    }
    Ok(())
}

async fn record_in(
    tx: &mut Transaction<'_, Sqlite>,
    result: &Observation<'_>,
) -> Result<(), String> {
    let event = evaluate_in(tx, result).await?;
    sqlx::query(
        "INSERT INTO health_events (key, state, reason, observed_at, incident_id, sequence, transition)
            VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(event.key).bind(event.state).bind(event.reason).bind(event.observed_at)
    .bind(event.incident_id).bind(event.sequence).bind(event.transition)
    .execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}

async fn evaluate_in<'a>(
    tx: &mut Transaction<'_, Sqlite>,
    result: &Observation<'a>,
) -> Result<RecordedEvent<'a>, String> {
    let old = sqlx::query("SELECT * FROM health_states WHERE key = ?")
        .bind(result.key)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?;
    if old.is_none() {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM health_states")
            .fetch_one(&mut **tx)
            .await
            .map_err(db_error)?;
        if count >= MAX_ACTIVE_KEYS {
            return Err(
                "PackWatch active check limit reached; reset removed checks before adding more"
                    .into(),
            );
        }
    }
    let mut incident_id = old
        .as_ref()
        .map(|row| row.try_get::<Option<i64>, _>("incident_id"))
        .transpose()
        .map_err(db_error)?
        .flatten();
    let failures = old
        .as_ref()
        .map(|row| row.try_get::<i64, _>("consecutive_failures"))
        .transpose()
        .map_err(db_error)?
        .unwrap_or(0);
    let recoveries = old
        .as_ref()
        .map(|row| row.try_get::<i64, _>("consecutive_recoveries"))
        .transpose()
        .map_err(db_error)?
        .unwrap_or(0);
    let observed_at = match result.sample_at {
        Some(sample_at) => sample_at,
        None if result.state == "stale" => old
            .as_ref()
            .map(|row| row.try_get::<i64, _>("observed_at"))
            .transpose()
            .map_err(db_error)?
            .unwrap_or(result.now),
        None => result.now,
    };
    let (failures, recoveries) = match result.state {
        "unhealthy" => (failures.saturating_add(1).min(i64::from(u32::MAX)), 0),
        "healthy" => (0, recoveries.saturating_add(1).min(i64::from(u32::MAX))),
        _ => (0, 0),
    };
    let mut transition = None;
    let mut event_incident = incident_id;
    let mut sequence = None;
    if incident_id.is_none() && failures >= i64::from(result.failures) {
        let inserted = sqlx::query(
            "INSERT INTO health_incidents (key, opened_at, opening_reason, state, transition_sequence)
                VALUES (?, ?, ?, 'open', 1)",
        )
        .bind(result.key).bind(result.now).bind(result.reason)
        .execute(&mut **tx).await.map_err(db_error)?;
        let id = inserted.last_insert_rowid();
        incident_id = Some(id);
        event_incident = Some(id);
        sequence = Some(1_i64);
        transition = Some("opened");
        enqueue(tx, id, 1, "opened", result).await?;
    } else if let Some(id) = incident_id
        && recoveries >= i64::from(result.recoveries)
    {
        sqlx::query(
            "UPDATE health_incidents SET state = 'recovered', recovered_at = ?, recovery_reason = ?,
                transition_sequence = transition_sequence + 1 WHERE id = ? AND state = 'open'",
        )
        .bind(result.now).bind(result.reason).bind(id)
        .execute(&mut **tx).await.map_err(db_error)?;
        let next: i64 =
            sqlx::query_scalar("SELECT transition_sequence FROM health_incidents WHERE id = ?")
                .bind(id)
                .fetch_one(&mut **tx)
                .await
                .map_err(db_error)?;
        sequence = Some(next);
        transition = Some("recovered");
        enqueue(tx, id, next, "recovered", result).await?;
        incident_id = None;
    }
    sqlx::query(
        "INSERT INTO health_states (key, state, reason, observed_at, consecutive_failures,
            consecutive_recoveries, incident_id) VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (key) DO UPDATE SET state = excluded.state, reason = excluded.reason,
            observed_at = excluded.observed_at, consecutive_failures = excluded.consecutive_failures,
            consecutive_recoveries = excluded.consecutive_recoveries, incident_id = excluded.incident_id",
    )
    .bind(result.key).bind(result.state).bind(result.reason).bind(observed_at)
    .bind(failures).bind(recoveries).bind(incident_id)
    .execute(&mut **tx).await.map_err(db_error)?;
    Ok(RecordedEvent {
        key: result.key,
        state: result.state,
        reason: result.reason,
        observed_at: result.now,
        incident_id: event_incident,
        sequence,
        transition,
    })
}

async fn supports_bulk_json(pool: &SqlitePool) -> Result<bool, String> {
    match sqlx::query_scalar::<_, String>(
        "SELECT json_group_array(json_extract(value, '$.key')) FROM json_each('[]')",
    )
    .fetch_one(pool)
    .await
    {
        Ok(_) => Ok(true),
        Err(sqlx::Error::Database(error))
            if error.message().contains("no such table: json_each")
                || error.message().contains("no such module: json_each")
                || error.message().contains("no such function: json_extract")
                || error
                    .message()
                    .contains("no such function: json_group_array") =>
        {
            Ok(false)
        }
        Err(error) => Err(db_error(error)),
    }
}

async fn record_batch_in(
    tx: &mut Transaction<'_, Sqlite>,
    results: &[HealthResult],
) -> Result<(), String> {
    let encoded = serde_json::to_string(results).map_err(|error| error.to_string())?;
    let summary = sqlx::query(
        "WITH incoming AS (
            SELECT DISTINCT json_extract(value, '$.key') AS key FROM json_each(?)
         ) SELECT (SELECT COUNT(*) FROM health_states) AS active_count,
            COUNT(*) FILTER (WHERE state.key IS NULL) AS new_count,
            json_group_array(incoming.key) FILTER (WHERE state.incident_id IS NOT NULL) AS incident_keys
         FROM incoming LEFT JOIN health_states state ON state.key = incoming.key",
    )
    .bind(&encoded)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)?;
    let active: i64 = summary.try_get("active_count").map_err(db_error)?;
    let added: i64 = summary.try_get("new_count").map_err(db_error)?;
    if active.saturating_add(added) > MAX_ACTIVE_KEYS {
        return Err(
            "PackWatch active check limit reached; reset removed checks before adding more".into(),
        );
    }
    // A key with any ineligible entry stays on the sequential path throughout
    // this batch. Fast/slow keys are disjoint, preserving duplicate-key streaks
    // and transition/notification order without reloading every healthy state.
    let mut slow: BTreeSet<String> = results
        .iter()
        .filter(|result| result.state != "healthy")
        .map(|result| result.key.clone())
        .collect();
    let open_keys: String = summary.try_get("incident_keys").map_err(db_error)?;
    slow.extend(
        serde_json::from_str::<Vec<String>>(&open_keys)
            .map_err(|error| format!("invalid PackWatch batch incident keys: {error}"))?,
    );
    let fast: Vec<&HealthResult> = results
        .iter()
        .filter(|result| !slow.contains(&result.key))
        .collect();
    if !fast.is_empty() {
        let fast_json = if fast.len() == results.len() {
            encoded
        } else {
            serde_json::to_string(&fast).map_err(|error| error.to_string())?
        };
        sqlx::query(
            "WITH incoming AS (
                SELECT CAST(key AS INTEGER) AS ordinal, json_extract(value, '$.key') AS key,
                    json_extract(value, '$.reason') AS reason,
                    COALESCE(json_extract(value, '$.sample_at'), json_extract(value, '$.now')) AS observed_at
                FROM json_each(?)
             ), latest AS (
                SELECT key, MAX(ordinal) AS ordinal, COUNT(*) AS successes FROM incoming GROUP BY key
             ) INSERT INTO health_states (key, state, reason, observed_at, consecutive_failures,
                consecutive_recoveries, incident_id)
             SELECT incoming.key, 'healthy', incoming.reason, incoming.observed_at, 0, latest.successes, NULL
             FROM incoming JOIN latest ON incoming.key = latest.key AND incoming.ordinal = latest.ordinal
             WHERE 1
             ON CONFLICT (key) DO UPDATE SET state = 'healthy', reason = excluded.reason,
                observed_at = excluded.observed_at, consecutive_failures = 0,
                consecutive_recoveries = MIN(?, health_states.consecutive_recoveries + excluded.consecutive_recoveries),
                incident_id = NULL",
        )
        .bind(fast_json)
        .bind(i64::from(u32::MAX))
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    }
    let mut events = Vec::with_capacity(results.len());
    for result in results {
        if slow.contains(&result.key) {
            events.push(evaluate_in(tx, &result.observation()).await?);
        } else {
            events.push(RecordedEvent {
                key: &result.key,
                state: &result.state,
                reason: &result.reason,
                observed_at: result.now,
                incident_id: None,
                sequence: None,
                transition: None,
            });
        }
    }
    // Allocate event identities in the original order, including duplicate keys
    // and mixtures of fast results and incident transitions.
    let events_json = serde_json::to_string(&events).map_err(|error| error.to_string())?;
    sqlx::query(
        "INSERT INTO health_events (key, state, reason, observed_at, incident_id, sequence, transition)
         SELECT json_extract(value, '$.key'), json_extract(value, '$.state'),
            json_extract(value, '$.reason'), json_extract(value, '$.observed_at'),
            json_extract(value, '$.incident_id'), json_extract(value, '$.sequence'),
            json_extract(value, '$.transition')
         FROM json_each(?) ORDER BY CAST(key AS INTEGER)",
    )
    .bind(events_json)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

async fn enqueue(
    tx: &mut Transaction<'_, Sqlite>,
    incident_id: i64,
    sequence: i64,
    transition: &str,
    result: &Observation<'_>,
) -> Result<(), String> {
    let pending: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM health_notifications WHERE status = 'pending'")
            .fetch_one(&mut **tx)
            .await
            .map_err(db_error)?;
    let (status, detail) = if !result.notify {
        ("suppressed", "notifications_disabled")
    } else if pending >= MAX_PENDING_NOTIFICATIONS {
        ("failed", "notification_queue_full")
    } else {
        ("pending", "")
    };
    sqlx::query(
        "INSERT INTO health_notifications (incident_id, sequence, key, transition, reason,
            observed_at, status, next_attempt_at, detail) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(incident_id)
    .bind(sequence)
    .bind(result.key)
    .bind(transition)
    .bind(result.reason)
    .bind(result.now)
    .bind(status)
    .bind(result.now)
    .bind(detail)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    sqlx::query(
        "UPDATE health_meta SET notifications_failed = notifications_failed + ?,
            notifications_suppressed = notifications_suppressed + ? WHERE id = 1",
    )
    .bind(i64::from(status == "failed"))
    .bind(i64::from(status == "suppressed"))
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

async fn reset_in(
    tx: &mut Transaction<'_, Sqlite>,
    key: &str,
    now: i64,
    reason: &str,
) -> Result<(), String> {
    if let Some(row) = sqlx::query(
        "SELECT id, transition_sequence FROM health_incidents WHERE key = ? AND state = 'open'",
    )
    .bind(key)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?
    {
        let id: i64 = row.try_get("id").map_err(db_error)?;
        let sequence = row
            .try_get::<i64, _>("transition_sequence")
            .map_err(db_error)?
            .saturating_add(1);
        sqlx::query("UPDATE health_incidents SET state = 'revoked', recovered_at = ?, recovery_reason = ?, transition_sequence = ? WHERE id = ?")
            .bind(now).bind(reason).bind(sequence).bind(id)
            .execute(&mut **tx).await.map_err(db_error)?;
        sqlx::query("INSERT INTO health_events (key, state, reason, observed_at, incident_id, sequence, transition) VALUES (?, 'unknown', ?, ?, ?, ?, 'revoked')")
            .bind(key).bind(reason).bind(now).bind(id).bind(sequence)
            .execute(&mut **tx).await.map_err(db_error)?;
    }
    let suppressed = sqlx::query("UPDATE health_notifications SET status = 'suppressed', detail = ? WHERE key = ? AND status = 'pending'")
        .bind(reason).bind(key).execute(&mut **tx).await.map_err(db_error)?.rows_affected();
    sqlx::query("UPDATE health_meta SET notifications_suppressed = notifications_suppressed + ? WHERE id = 1")
        .bind(suppressed as i64).execute(&mut **tx).await.map_err(db_error)?;
    sqlx::query("DELETE FROM health_states WHERE key = ?")
        .bind(key)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    Ok(())
}

async fn prune(tx: &mut Transaction<'_, Sqlite>, now: i64) -> Result<(), String> {
    let cutoff = now.saturating_sub(HISTORY_SECONDS);
    sqlx::query("DELETE FROM health_events WHERE observed_at < ?")
        .bind(cutoff)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    // AUTOINCREMENT identities bound retained events without sorting/scanning
    // the full retained history on every completed check. Age pruning may
    // leave fewer rows within this window, still within both bounds.
    sqlx::query("DELETE FROM health_events WHERE id <= (SELECT COALESCE(MAX(id), 0) FROM health_events) - ?")
        .bind(MAX_HISTORY_EVENTS).execute(&mut **tx).await.map_err(db_error)?;
    // A closed incident still awaiting delivery is retained until its bounded
    // attempts finish. Open incidents are never subject to history eviction.
    sqlx::query(
        "DELETE FROM health_incidents WHERE state <> 'open'
            AND NOT EXISTS (SELECT 1 FROM health_notifications n WHERE n.incident_id = health_incidents.id AND n.status = 'pending')
            AND (recovered_at < ? OR id <= (
                SELECT COALESCE(MAX(id), 0) FROM health_incidents) - ?)",
    )
    .bind(cutoff).bind(MAX_HISTORY_EVENTS)
    .execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}

fn state_json(row: SqliteRow, now: i64) -> Result<Value, String> {
    let observed_at: i64 = row.try_get("observed_at").map_err(db_error)?;
    Ok(json!({
        "key": row.try_get::<String, _>("key").map_err(db_error)?,
        "state": row.try_get::<String, _>("state").map_err(db_error)?,
        "reason": row.try_get::<String, _>("reason").map_err(db_error)?,
        "observed_at": observed_at,
        "age_seconds": now.saturating_sub(observed_at).max(0),
        "consecutive_failures": row.try_get::<i64, _>("consecutive_failures").map_err(db_error)?,
        "consecutive_recoveries": row.try_get::<i64, _>("consecutive_recoveries").map_err(db_error)?,
        "incident_id": row.try_get::<Option<i64>, _>("incident_id").map_err(db_error)?,
    }))
}

fn incident_json(row: SqliteRow, notifications: Vec<Value>) -> Result<Value, String> {
    Ok(json!({
        "id": row.try_get::<i64, _>("id").map_err(db_error)?,
        "key": row.try_get::<String, _>("key").map_err(db_error)?,
        "opened_at": row.try_get::<i64, _>("opened_at").map_err(db_error)?,
        "opening_reason": row.try_get::<String, _>("opening_reason").map_err(db_error)?,
        "state": row.try_get::<String, _>("state").map_err(db_error)?,
        "recovered_at": row.try_get::<Option<i64>, _>("recovered_at").map_err(db_error)?,
        "recovery_reason": row.try_get::<Option<String>, _>("recovery_reason").map_err(db_error)?,
        "transition_sequence": row.try_get::<i64, _>("transition_sequence").map_err(db_error)?,
        "notifications": notifications,
    }))
}

fn event_json(row: SqliteRow) -> Result<Value, String> {
    Ok(json!({
        "id": row.try_get::<i64, _>("id").map_err(db_error)?,
        "key": row.try_get::<String, _>("key").map_err(db_error)?,
        "incident_id": row.try_get::<Option<i64>, _>("incident_id").map_err(db_error)?,
        "sequence": row.try_get::<Option<i64>, _>("sequence").map_err(db_error)?,
        "transition": row.try_get::<String, _>("transition").map_err(db_error)?,
        "reason": row.try_get::<String, _>("reason").map_err(db_error)?,
        "observed_at": row.try_get::<i64, _>("observed_at").map_err(db_error)?,
    }))
}

fn validate_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.trim() != key {
        return Err("PackWatch key must be nonempty without surrounding whitespace".into());
    }
    validate_text(key, MAX_KEY_BYTES, "key")
}

fn validate_text(value: &str, max: usize, field: &str) -> Result<(), String> {
    if value.len() > max || value.chars().any(char::is_control) {
        return Err(format!(
            "PackWatch {field} is too long or contains control characters"
        ));
    }
    Ok(())
}

fn validate_time(now: i64) -> Result<(), String> {
    if now < 0 {
        return Err("PackWatch observation time must be nonnegative epoch seconds".into());
    }
    Ok(())
}

fn current_time() -> Result<i64, String> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("cannot read PackWatch wall clock: {error}"))?;
    i64::try_from(elapsed.as_secs())
        .map_err(|_| "PackWatch wall clock exceeds its supported range".into())
}

fn db_error(error: sqlx::Error) -> String {
    format!("PackWatch database: {error}")
}

fn prepare_path(path: &Path) -> Result<PathBuf, String> {
    let filename = path
        .file_name()
        .ok_or("PackWatch database path requires a filename")?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    #[cfg(windows)]
    tinytop_link::windows_private::create_directory_all(parent)
        .map_err(|error| format!("cannot create private PackWatch data directory: {error}"))?;
    #[cfg(not(windows))]
    private_files::create_private_dir_all(parent)
        .map_err(|error| format!("cannot create PackWatch data directory: {error}"))?;
    let parent_meta = fs::symlink_metadata(parent)
        .map_err(|error| format!("cannot inspect PackWatch data directory: {error}"))?;
    if !parent_meta.is_dir() {
        return Err("PackWatch data directory must be a directory, not a symlink".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if parent_meta.permissions().mode() & 0o022 != 0 {
            return Err("PackWatch data directory must not be writable by other users".into());
        }
    }
    let path = fs::canonicalize(parent)
        .map_err(|error| format!("cannot resolve PackWatch data directory: {error}"))?
        .join(filename);
    #[cfg(windows)]
    let created = tinytop_link::windows_private::create(&path);
    #[cfg(not(windows))]
    let created = private_files::create_private_file(&path);
    match created {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("cannot create private PackWatch database: {error}")),
    }
    verify_private_file(&path)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let sidecar = PathBuf::from(sidecar);
        match fs::symlink_metadata(&sidecar) {
            Ok(_) => verify_private_file(&sidecar)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("cannot inspect PackWatch SQLite sidecar: {error}")),
        }
    }
    Ok(path)
}

fn verify_private_file(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    tinytop_link::windows_private::verify_file(path)
        .map_err(|error| format!("cannot verify private PackWatch database or sidecar: {error}"))?;
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect PackWatch database file: {error}"))?;
    if !metadata.is_file() {
        return Err("PackWatch database and sidecars must be regular files, not symlinks".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(
                "PackWatch database and sidecars require owner-only permissions (0600)".into(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(private_files::temporary_name());
            #[cfg(windows)]
            tinytop_link::windows_private::create_directory_all(&path)
                .expect("new isolated fixture directory");
            #[cfg(not(windows))]
            private_files::create_private_dir(&path).expect("new isolated fixture directory");
            Self(path)
        }

        pub(super) fn database(&self) -> PathBuf {
            self.0.join("packwatch.sqlite")
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.0) {
                eprintln!(
                    "could not remove PackWatch test fixture {}: {error}",
                    self.0.display()
                );
            }
        }
    }

    pub(super) async fn fixture() -> (TestDirectory, HealthStore) {
        let directory = TestDirectory::new();
        let store = HealthStore::open(&directory.database())
            .await
            .expect("private store");
        (directory, store)
    }

    fn batch_result(key: &str, state: &str, now: i64) -> HealthResult {
        HealthResult {
            expires_at: None,
            key: key.into(),
            state: state.into(),
            reason: format!("result_{now}"),
            now,
            sample_at: None,
            failures: 1,
            recoveries: 2,
            notify: true,
        }
    }

    #[tokio::test]
    async fn expired_queued_successes_cannot_recover_or_notify() {
        for bulk_json in [true, false] {
            let (_dir, mut store) = fixture().await;
            store.bulk_json = bulk_json;
            let key = "local/queue";
            store
                .record(key, "unhealthy", "failed", 100, 1, 2, true)
                .await
                .unwrap();
            let mut queued = batch_result(key, "healthy", 101);
            queued.expires_at = Some(Instant::now());
            store
                .record_batch_if_current(0, &[queued.clone(), queued])
                .await
                .unwrap();
            let row: (String,i64,i64) = sqlx::query_as(
                "SELECT state, consecutive_recoveries, incident_id IS NOT NULL FROM health_states WHERE key='local/queue'"
            ).fetch_one(&store.pool).await.unwrap();
            assert_eq!(row, ("stale".into(), 0, 1));
            let transitions: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM health_events WHERE transition IS NOT NULL",
            )
            .fetch_one(&store.pool)
            .await
            .unwrap();
            assert_eq!(transitions, 1);
            let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM health_notifications")
                .fetch_one(&store.pool)
                .await
                .unwrap();
            assert_eq!(queued, 1);
        }
    }

    #[tokio::test]
    async fn peer_sample_age_survives_queue_and_later_expiry_on_both_write_paths() {
        for bulk_json in [true, false] {
            let (_directory, mut store) = fixture().await;
            store.bulk_json = bulk_json;
            let key = format!("peer/{}/ready", "a".repeat(PEER_ID_BYTES));
            let mut first = batch_result(&key, "healthy", 100);
            first.sample_at = Some(88);
            let mut latest = batch_result(&key, "healthy", 101);
            latest.sample_at = Some(90);
            store
                .record_batch_if_current(0, &[first, latest])
                .await
                .unwrap();
            assert_eq!(
                store.status().await.unwrap()["states"][0]["observed_at"],
                90
            );
            let mut queued = batch_result(&key, "healthy", 111);
            queued.sample_at = Some(90);
            queued.expires_at = Some(Instant::now());
            store.record_batch_if_current(0, &[queued]).await.unwrap();
            let status = store.status().await.unwrap();
            assert_eq!(status["states"][0]["state"], "stale");
            assert_eq!(status["states"][0]["observed_at"], 90);
            assert_eq!(
                status["states"][0]["age_seconds"],
                status["as_of"].as_i64().unwrap() - 90
            );
            store
                .record_batch_if_current(0, &[batch_result(&key, "stale", 120)])
                .await
                .unwrap();
            store
                .record_if_current(0, &key, "stale", "still_expired", 125, 1, 2, true)
                .await
                .unwrap();
            let row = sqlx::query("SELECT * FROM health_states WHERE key = ?")
                .bind(&key)
                .fetch_one(&store.pool)
                .await
                .unwrap();
            let state = state_json(row, 130).unwrap();
            assert_eq!(state["observed_at"], 90);
            assert_eq!(state["age_seconds"], 40);
            let event_times: Vec<i64> =
                sqlx::query_scalar("SELECT observed_at FROM health_events ORDER BY id")
                    .fetch_all(&store.pool)
                    .await
                    .unwrap();
            assert_eq!(event_times, vec![100, 101, 111, 120, 125]);
            store.pool.close().await;
        }
    }

    #[tokio::test]
    async fn sample_time_only_changes_state_age_and_never_transition_history_or_delivery_time() {
        for bulk_json in [true, false] {
            let (_directory, mut store) = fixture().await;
            store.bulk_json = bulk_json;
            let now = HISTORY_SECONDS + 100;
            let mut failed = batch_result("local/ready", "unhealthy", now);
            failed.sample_at = Some(0);
            failed.recoveries = 1;
            let mut recovered = batch_result("local/ready", "healthy", now + 1);
            recovered.sample_at = Some(1);
            recovered.recoveries = 1;
            store
                .record_batch_if_current(0, &[failed, recovered])
                .await
                .unwrap();
            let status = store.status().await.unwrap();
            assert_eq!(status["states"][0]["observed_at"], 1);
            assert_eq!(status["incidents"][0]["opened_at"], now);
            assert_eq!(status["incidents"][0]["recovered_at"], now + 1);
            let event_times: Vec<i64> =
                sqlx::query_scalar("SELECT observed_at FROM health_events ORDER BY id")
                    .fetch_all(&store.pool)
                    .await
                    .unwrap();
            assert_eq!(event_times, vec![now, now + 1]);
            let notice_times: Vec<(i64, i64)> = sqlx::query_as(
                "SELECT observed_at, next_attempt_at FROM health_notifications ORDER BY sequence",
            )
            .fetch_all(&store.pool)
            .await
            .unwrap();
            assert_eq!(notice_times, vec![(now, now), (now + 1, now + 1)]);
            let mut invalid = batch_result("local/invalid", "healthy", now + 2);
            invalid.sample_at = Some(-1);
            assert!(store.record_batch_if_current(0, &[invalid]).await.is_err());
            assert_eq!(
                store.status().await.unwrap()["states"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
            store.pool.close().await;
        }
    }

    #[tokio::test]
    async fn local_incidents_keep_latest_transition_and_exclude_peer_evidence() {
        let (_directory, store) = fixture().await;
        for key in ["local/web", "peer/site/web", "local/unpaged"] {
            store
                .record(key, "unhealthy", "test", 100, 1, 1, key != "local/unpaged")
                .await
                .unwrap();
        }
        let open = store.local_incidents().await.unwrap();
        assert_eq!(open.len(), 2);
        assert_eq!(open["local/unpaged"].delivery, "suppressed");
        assert_eq!(open["local/web"].delivery, "pending");
        store
            .record("local/web", "healthy", "test", 101, 1, 1, true)
            .await
            .unwrap();
        let closed = store.local_incidents().await.unwrap();
        assert_eq!(closed["local/web"].sequence, 2);
        assert_eq!(closed["local/web"].state, "recovered");
        store
            .record("local/web", "unhealthy", "test", 102, 1, 1, true)
            .await
            .unwrap();
        let reopened = store.local_incidents().await.unwrap();
        assert_eq!(reopened["local/web"].state, "open");
        assert!(reopened["local/web"].id > open["local/web"].id);
        store
            .reset("local/web", 103, "check_changed")
            .await
            .unwrap();
        assert!(
            !store
                .local_incidents()
                .await
                .unwrap()
                .contains_key("local/web")
        );
    }

    #[tokio::test]
    async fn incident_status_reports_ordered_delivery_attempts_without_private_details() {
        let (_directory, store) = fixture().await;
        store
            .record("local/ready", "unhealthy", "failed", 100, 1, 1, true)
            .await
            .unwrap();
        store
            .record("local/ready", "healthy", "ok", 101, 1, 1, true)
            .await
            .unwrap();
        let opening = store
            .test_pending_notifications(102, 1)
            .await
            .unwrap()
            .remove(0);
        store
            .test_finish_notification(opening.id, 1, false, 102, "private_delivery_detail")
            .await
            .unwrap();
        let retry = store
            .test_pending_notifications(107, 1)
            .await
            .unwrap()
            .remove(0);
        store
            .test_finish_notification(retry.id, 2, true, 108, "private_delivery_detail")
            .await
            .unwrap();
        let recovery = store
            .test_pending_notifications(109, 1)
            .await
            .unwrap()
            .remove(0);
        store
            .test_finish_notification(recovery.id, 1, false, 109, "private_delivery_detail")
            .await
            .unwrap();
        let status = store.status().await.unwrap();
        assert_eq!(
            status["incidents"][0]["notifications"],
            json!([
                {"sequence":1,"transition":"opened","attempts":2,"status":"delivered"},
                {"sequence":2,"transition":"recovered","attempts":1,"status":"pending"}
            ])
        );
        assert!(!status.to_string().contains("private_delivery_detail"));
        for (now, attempt) in [(114, 2), (124, 3), (144, 4), (184, 5)] {
            let notification = store
                .test_pending_notifications(now, 1)
                .await
                .unwrap()
                .remove(0);
            assert_eq!(notification.id, recovery.id);
            store
                .test_finish_notification(
                    notification.id,
                    attempt,
                    false,
                    now,
                    "private_delivery_detail",
                )
                .await
                .unwrap();
        }
        let status = store.status().await.unwrap();
        assert_eq!(
            status["incidents"][0]["notifications"][1],
            json!({
                "sequence":2,"transition":"recovered","attempts":5,"status":"failed"
            })
        );
        store
            .record("local/quiet", "unhealthy", "failed", 200, 1, 1, false)
            .await
            .unwrap();
        store
            .record("local/quiet", "healthy", "ok", 201, 1, 1, false)
            .await
            .unwrap();
        assert_eq!(
            store.status().await.unwrap()["incidents"][0]["notifications"],
            json!([
                {"sequence":1,"transition":"opened","attempts":0,"status":"suppressed"},
                {"sequence":2,"transition":"recovered","attempts":0,"status":"suppressed"}
            ])
        );
        store.pool.close().await;
    }

    #[tokio::test]
    async fn notification_status_is_limited_to_the_retained_incident_set() {
        let (_directory, store) = fixture().await;
        store
            .record("local/old-closed", "unhealthy", "failed", 100, 1, 1, false)
            .await
            .unwrap();
        store
            .record("local/old-closed", "healthy", "ok", 101, 1, 1, false)
            .await
            .unwrap();
        store
            .record("local/open", "unhealthy", "failed", 102, 1, 1, true)
            .await
            .unwrap();
        sqlx::query(
            "WITH RECURSIVE incidents(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM incidents WHERE n < ?)
             INSERT INTO health_incidents (key, opened_at, opening_reason, state, recovered_at, recovery_reason, transition_sequence)
             SELECT 'local/retained-' || n, 103, 'failed', 'recovered', 104, 'ok', 2 FROM incidents",
        )
        .bind(MAX_RECENT_CLOSED_INCIDENTS + 1).execute(&store.pool).await.unwrap();
        sqlx::query(
            "INSERT INTO health_notifications (incident_id, sequence, key, transition, reason,
                observed_at, status, attempts, next_attempt_at, detail)
             SELECT id, 1, key, 'opened', 'failed', 103, 'delivered', 1, 103, 'private_delivery_detail'
             FROM health_incidents WHERE key LIKE 'local/retained-%'",
        )
        .execute(&store.pool).await.unwrap();
        let status = store.status().await.unwrap();
        let incidents = status["incidents"].as_array().unwrap();
        assert_eq!(incidents.len() as i64, MAX_RECENT_CLOSED_INCIDENTS + 1);
        assert!(
            !incidents
                .iter()
                .any(|incident| incident["key"] == "local/old-closed"
                    || incident["key"] == "local/retained-1")
        );
        for incident in incidents {
            let expected = if incident["key"] == "local/open" {
                json!([{"sequence":1,"transition":"opened","attempts":0,"status":"pending"}])
            } else {
                json!([{"sequence":1,"transition":"opened","attempts":1,"status":"delivered"}])
            };
            assert_eq!(incident["notifications"], expected);
        }
        assert!(!status.to_string().contains("private_delivery_detail"));
        store.pool.close().await;
    }

    async fn evaluation_snapshot(store: &HealthStore) -> Value {
        let mut snapshot = store.status().await.unwrap();
        let fields = snapshot.as_object_mut().unwrap();
        fields.remove("as_of");
        fields.remove("observer_id");
        // Compare stored timestamps, excluding the age computed at read time.
        for row in fields.get_mut("states").unwrap().as_array_mut().unwrap() {
            row.as_object_mut().unwrap().remove("age_seconds");
        }
        let events = sqlx::query_scalar::<_, String>(
            "SELECT json_group_array(json_object('id',id,'key',key,'state',state,'reason',reason,
                'observed_at',observed_at,'incident_id',incident_id,'sequence',sequence,'transition',transition))
             FROM (SELECT * FROM health_events ORDER BY id)",
        )
        .fetch_one(&store.pool).await.unwrap();
        let notices = sqlx::query_scalar::<_, String>(
            "SELECT json_group_array(json_object('id',id,'incident_id',incident_id,'sequence',sequence,
                'key',key,'transition',transition,'reason',reason,'observed_at',observed_at,
                'status',status,'attempts',attempts,'next_attempt_at',next_attempt_at,'detail',detail))
             FROM (SELECT * FROM health_notifications ORDER BY id)",
        )
        .fetch_one(&store.pool).await.unwrap();
        fields.insert("events".into(), serde_json::from_str(&events).unwrap());
        fields.insert("outbox".into(), serde_json::from_str(&notices).unwrap());
        snapshot
    }

    #[tokio::test]
    async fn batches_match_sequential_results_with_duplicates_incidents_and_counter_saturation() {
        for bulk_json in [true, false] {
            let (_sequential_dir, sequential) = fixture().await;
            let (_batch_dir, mut batch) = fixture().await;
            assert!(
                batch.bulk_json,
                "bundled SQLite supports the optimized path"
            );
            batch.bulk_json = bulk_json;
            for store in [&sequential, &batch] {
                store
                    .record("local/a", "unhealthy", "partial_failure", 99, 3, 2, true)
                    .await
                    .unwrap();
                store
                    .record("local/b", "healthy", "healthy", 99, 3, 2, true)
                    .await
                    .unwrap();
                store
                    .record("local/c", "unhealthy", "open", 99, 1, 2, true)
                    .await
                    .unwrap();
                sqlx::query(
                    "UPDATE health_states SET consecutive_recoveries = ? WHERE key = 'local/b'",
                )
                .bind(i64::from(u32::MAX) - 1)
                .execute(&store.pool)
                .await
                .unwrap();
            }
            let results = vec![
                batch_result("local/b", "healthy", 100),
                batch_result("local/a", "healthy", 100),
                batch_result("local/c", "healthy", 100),
                batch_result("local/d", "healthy", 100),
                batch_result("local/b", "healthy", 101),
                batch_result("local/a", "healthy", 101),
                batch_result("local/c", "unhealthy", 101),
                batch_result("local/e", "unhealthy", 101),
                batch_result("local/e", "healthy", 102),
                batch_result("local/c", "healthy", 102),
                batch_result("local/c", "healthy", 103),
                batch_result("local/e", "healthy", 103),
                batch_result("local/f", "unknown", 103),
                batch_result("local/f", "healthy", 104),
                batch_result("local/d", "healthy", 104),
            ];
            for result in &results {
                sequential
                    .record_if_current(
                        0,
                        &result.key,
                        &result.state,
                        &result.reason,
                        result.now,
                        result.failures,
                        result.recoveries,
                        result.notify,
                    )
                    .await
                    .unwrap();
            }
            batch.record_batch_if_current(0, &results).await.unwrap();
            assert_eq!(
                evaluation_snapshot(&batch).await,
                evaluation_snapshot(&sequential).await
            );
            sequential.pool.close().await;
            batch.pool.close().await;
        }
    }

    #[tokio::test]
    async fn batch_failures_roll_back_healthy_states_events_incidents_and_outbox() {
        for bulk_json in [true, false] {
            let (_directory, mut store) = fixture().await;
            store.bulk_json = bulk_json;
            store
                .record("local/baseline", "healthy", "baseline", 99, 1, 1, false)
                .await
                .unwrap();
            let baseline = evaluation_snapshot(&store).await;
            sqlx::raw_sql("CREATE TRIGGER reject_batch_event BEFORE INSERT ON health_events
                WHEN NEW.reason = 'write_failure' BEGIN SELECT RAISE(ABORT, 'injected_batch_event_failure'); END;")
                .execute(&store.pool).await.unwrap();
            let mut results = vec![
                batch_result("local/new", "healthy", 100),
                batch_result("local/baseline", "healthy", 101),
            ];
            results[1].reason = "write_failure".into();
            assert!(
                store
                    .record_batch_if_current(0, &results)
                    .await
                    .unwrap_err()
                    .contains("injected_batch_event_failure")
            );
            assert_eq!(evaluation_snapshot(&store).await, baseline);
            sqlx::raw_sql("DROP TRIGGER reject_batch_event;
                CREATE TRIGGER reject_batch_notice BEFORE INSERT ON health_notifications
                WHEN NEW.reason = 'write_failure' BEGIN SELECT RAISE(ABORT, 'injected_batch_notice_failure'); END;")
                .execute(&store.pool).await.unwrap();
            results = vec![
                batch_result("local/new", "healthy", 100),
                batch_result("local/fail-first", "unhealthy", 100),
                batch_result("local/fail-second", "unhealthy", 101),
            ];
            results[2].reason = "write_failure".into();
            assert!(
                store
                    .record_batch_if_current(0, &results)
                    .await
                    .unwrap_err()
                    .contains("injected_batch_notice_failure")
            );
            assert_eq!(evaluation_snapshot(&store).await, baseline);
            store.pool.close().await;
        }
    }

    #[tokio::test]
    async fn batches_validate_every_result_bound_and_revision_before_commit() {
        let (_directory, store) = fixture().await;
        let baseline = evaluation_snapshot(&store).await;
        let mut invalid = vec![
            batch_result("local/a", "healthy", 100),
            batch_result("local/b", "healthy", 101),
        ];
        invalid[1].state = "invalid".into();
        assert!(store.record_batch_if_current(0, &invalid).await.is_err());
        let oversized = vec![batch_result("local/a", "healthy", 100); MAX_BATCH_RESULTS + 1];
        assert!(
            store
                .record_batch_if_current(0, &oversized)
                .await
                .unwrap_err()
                .contains("batch exceeds")
        );
        assert_eq!(evaluation_snapshot(&store).await, baseline);
        store.record_batch_if_current(0, &[]).await.unwrap();
        assert_eq!(evaluation_snapshot(&store).await, baseline);
        store
            .compare_exchange_reset(0, &json!({"profile":"combined"}), &[], 102)
            .await
            .unwrap();
        let updated = evaluation_snapshot(&store).await;
        assert!(
            store
                .record_batch_if_current(0, &[batch_result("local/a", "healthy", 103)])
                .await
                .unwrap_err()
                .contains("revision conflict")
        );
        assert!(
            store
                .record_batch_if_current(0, &[])
                .await
                .unwrap_err()
                .contains("revision conflict")
        );
        assert_eq!(evaluation_snapshot(&store).await, updated);
        store.pool.close().await;
    }

    #[tokio::test]
    async fn batch_key_limit_counts_distinct_new_keys_and_rejects_overflow_atomically() {
        let (_directory, store) = fixture().await;
        sqlx::query("WITH RECURSIVE slots(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM slots WHERE n < ?)
            INSERT INTO health_states (key, state, reason, observed_at, consecutive_failures, consecutive_recoveries)
            SELECT 'local/slot-' || n, 'unknown', 'fixture', 99, 0, 0 FROM slots")
            .bind(MAX_ACTIVE_KEYS - 1).execute(&store.pool).await.unwrap();
        let too_many = [
            batch_result("local/new-a", "healthy", 100),
            batch_result("local/new-b", "healthy", 100),
        ];
        assert!(
            store
                .record_batch_if_current(0, &too_many)
                .await
                .unwrap_err()
                .contains("active check limit")
        );
        let absent: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM health_states WHERE key IN ('local/new-a','local/new-b')",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(absent, 0);
        let duplicates = [
            batch_result("local/new-a", "healthy", 100),
            batch_result("local/new-a", "healthy", 101),
        ];
        store.record_batch_if_current(0, &duplicates).await.unwrap();
        let successes: i64 = sqlx::query_scalar(
            "SELECT consecutive_recoveries FROM health_states WHERE key = 'local/new-a'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(successes, 2);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM health_states")
                .fetch_one(&store.pool)
                .await
                .unwrap(),
            MAX_ACTIVE_KEYS
        );
        store.pool.close().await;
    }

    #[tokio::test]
    async fn batch_pruning_keeps_hard_event_bounds_and_preserves_open_incidents() {
        let (_directory, store) = fixture().await;
        store
            .record("local/open", "unhealthy", "failed", 99, 1, 1, false)
            .await
            .unwrap();
        sqlx::query(
            "WITH RECURSIVE events(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM events WHERE n < ?)
            INSERT INTO health_events (key, state, reason, observed_at)
            SELECT 'local/fixture', 'healthy', 'fixture', 100 FROM events",
        )
        .bind(MAX_HISTORY_EVENTS - 2)
        .execute(&store.pool)
        .await
        .unwrap();
        let full = vec![batch_result("local/ready", "healthy", 101); MAX_BATCH_RESULTS];
        store.record_batch_if_current(0, &full).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM health_events")
                .fetch_one(&store.pool)
                .await
                .unwrap(),
            MAX_HISTORY_EVENTS
        );
        let future = [
            batch_result("local/ready", "healthy", 102 + HISTORY_SECONDS),
            batch_result("local/ready", "healthy", 103 + HISTORY_SECONDS),
        ];
        store.record_batch_if_current(0, &future).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM health_events")
                .fetch_one(&store.pool)
                .await
                .unwrap(),
            2
        );
        assert_eq!(
            store.status().await.unwrap()["incidents"][0]["state"],
            "open"
        );
        store.pool.close().await;
    }

    #[tokio::test]
    async fn status_readers_need_a_new_pulse_after_stall() {
        let (_dir, store) = fixture().await;
        store.begin_session(100).await.unwrap();
        let ticket = store.request_pulse().await.unwrap().unwrap();
        let other = store.request_pulse().await.unwrap().unwrap();
        assert!(!store.pulse_confirmed(ticket).await.unwrap());
        store.answer_pulse().await.unwrap();
        assert!(store.pulse_confirmed(ticket).await.unwrap());
        assert!(store.pulse_confirmed(other).await.unwrap());
        let fresh = store.request_pulse().await.unwrap().unwrap();
        assert!(!store.pulse_confirmed(fresh).await.unwrap());
    }

    fn test_instant(seconds: i64) -> Instant {
        static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *ORIGIN.get_or_init(Instant::now) + Duration::from_secs(seconds.try_into().unwrap())
    }

    impl HealthStore {
        async fn test_pending_notifications(
            &self,
            now: i64,
            limit: u32,
        ) -> Result<Vec<PendingNotification>, String> {
            self.pending_notifications_at(now, limit, test_instant(now))
                .await
        }

        async fn test_finish_notification(
            &self,
            id: i64,
            attempt: u32,
            delivered: bool,
            now: i64,
            detail: &str,
        ) -> Result<(), String> {
            self.finish_notification_at(id, attempt, delivered, now, detail, test_instant(now))
                .await
        }
    }

    async fn sample(store: &HealthStore, state: &str, now: i64) {
        store
            .record("local/ready", state, "probe_result", now, 3, 2, true)
            .await
            .expect("record completed probe");
    }

    #[tokio::test]
    async fn thresholds_flapping_and_unknown_results_preserve_incident_truth() {
        let (_directory, store) = fixture().await;
        sample(&store, "unhealthy", 100).await;
        sample(&store, "unhealthy", 101).await;
        sample(&store, "unknown", 102).await;
        sample(&store, "unhealthy", 103).await;
        assert!(
            store.status().await.unwrap()["incidents"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        sample(&store, "unhealthy", 104).await;
        sample(&store, "unhealthy", 105).await;
        sample(&store, "unhealthy", 106).await;
        sample(&store, "healthy", 107).await;
        sample(&store, "stale", 108).await;
        sample(&store, "healthy", 109).await;
        assert_eq!(
            store.status().await.unwrap()["incidents"][0]["state"],
            "open"
        );
        sample(&store, "healthy", 110).await;
        let status = store.status().await.unwrap();
        assert_eq!(status["incidents"].as_array().unwrap().len(), 1);
        assert_eq!(status["incidents"][0]["state"], "recovered");
        assert_eq!(status["incidents"][0]["opened_at"], 105);
        assert_eq!(status["transitions"].as_array().unwrap().len(), 2);
        assert_eq!(status["notifications"]["pending"], 2);
        store.pool.close().await;
    }

    #[tokio::test]
    async fn readers_do_not_reset_streaks_and_runner_restart_requires_fresh_recovery() {
        let (directory, store) = fixture().await;
        sample(&store, "unhealthy", 100).await;
        sample(&store, "unhealthy", 101).await;
        let reader = HealthStore::open(&directory.database()).await.unwrap();
        assert_eq!(
            reader.status().await.unwrap()["states"][0]["consecutive_failures"],
            2
        );
        sample(&store, "unhealthy", 102).await;
        sample(&store, "healthy", 103).await;
        let observer = reader.status().await.unwrap()["observer_id"].clone();
        reader.pool.close().await;
        store.pool.close().await;
        let restarted = HealthStore::open(&directory.database()).await.unwrap();
        assert_eq!(
            restarted.status().await.unwrap()["states"][0]["state"],
            "healthy"
        );
        restarted.begin_session(104).await.unwrap();
        let status = restarted.status().await.unwrap();
        assert_eq!(status["states"][0]["state"], "stale");
        assert_eq!(status["states"][0]["observed_at"], 103);
        assert_eq!(status["observer_id"], observer);
        sample(&restarted, "healthy", 105).await;
        assert_eq!(
            restarted.status().await.unwrap()["incidents"][0]["state"],
            "open"
        );
        sample(&restarted, "healthy", 106).await;
        assert_eq!(
            restarted.status().await.unwrap()["incidents"][0]["state"],
            "recovered"
        );
        restarted.pool.close().await;
    }

    #[tokio::test]
    async fn config_reset_is_atomic_and_old_probe_revisions_cannot_recreate_evidence() {
        let (_directory, store) = fixture().await;
        assert_eq!(store.config().await.unwrap(), (0, json!({})));
        store
            .record_if_current(0, "local/ready", "unhealthy", "failed", 100, 1, 2, true)
            .await
            .unwrap();
        assert_eq!(
            store
                .compare_exchange_reset(
                    0,
                    &json!({"profile":"combined"}),
                    &["local/ready".into()],
                    101
                )
                .await
                .unwrap(),
            1
        );
        let status = store.status().await.unwrap();
        assert!(status["states"].as_array().unwrap().is_empty());
        assert_eq!(status["incidents"][0]["state"], "revoked");
        assert_eq!(status["notifications"]["pending"], 0);
        assert_eq!(status["notifications"]["suppressed"], 1);
        let old = store
            .record_if_current(0, "local/ready", "healthy", "ok", 102, 1, 1, true)
            .await
            .unwrap_err();
        assert!(old.contains("revision conflict"));
        assert!(
            store
                .compare_exchange_config(0, &json!({}))
                .await
                .unwrap_err()
                .contains("revision conflict")
        );
        assert_eq!(
            store.config().await.unwrap(),
            (1, json!({"profile":"combined"}))
        );
        store
            .record_if_current(1, "local/ready", "healthy", "ok", 103, 1, 1, true)
            .await
            .unwrap();
        assert!(store.status().await.unwrap()["states"][0]["incident_id"].is_null());
        store.pool.close().await;
    }

    #[tokio::test]
    async fn failed_writes_roll_back_state_incident_outbox_and_configuration_together() {
        let (_directory, store) = fixture().await;
        sqlx::raw_sql("CREATE TRIGGER reject_notice BEFORE INSERT ON health_notifications BEGIN SELECT RAISE(ABORT, 'injected_write_failure'); END;")
            .execute(&store.pool).await.unwrap();
        assert!(
            store
                .record("local/ready", "unhealthy", "failed", 100, 1, 1, true)
                .await
                .unwrap_err()
                .contains("injected_write_failure")
        );
        let status = store.status().await.unwrap();
        assert!(status["states"].as_array().unwrap().is_empty());
        assert!(status["incidents"].as_array().unwrap().is_empty());
        assert_eq!(status["notifications"]["pending"], 0);
        sqlx::raw_sql("DROP TRIGGER reject_notice;
            CREATE TRIGGER reject_reset BEFORE DELETE ON health_states BEGIN SELECT RAISE(ABORT, 'injected_reset_failure'); END;")
            .execute(&store.pool).await.unwrap();
        store
            .record("local/ready", "unhealthy", "failed", 101, 1, 1, true)
            .await
            .unwrap();
        assert!(
            store
                .compare_exchange_reset(0, &json!({"enabled":true}), &["local/ready".into()], 102)
                .await
                .unwrap_err()
                .contains("injected_reset_failure")
        );
        assert_eq!(store.config().await.unwrap(), (0, json!({})));
        let status = store.status().await.unwrap();
        assert_eq!(status["incidents"][0]["state"], "open");
        assert_eq!(status["states"][0]["state"], "unhealthy");
        assert_eq!(status["notifications"]["pending"], 1);
        store.pool.close().await;
    }

    #[tokio::test]
    async fn independent_connections_compete_on_configuration_revision() {
        let (directory, store) = fixture().await;
        let other = HealthStore::open(&directory.database()).await.unwrap();
        let left_config = json!({"winner":"left"});
        let right_config = json!({"winner":"right"});
        let (left, right) = tokio::join!(
            store.compare_exchange_config(0, &left_config),
            other.compare_exchange_config(0, &right_config),
        );
        assert_ne!(left.is_ok(), right.is_ok());
        assert_eq!(store.config().await.unwrap().0, 1);
        assert!(
            left.err()
                .or_else(|| right.err())
                .unwrap()
                .contains("revision conflict")
        );
        other.pool.close().await;
        store.pool.close().await;
    }

    #[tokio::test]
    async fn outbox_orders_opening_before_recovery_and_reuses_identity_on_retry() {
        let (_directory, store) = fixture().await;
        store
            .record("local/ready", "unhealthy", "failed", 100, 1, 1, true)
            .await
            .unwrap();
        store
            .record("local/ready", "healthy", "ok", 101, 1, 1, true)
            .await
            .unwrap();
        let first = store.test_pending_notifications(102, 100).await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].transition, "opened");
        assert!(
            store
                .test_pending_notifications(102, 100)
                .await
                .unwrap()
                .is_empty()
        );
        store
            .test_finish_notification(
                first[0].id,
                first[0].attempt,
                false,
                102,
                "receiver_unavailable",
            )
            .await
            .unwrap();
        assert!(
            store
                .test_pending_notifications(106, 100)
                .await
                .unwrap()
                .is_empty()
        );
        let retry = store.test_pending_notifications(107, 100).await.unwrap();
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].dedup_key, first[0].dedup_key);
        assert_eq!(retry[0].attempt, 2);
        assert!(
            store
                .test_finish_notification(first[0].id, 1, true, 108, "")
                .await
                .unwrap_err()
                .contains("stale")
        );
        store
            .test_finish_notification(retry[0].id, 2, true, 108, "delivered")
            .await
            .unwrap();
        store
            .test_finish_notification(retry[0].id, 2, true, 108, "delivered")
            .await
            .unwrap();
        let recovery = store.test_pending_notifications(108, 100).await.unwrap();
        assert_eq!(recovery.len(), 1);
        assert_eq!(recovery[0].transition, "recovered");
        assert_eq!(recovery[0].opening_outcome.as_deref(), Some("delivered"));
        assert_ne!(recovery[0].dedup_key, retry[0].dedup_key);
        assert_eq!(
            store.status().await.unwrap()["notifications"]["delivered"],
            1
        );
        store.pool.close().await;
    }

    #[tokio::test]
    async fn restart_and_lost_ack_preserve_delivery_key_and_attempt_bound() {
        let (directory, store) = fixture().await;
        store
            .record("local/ready", "unhealthy", "failed", 100, 1, 1, true)
            .await
            .unwrap();
        store
            .record("local/ready", "healthy", "ok", 101, 1, 1, true)
            .await
            .unwrap();
        let claimed = store
            .test_pending_notifications(102, 1)
            .await
            .unwrap()
            .remove(0);
        store.pool.close().await;
        let restarted = HealthStore::open(&directory.database()).await.unwrap();
        assert!(
            restarted
                .test_pending_notifications(161, 1)
                .await
                .unwrap()
                .is_empty()
        );
        let retry = restarted
            .test_pending_notifications(162, 1)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(retry.dedup_key, claimed.dedup_key);
        assert_eq!(retry.observer_id, claimed.observer_id);
        assert_eq!(retry.attempt, 2);
        // Lost acknowledgements consume leases, including the final attempt.
        for (now, attempt) in [(222, 3), (282, 4), (342, 5)] {
            let next = restarted
                .test_pending_notifications(now, 1)
                .await
                .unwrap()
                .remove(0);
            assert_eq!(next.attempt, attempt);
            assert_eq!(next.dedup_key, claimed.dedup_key);
        }
        let recovery = restarted
            .test_pending_notifications(402, 100)
            .await
            .unwrap();
        assert_eq!(recovery.len(), 1);
        assert_eq!(recovery[0].transition, "recovered");
        assert_eq!(recovery[0].opening_outcome.as_deref(), Some("failed"));
        let status = restarted.status().await.unwrap();
        assert_eq!(status["notifications"]["failed"], 1);
        assert_eq!(status["notifications"]["attempts"], 6);
        restarted.pool.close().await;
    }

    #[tokio::test]
    async fn failed_final_attempt_allows_recovery_with_explicit_opening_outcome() {
        let (_directory, store) = fixture().await;
        store
            .record("local/ready", "unhealthy", "failed", 100, 1, 1, true)
            .await
            .unwrap();
        store
            .record("local/ready", "healthy", "ok", 101, 1, 1, true)
            .await
            .unwrap();
        let mut now = 102;
        for attempt in 1..=MAX_DELIVERY_ATTEMPTS {
            let notification = store
                .test_pending_notifications(now, 1)
                .await
                .unwrap()
                .remove(0);
            assert_eq!(notification.attempt, attempt);
            store
                .test_finish_notification(notification.id, attempt, false, now, "delivery_failed")
                .await
                .unwrap();
            now += FIRST_RETRY_SECONDS * (1_i64 << (attempt - 1));
        }
        let recovery = store
            .test_pending_notifications(now, 1)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(recovery.transition, "recovered");
        assert_eq!(recovery.opening_outcome.as_deref(), Some("failed"));
        store.pool.close().await;
    }

    #[tokio::test]
    async fn retry_backoff_and_leases_follow_monotonic_time_across_wall_corrections() {
        let (_directory, store) = fixture().await;
        store
            .record("local/ready", "unhealthy", "failed", 1_000, 1, 1, true)
            .await
            .unwrap();
        store
            .record("local/ready", "healthy", "ok", 1_001, 1, 1, true)
            .await
            .unwrap();
        let origin = Instant::now();
        let opening = store
            .pending_notifications_at(1_002, 1, origin)
            .await
            .unwrap()
            .remove(0);
        store
            .finish_notification_at(
                opening.id,
                1,
                false,
                1_003,
                "failed",
                origin + Duration::from_secs(1),
            )
            .await
            .unwrap();
        // Wall time rolls back by almost the entire epoch. The five-second
        // retry still becomes due after five actual seconds, without sleeping.
        assert!(
            store
                .pending_notifications_at(1, 10, origin + Duration::from_secs(5))
                .await
                .unwrap()
                .is_empty()
        );
        let retry = store
            .pending_notifications_at(2, 10, origin + Duration::from_secs(6))
            .await
            .unwrap()
            .remove(0);
        assert_eq!(retry.attempt, 2);
        assert_eq!(retry.dedup_key, opening.dedup_key);
        // A forward correction cannot expire an active monotonic lease early.
        assert!(
            store
                .pending_notifications_at(1_000_000, 10, origin + Duration::from_secs(7))
                .await
                .unwrap()
                .is_empty()
        );
        store
            .finish_notification_at(
                retry.id,
                2,
                true,
                3,
                "delivered",
                origin + Duration::from_secs(8),
            )
            .await
            .unwrap();
        let recovery = store
            .pending_notifications_at(4, 10, origin + Duration::from_secs(9))
            .await
            .unwrap()
            .remove(0);
        assert_eq!(recovery.transition, "recovered");
        assert_eq!(recovery.opening_outcome.as_deref(), Some("delivered"));
        // A new notice created after a forward correction has no inherited
        // retry wait, although its wall timestamp exceeds the monotonic epoch.
        store
            .record("local/new", "unhealthy", "failed", 1_000_000, 1, 1, true)
            .await
            .unwrap();
        let fresh = store
            .pending_notifications_at(1_000_001, 10, origin + Duration::from_secs(10))
            .await
            .unwrap();
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].key, "local/new");
        store.pool.close().await;
    }

    #[tokio::test]
    async fn restart_after_wall_rollback_bounds_old_durable_delivery_deadlines() {
        let (directory, store) = fixture().await;
        store
            .record("local/ready", "unhealthy", "failed", 10_000, 1, 1, true)
            .await
            .unwrap();
        let origin = Instant::now();
        let opening = store
            .pending_notifications_at(10_001, 1, origin)
            .await
            .unwrap()
            .remove(0);
        store.pool.close().await;
        let restarted = HealthStore::open(&directory.database()).await.unwrap();
        let restart = origin + Duration::from_secs(10);
        assert!(
            restarted
                .pending_notifications_at(100, 1, restart)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            restarted
                .pending_notifications_at(
                    50,
                    1,
                    restart + Duration::from_secs(MAX_RETRY_SECONDS as u64 - 1)
                )
                .await
                .unwrap()
                .is_empty()
        );
        let retry = restarted
            .pending_notifications_at(
                1,
                1,
                restart + Duration::from_secs(MAX_RETRY_SECONDS as u64),
            )
            .await
            .unwrap()
            .remove(0);
        assert_eq!(retry.dedup_key, opening.dedup_key);
        assert_eq!(retry.attempt, 2);
        restarted.pool.close().await;
    }

    #[tokio::test]
    async fn peer_reconciliation_repairs_revocation_gaps_and_is_idempotent_without_writes() {
        let (directory, store) = fixture().await;
        let removed = "a".repeat(PEER_ID_BYTES);
        let retained = "b".repeat(PEER_ID_BYTES);
        let initial = BTreeMap::from([
            (removed.clone(), "grant-a".into()),
            (retained.clone(), "grant-b".into()),
        ]);
        assert_eq!(store.reconcile_peers(&initial, 100).await.unwrap(), 1);
        let heartbeat = format!("heartbeat/{removed}");
        let check = format!("peer/{removed}/ready");
        let retained_key = format!("peer/{retained}/ready");
        for key in [&heartbeat, &check, &retained_key] {
            store
                .record_if_current(1, key, "unhealthy", "failed", 101, 1, 1, true)
                .await
                .unwrap();
        }
        store
            .record_if_current(1, "local/ready", "unhealthy", "failed", 101, 1, 1, true)
            .await
            .unwrap();
        let claimed = store.test_pending_notifications(102, 100).await.unwrap();
        let old_delivery = claimed
            .iter()
            .find(|notification| notification.key == heartbeat)
            .unwrap()
            .clone();
        // Model a completed sidecar revoke followed by process death before the
        // store update. The restarted process receives only the current map.
        store.pool.close().await;
        let reopened = HealthStore::open(&directory.database()).await.unwrap();
        let current = BTreeMap::from([(retained, "grant-b".into())]);
        assert_eq!(reopened.reconcile_peers(&current, 103).await.unwrap(), 2);
        let status = reopened.status().await.unwrap();
        let keys = status["states"]
            .as_array()
            .unwrap()
            .iter()
            .map(|state| state["key"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(keys, vec!["local/ready", retained_key.as_str()]);
        assert_eq!(
            status["incidents"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|incident| incident["state"] == "revoked")
                .count(),
            2
        );
        assert_eq!(status["notifications"]["suppressed"], 2);
        assert!(
            reopened
                .record_if_current(1, &check, "healthy", "ok", 104, 1, 1, true)
                .await
                .unwrap_err()
                .contains("revision conflict")
        );
        assert!(
            reopened
                .test_finish_notification(old_delivery.id, old_delivery.attempt, true, 104, "")
                .await
                .unwrap_err()
                .contains("no longer pending")
        );
        // Reject every UPDATE to prove unchanged polling does not write, even
        // to the revision/counters metadata. History is untouched as well.
        sqlx::raw_sql("CREATE TRIGGER reject_meta_update BEFORE UPDATE ON health_meta BEGIN SELECT RAISE(ABORT, 'unexpected_write'); END;")
            .execute(&reopened.pool).await.unwrap();
        assert_eq!(reopened.reconcile_peers(&current, 105).await.unwrap(), 2);
        reopened.pool.close().await;
    }

    #[tokio::test]
    async fn peer_grant_rotation_resets_evidence_atomically_and_preserves_config() {
        let (_directory, store) = fixture().await;
        let peer = "c".repeat(PEER_ID_BYTES);
        let key = format!("peer/{peer}/ready");
        let previous = BTreeMap::from([(peer.clone(), "previous-grant".into())]);
        let changed = BTreeMap::from([(peer, "replacement-grant".into())]);
        let config = json!({"profile":"combined"});
        assert_eq!(
            store
                .compare_exchange_reset(0, &config, &[], 100)
                .await
                .unwrap(),
            1
        );
        assert_eq!(store.reconcile_peers(&previous, 101).await.unwrap(), 2);
        store
            .record_if_current(2, &key, "unhealthy", "failed", 102, 1, 1, true)
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TRIGGER reject_trust_reset BEFORE DELETE ON health_states BEGIN SELECT RAISE(ABORT, 'injected_trust_failure'); END;")
            .execute(&store.pool).await.unwrap();
        assert!(
            store
                .reconcile_peers(&changed, 103)
                .await
                .unwrap_err()
                .contains("injected_trust_failure")
        );
        assert_eq!(store.config().await.unwrap(), (2, config.clone()));
        let row = sqlx::query("SELECT revision, peer_grants_json FROM health_meta WHERE id = 1")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(peer_grants(&row).unwrap(), (2, Some(previous)));
        assert_eq!(
            store.status().await.unwrap()["incidents"][0]["state"],
            "open"
        );
        sqlx::query("DROP TRIGGER reject_trust_reset")
            .execute(&store.pool)
            .await
            .unwrap();
        assert_eq!(store.reconcile_peers(&changed, 104).await.unwrap(), 3);
        assert_eq!(store.config().await.unwrap(), (3, config));
        let status = store.status().await.unwrap();
        assert!(status["states"].as_array().unwrap().is_empty());
        assert_eq!(status["incidents"][0]["state"], "revoked");
        assert_eq!(
            status["incidents"][0]["recovery_reason"],
            "peer_trust_changed"
        );
        assert_eq!(status["notifications"]["pending"], 0);
        assert_eq!(store.reconcile_peers(&changed, 105).await.unwrap(), 3);
        store.pool.close().await;
    }

    #[tokio::test]
    async fn version_one_upgrade_invalidates_remote_evidence_with_unknown_trust_baseline() {
        let (directory, store) = fixture().await;
        let peer = "d".repeat(PEER_ID_BYTES);
        store
            .record(
                &format!("peer/{peer}/ready"),
                "unhealthy",
                "failed",
                100,
                1,
                1,
                true,
            )
            .await
            .unwrap();
        // Recreate the exact v1 metadata layout while retaining its incident,
        // outbox and observer identity as migration inputs.
        sqlx::raw_sql(
            "ALTER TABLE health_meta DROP COLUMN peer_grants_json; PRAGMA user_version = 1;",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        let observer = store.status().await.unwrap()["observer_id"].clone();
        store.pool.close().await;
        let upgraded = HealthStore::open(&directory.database()).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("PRAGMA user_version")
                .fetch_one(&upgraded.pool)
                .await
                .unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(
            upgraded
                .reconcile_peers(&BTreeMap::new(), 101)
                .await
                .unwrap(),
            1
        );
        let status = upgraded.status().await.unwrap();
        assert_eq!(status["observer_id"], observer);
        assert!(status["states"].as_array().unwrap().is_empty());
        assert_eq!(status["incidents"][0]["state"], "revoked");
        assert_eq!(status["notifications"]["suppressed"], 1);
        assert_eq!(
            upgraded
                .reconcile_peers(&BTreeMap::new(), 102)
                .await
                .unwrap(),
            1
        );
        upgraded.pool.close().await;
    }

    #[tokio::test]
    async fn notification_overflow_keeps_incidents_and_exposes_failed_deliveries() {
        let (_directory, store) = fixture().await;
        for index in 0..=MAX_PENDING_NOTIFICATIONS {
            store
                .record(
                    &format!("local/check-{index}"),
                    "unhealthy",
                    "failed",
                    100,
                    1,
                    1,
                    true,
                )
                .await
                .unwrap();
        }
        let status = store.status().await.unwrap();
        assert_eq!(status["incidents"].as_array().unwrap().len(), 101);
        assert_eq!(status["notifications"]["pending"], 100);
        assert_eq!(status["notifications"]["failed"], 1);
        assert_eq!(
            store
                .test_pending_notifications(101, u32::MAX)
                .await
                .unwrap()
                .len(),
            100
        );
        store.pool.close().await;
    }

    #[tokio::test]
    async fn reset_revokes_inflight_delivery_and_frees_keys_during_configuration_churn() {
        let (_directory, store) = fixture().await;
        store
            .record("local/ready", "unhealthy", "failed", 100, 1, 1, true)
            .await
            .unwrap();
        let notification = store
            .test_pending_notifications(101, 1)
            .await
            .unwrap()
            .remove(0);
        store
            .reset("local/ready", 102, "check_removed")
            .await
            .unwrap();
        assert!(
            store
                .test_finish_notification(notification.id, notification.attempt, true, 103, "")
                .await
                .unwrap_err()
                .contains("no longer pending")
        );
        assert!(
            store
                .test_pending_notifications(200, 100)
                .await
                .unwrap()
                .is_empty()
        );
        // Fill the remaining active slots directly as fixture setup.
        sqlx::query("WITH RECURSIVE slots(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM slots WHERE n < ?)
            INSERT INTO health_states (key, state, reason, observed_at, consecutive_failures, consecutive_recoveries)
            SELECT 'local/slot-' || n, 'unknown', 'fixture', 103, 0, 0 FROM slots")
            .bind(MAX_ACTIVE_KEYS).execute(&store.pool).await.unwrap();
        assert!(
            store
                .record("local/extra", "healthy", "ok", 104, 1, 1, false)
                .await
                .unwrap_err()
                .contains("limit")
        );
        store.reset("local/slot-1", 105, "removed").await.unwrap();
        store
            .record("local/extra", "healthy", "ok", 106, 1, 1, false)
            .await
            .unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM health_states")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(count, MAX_ACTIVE_KEYS);
        store.pool.close().await;
    }

    #[tokio::test]
    async fn history_has_age_and_count_bounds_while_old_open_incidents_survive() {
        let (_directory, store) = fixture().await;
        store
            .record("local/old", "unhealthy", "failed", 100, 1, 1, false)
            .await
            .unwrap();
        sqlx::query(
            "WITH RECURSIVE events(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM events WHERE n < ?)
            INSERT INTO health_events (key, state, reason, observed_at)
            SELECT 'local/fixture', 'healthy', 'fixture', 101 FROM events",
        )
        .bind(MAX_HISTORY_EVENTS + 5)
        .execute(&store.pool)
        .await
        .unwrap();
        store
            .record("local/new", "healthy", "ok", 102, 1, 1, false)
            .await
            .unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM health_events")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(count, MAX_HISTORY_EVENTS);
        store
            .record(
                "local/new",
                "healthy",
                "ok",
                103 + HISTORY_SECONDS,
                1,
                1,
                false,
            )
            .await
            .unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM health_events")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            store.status().await.unwrap()["incidents"][0]["state"],
            "open"
        );
        store.pool.close().await;
    }

    #[tokio::test]
    async fn independent_stores_have_distinct_dedup_namespaces() {
        let (_left_dir, left) = fixture().await;
        let (_right_dir, right) = fixture().await;
        for store in [&left, &right] {
            store
                .record("local/ready", "unhealthy", "failed", 100, 1, 1, true)
                .await
                .unwrap();
        }
        let left_notification = left
            .test_pending_notifications(101, 1)
            .await
            .unwrap()
            .remove(0);
        let right_notification = right
            .test_pending_notifications(101, 1)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(
            left_notification.incident_id,
            right_notification.incident_id
        );
        assert_ne!(left_notification.dedup_key, right_notification.dedup_key);
        assert_ne!(
            left_notification.observer_id,
            right_notification.observer_id
        );
        left.pool.close().await;
        right.pool.close().await;
    }

    #[tokio::test]
    async fn clock_rollback_does_not_block_evaluation_or_produce_negative_age() {
        let (_directory, store) = fixture().await;
        sample(&store, "unhealthy", 102).await;
        sample(&store, "unhealthy", 101).await;
        sample(&store, "unhealthy", 100).await;
        assert_eq!(
            store.status().await.unwrap()["incidents"][0]["state"],
            "open"
        );
        let future = current_time().unwrap() + HISTORY_SECONDS;
        store
            .record("local/future", "healthy", "ok", future, 1, 1, false)
            .await
            .unwrap();
        let status = store.status().await.unwrap();
        let state = status["states"]
            .as_array()
            .unwrap()
            .iter()
            .find(|state| state["key"] == "local/future")
            .unwrap();
        assert_eq!(state["age_seconds"], 0);
        store.pool.close().await;
    }

    #[tokio::test]
    async fn invalid_inputs_leave_evidence_unchanged() {
        let (_directory, store) = fixture().await;
        for (key, state, reason, now, failures, recoveries) in [
            ("", "healthy", "ok", 100, 1, 1),
            ("local/check", "invented", "ok", 100, 1, 1),
            ("local/check", "healthy", "unsafe\nreason", 100, 1, 1),
            ("local/check", "healthy", "ok", -1, 1, 1),
            ("local/check", "healthy", "ok", 100, 0, 1),
            ("local/check", "healthy", "ok", 100, 1, 0),
        ] {
            assert!(
                store
                    .record(key, state, reason, now, failures, recoveries, true)
                    .await
                    .is_err()
            );
        }
        assert!(store.compare_exchange_config(0, &json!([])).await.is_err());
        assert!(
            store
                .compare_exchange_config(0, &json!({"oversized":"x".repeat(MAX_CONFIG_BYTES)}))
                .await
                .is_err()
        );
        assert!(
            store.status().await.unwrap()["states"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(store.config().await.unwrap().0, 0);
        store.pool.close().await;
    }

    #[tokio::test]
    async fn incompatible_database_is_preserved_and_interrupted_schema_work_rolls_back() {
        let (directory, store) = fixture().await;
        let observer = store.status().await.unwrap()["observer_id"].clone();
        let mut tx = store.write_transaction().await.unwrap();
        sqlx::query("CREATE TABLE interrupted_migration (value TEXT)")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        let tables: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'interrupted_migration'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(tables, 0);
        sqlx::query("PRAGMA user_version = 99")
            .execute(&store.pool)
            .await
            .unwrap();
        store.pool.close().await;
        assert!(
            HealthStore::open(&directory.database())
                .await
                .unwrap_err()
                .contains("unsupported")
        );
        let connection = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(directory.database())
                    .create_if_missing(false),
            )
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("PRAGMA user_version")
                .fetch_one(&connection)
                .await
                .unwrap(),
            99
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT observer_id FROM health_meta WHERE id = 1")
                .fetch_one(&connection)
                .await
                .unwrap(),
            observer.as_str().unwrap()
        );
        connection.close().await;
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_database_and_sqlite_sidecars_keep_owner_only_access() {
        let (directory, store) = fixture().await;
        sample(&store, "healthy", 100).await;
        tinytop_link::windows_private::verify_directory(&directory.0)
            .expect("protected inheritable owner-only directory");
        for suffix in ["", "-wal", "-shm"] {
            let path = directory.0.join(format!("packwatch.sqlite{suffix}"));
            tinytop_link::windows_private::verify_file(&path)
                .unwrap_or_else(|error| panic!("private SQLite file {}: {error}", path.display()));
        }
        let observer = store.status().await.unwrap()["observer_id"].clone();
        store.pool.close().await;
        let reopened = HealthStore::open(&directory.database()).await.unwrap();
        assert_eq!(reopened.status().await.unwrap()["observer_id"], observer);
        reopened.pool.close().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn database_and_sidecars_are_private_and_unsafe_paths_are_rejected() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let (directory, store) = fixture().await;
        sample(&store, "healthy", 100).await;
        for suffix in ["", "-wal", "-shm"] {
            let path = directory.0.join(format!("packwatch.sqlite{suffix}"));
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        store.pool.close().await;
        let alias = directory.0.join("alias.sqlite");
        symlink(directory.database(), &alias).unwrap();
        assert!(
            HealthStore::open(&alias)
                .await
                .unwrap_err()
                .contains("symlink")
        );
        fs::set_permissions(directory.database(), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            HealthStore::open(&directory.database())
                .await
                .unwrap_err()
                .contains("owner-only")
        );
        fs::set_permissions(directory.database(), fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&directory.0, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(
            HealthStore::open(&directory.database())
                .await
                .unwrap_err()
                .contains("writable")
        );
        fs::set_permissions(&directory.0, fs::Permissions::from_mode(0o700)).unwrap();
    }
}
