//! Local-only recovery ledger. The action budget is independent of policy,
//! revision and the bounded display history. Never prune budget records.
use super::{HealthStore, Sqlite, Transaction, Value, db_error, json, validate_key, validate_time};
use sqlx::Row;

const COOLDOWN: i64 = 30 * 60;
const DAY: i64 = 24 * 60 * 60;
const HISTORY: i64 = 1024;
const MAX_SERVICES: i64 = 256;

// Keep ordinary v2 readers and rollback viable. Explicit observation creates both
// tables and a marker atomically. Never recreate a missing ledger on reopen.
async fn installed(tx: &mut Transaction<'_, Sqlite>) -> Result<bool, String> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pragma_table_info('health_meta') WHERE name='recovery_initialized')")
        .fetch_one(&mut **tx).await.map_err(db_error)
}

async fn install(tx: &mut Transaction<'_, Sqlite>) -> Result<(), String> {
    if installed(tx).await? {
        return Ok(());
    }
    sqlx::raw_sql(
        "CREATE TABLE recovery_services (
            unit TEXT PRIMARY KEY,
            grant_id TEXT NOT NULL,
            high_water INTEGER NOT NULL,
            clock_fault INTEGER NOT NULL DEFAULT 0,
            attempt INTEGER UNIQUE,
            phase TEXT NOT NULL DEFAULT 'idle',
            last_attempt_at INTEGER, previous_attempt_at INTEGER,
            policy TEXT, revision INTEGER, service_incident INTEGER, ready_incident INTEGER
        );
        CREATE TABLE recovery_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            unit TEXT NOT NULL REFERENCES recovery_services(unit),
            policy TEXT, revision INTEGER, service_incident INTEGER, ready_incident INTEGER,
            decision TEXT NOT NULL, reason TEXT NOT NULL, attempt INTEGER, at INTEGER NOT NULL
        );
        CREATE INDEX recovery_unit_events ON recovery_events(unit, id);
        ALTER TABLE health_meta ADD COLUMN recovery_initialized INTEGER NOT NULL DEFAULT 1;",
    )
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryReading {
    pub key: String,
    pub state: String,
    pub reason: String,
    pub observed_at: i64,
    pub incident_id: Option<i64>,
    pub consecutive_failures: i64,
    pub consecutive_recoveries: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryEvidence {
    pub observer_id: String,
    pub revision: i64,
    pub service: Option<RecoveryReading>,
    pub ready: Option<RecoveryReading>,
}

pub struct RecoveryRequest<'a> {
    pub unit: &'a str,
    pub policy: &'a str,
    pub revision: i64,
    pub now: i64,
    pub evidence: &'a RecoveryEvidence,
}

fn identifier(value: &str, max: usize) -> Result<(), String> {
    if value.is_empty()
        || value.len() > max
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    {
        return Err("invalid PackWatch recovery identifier".into());
    }
    Ok(())
}

async fn reading(
    tx: &mut Transaction<'_, Sqlite>,
    key: &str,
) -> Result<Option<RecoveryReading>, String> {
    if !key
        .strip_prefix("local/")
        .is_some_and(|id| !id.is_empty() && !id.contains('/'))
    {
        return Err("recovery requires a local check".into());
    }
    validate_key(key)?;
    sqlx::query("SELECT * FROM health_states WHERE key=?")
        .bind(key)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
        .map(|row| {
            Ok(RecoveryReading {
                key: key.to_owned(),
                state: row.try_get("state")?,
                reason: row.try_get("reason")?,
                observed_at: row.try_get("observed_at")?,
                incident_id: row.try_get("incident_id")?,
                consecutive_failures: row.try_get("consecutive_failures")?,
                consecutive_recoveries: row.try_get("consecutive_recoveries")?,
            })
        })
        .transpose()
        .map_err(db_error)
}

async fn snapshot(
    tx: &mut Transaction<'_, Sqlite>,
    service: &str,
    ready: &str,
) -> Result<RecoveryEvidence, String> {
    if service == ready {
        return Err("recovery requires distinct local checks".into());
    }
    let (observer_id, revision) =
        sqlx::query_as("SELECT observer_id,revision FROM health_meta WHERE id=1")
            .fetch_one(&mut **tx)
            .await
            .map_err(db_error)?;
    Ok(RecoveryEvidence {
        observer_id,
        revision,
        service: reading(tx, service).await?,
        ready: reading(tx, ready).await?,
    })
}

// Store at most the latest two reservation times. A third is safe exactly
// when the older of those two is outside the rolling window.
#[derive(Debug)]
struct Budget {
    grant_id: String,
    phase: String,
    clock_fault: bool,
    last: Option<i64>,
    previous: Option<i64>,
    service: Option<i64>,
    ready: Option<i64>,
}

async fn observe_time(
    tx: &mut Transaction<'_, Sqlite>,
    unit: &str,
    now: i64,
) -> Result<Budget, String> {
    identifier(unit, 255)?;
    validate_time(now)?;
    let row = sqlx::query(
        "UPDATE recovery_services SET clock_fault=clock_fault OR high_water>?,high_water=MAX(high_water,?)
         WHERE unit=? RETURNING *")
        .bind(now).bind(now).bind(unit).fetch_one(&mut **tx).await.map_err(db_error)?;
    Ok(Budget {
        grant_id: row.try_get("grant_id").map_err(db_error)?,
        phase: row.try_get("phase").map_err(db_error)?,
        clock_fault: row.try_get("clock_fault").map_err(db_error)?,
        last: row.try_get("last_attempt_at").map_err(db_error)?,
        previous: row.try_get("previous_attempt_at").map_err(db_error)?,
        service: row.try_get("service_incident").map_err(db_error)?,
        ready: row.try_get("ready_incident").map_err(db_error)?,
    })
}

fn clear(phase: &str) -> bool {
    matches!(phase, "idle" | "cancelled" | "verified" | "reconciled")
}

async fn denial(
    tx: &mut Transaction<'_, Sqlite>,
    budget: &Budget,
    req: &RecoveryRequest<'_>,
) -> Result<Option<&'static str>, String> {
    if budget.clock_fault {
        return Ok(Some("clock_rollback"));
    }
    if !clear(&budget.phase) {
        return Ok(Some("reconciliation_required"));
    }
    let (Some(service), Some(ready)) = (&req.evidence.service, &req.evidence.ready) else {
        return Ok(Some("missing_evidence"));
    };
    if req.revision != req.evidence.revision
        || snapshot(tx, &service.key, &ready.key).await? != *req.evidence
    {
        return Ok(Some("changed_evidence"));
    }
    if [service, ready].iter().any(|r| {
        r.state != "unhealthy"
            || r.consecutive_failures < 1
            || r.observed_at > req.now
            || r.incident_id.is_none()
    }) {
        return Ok(Some("ineligible_evidence"));
    }
    // Incident IDs are AUTOINCREMENT in this observer's health store. Older
    // overlapping incidents must also fail closed after a policy change.
    if service.incident_id <= budget.service || ready.incident_id <= budget.ready {
        return Ok(Some("incident_limit"));
    }
    if budget
        .last
        .is_some_and(|at| req.now.saturating_sub(at) < COOLDOWN)
    {
        return Ok(Some("cooldown"));
    }
    if budget
        .previous
        .is_some_and(|at| req.now.saturating_sub(at) < DAY)
    {
        return Ok(Some("daily_limit"));
    }
    Ok(None)
}

async fn finish(mut tx: Transaction<'_, Sqlite>) -> Result<(), String> {
    sqlx::query("DELETE FROM recovery_events WHERE id <= (SELECT id FROM recovery_events ORDER BY id DESC LIMIT 1 OFFSET ?)")
        .bind(HISTORY).execute(&mut *tx).await.map_err(db_error)?;
    tx.commit().await.map_err(db_error)
}

impl HealthStore {
    /// One snapshot, including the local observer identity and config revision.
    pub async fn recovery_evidence(
        &self,
        service_id: &str,
        ready_id: &str,
    ) -> Result<RecoveryEvidence, String> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let evidence = snapshot(
            &mut tx,
            &format!("local/{service_id}"),
            &format!("local/{ready_id}"),
        )
        .await?;
        tx.commit().await.map_err(db_error)?;
        Ok(evidence)
    }

    /// Explicit observe is the sole operation that can initialize a budget.
    /// A fresh grant never clears the previous attempt, clock fault or limits.
    pub async fn recovery_provision(
        &self,
        unit: &str,
        policy: &str,
        now: i64,
    ) -> Result<(), String> {
        identifier(unit, 255)?;
        identifier(policy, 128)?;
        validate_time(now)?;
        let mut tx = self.write_transaction().await?;
        install(&mut tx).await?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recovery_services")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        let updated = sqlx::query("UPDATE recovery_services SET grant_id=? WHERE unit=?")
            .bind(policy)
            .bind(unit)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        if updated.rows_affected() == 0 {
            if count >= MAX_SERVICES {
                return Err("PackWatch recovery service limit reached".into());
            }
            sqlx::query("INSERT INTO recovery_services(unit,grant_id,high_water) VALUES (?,?,?)")
                .bind(unit)
                .bind(policy)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        observe_time(&mut tx, unit, now).await?;
        finish(tx).await
    }

    /// Check the current grant and latched inhibitions before arming. Time
    /// and incident limits are checked again at reservation.
    pub async fn recovery_authorized(&self, unit: &str, policy: &str) -> Result<bool, String> {
        identifier(unit, 255)?;
        identifier(policy, 128)?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        if !installed(&mut tx).await? {
            return Ok(false);
        }
        let phase: Option<String> = sqlx::query_scalar(
            "SELECT phase FROM recovery_services WHERE unit=? AND grant_id=? AND clock_fault=0",
        )
        .bind(unit)
        .bind(policy)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        // A missing audit table must also prevent arming.
        sqlx::query("SELECT id FROM recovery_events LIMIT 1")
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(phase.as_deref().is_some_and(clear))
    }

    /// Only a committed Some(id) permits the caller to advance to started.
    pub async fn recovery_reserve(
        &self,
        request: &RecoveryRequest<'_>,
    ) -> Result<Option<i64>, String> {
        self.decide(request, None).await
    }

    /// Record a short local reason code. Raw manager output and check details
    /// never enter the recovery audit.
    pub async fn recovery_note(
        &self,
        request: &RecoveryRequest<'_>,
        reason: &str,
    ) -> Result<(), String> {
        identifier(reason, 64)?;
        self.decide(request, Some(reason)).await.map(|_| ())
    }

    async fn decide(
        &self,
        req: &RecoveryRequest<'_>,
        note: Option<&str>,
    ) -> Result<Option<i64>, String> {
        identifier(req.policy, 128)?;
        let mut tx = self.write_transaction().await?;
        if !installed(&mut tx).await? {
            return Err("PackWatch recovery requires explicit observation".into());
        }
        let budget = observe_time(&mut tx, req.unit, req.now).await?;
        if budget.grant_id != req.policy {
            return Err("PackWatch recovery grant changed".into());
        }
        if note == Some("clock_uncertain") {
            sqlx::query("UPDATE recovery_services SET clock_fault=1 WHERE unit=?")
                .bind(req.unit)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
        }
        let reason = match note {
            Some(_) if budget.clock_fault => Some("clock_rollback"),
            Some(code) => Some(code),
            None => denial(&mut tx, &budget, req).await?,
        };
        let service = req.evidence.service.as_ref().and_then(|r| r.incident_id);
        let ready = req.evidence.ready.as_ref().and_then(|r| r.incident_id);
        // Coalesce consecutive identical suppressions even when several
        // services alternate. A changed incident or revision starts a new row.
        let event=sqlx::query_scalar::<_,i64>(
            "INSERT INTO recovery_events(unit,policy,revision,service_incident,ready_incident,decision,reason,at)
             SELECT ?1,?2,?3,?4,?5,?6,?7,?8 WHERE ?6='reserved' OR NOT EXISTS (
               SELECT 1 FROM recovery_events WHERE id=(SELECT MAX(id) FROM recovery_events WHERE unit=?1)
               AND policy=?2 AND revision=?3 AND service_incident IS ?4 AND ready_incident IS ?5
               AND decision=?6 AND reason=?7
             ) RETURNING id")
            .bind(req.unit).bind(req.policy).bind(req.revision).bind(service).bind(ready)
            .bind(if reason.is_some() {"suppressed"} else {"reserved"}).bind(reason.unwrap_or("eligible")).bind(req.now)
            .fetch_optional(&mut *tx).await.map_err(db_error)?;
        if reason.is_some() {
            finish(tx).await?;
            return Ok(None);
        }
        let id = event.ok_or("missing recovery reservation")?;
        sqlx::query("UPDATE recovery_events SET attempt=id WHERE id=?")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("UPDATE recovery_services SET attempt=?,phase='reserved',previous_attempt_at=last_attempt_at,
                     last_attempt_at=?,policy=?,revision=?,service_incident=?,ready_incident=? WHERE unit=?")
            .bind(id).bind(req.now).bind(req.policy).bind(req.revision).bind(service).bind(ready).bind(req.unit)
            .execute(&mut *tx).await.map_err(db_error)?;
        finish(tx).await?;
        Ok(Some(id))
    }

    /// Persist the pre-spawn gate, manager result and eventual readiness result
    /// in order. Stale workers cannot complete another worker's reservation.
    pub async fn recovery_outcome(
        &self,
        attempt: i64,
        outcome: &str,
        now: i64,
    ) -> Result<(), String> {
        let mut tx = self.write_transaction().await?;
        let unit: String = sqlx::query_scalar("SELECT unit FROM recovery_services WHERE attempt=?")
            .bind(attempt)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        let budget = observe_time(&mut tx, &unit, now).await?;
        if outcome == "started"
            && !sqlx::query_scalar::<_, bool>(
                "SELECT grant_id=policy FROM recovery_services WHERE attempt=?",
            )
            .bind(attempt)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?
        {
            return Err("PackWatch recovery grant changed before dispatch".into());
        }
        if budget.clock_fault {
            transition(&mut tx, &unit, "uncertain", "clock_rollback", now).await?;
            finish(tx).await?;
            return Err("PackWatch recovery clock rollback requires reconciliation".into());
        }
        if !matches!(
            (budget.phase.as_str(), outcome),
            ("reserved", "started" | "cancelled")
                | ("started", "dispatched" | "cancelled")
                | ("dispatched", "verified")
                | (
                    "reserved" | "started" | "dispatched",
                    "failed" | "timeout" | "uncertain"
                )
        ) {
            return Err("invalid PackWatch recovery transition".into());
        }
        transition(&mut tx, &unit, outcome, outcome, now).await?;
        finish(tx).await
    }

    /// The caller must own the same local edit lock as the dispatcher and
    /// check the manager first. Reconciliation never refunds a reservation.
    pub async fn recovery_reconcile(&self, unit: &str, now: i64) -> Result<(), String> {
        let mut tx = self.write_transaction().await?;
        let budget = observe_time(&mut tx, unit, now).await?;
        if clear(&budget.phase) && !budget.clock_fault {
            return Err("PackWatch recovery has nothing to reconcile".into());
        }
        let changed = sqlx::query(
            "UPDATE recovery_services SET clock_fault=0 WHERE unit=? AND high_water<=?",
        )
        .bind(unit)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if changed.rows_affected() != 1 {
            finish(tx).await?;
            return Err("restore the local clock before reconciling PackWatch recovery".into());
        }
        transition(&mut tx, unit, "reconciled", "operator", now).await?;
        finish(tx).await
    }

    /// For the local CLI only. No policy or action data enters public status.
    pub async fn recovery_status(&self) -> Result<Value, String> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let mut services = Vec::new();
        let mut events = Vec::new();
        if installed(&mut tx).await? {
            for row in sqlx::query("SELECT * FROM recovery_services ORDER BY unit")
                .fetch_all(&mut *tx)
                .await
                .map_err(db_error)?
            {
                let phase: String = row.try_get("phase").map_err(db_error)?;
                let clock_fault: bool = row.try_get("clock_fault").map_err(db_error)?;
                services.push(json!({
                    "unit":row.try_get::<String,_>("unit").map_err(db_error)?,
                    "blocked":clock_fault || !clear(&phase),
                    "clock_fault":clock_fault,
                    "phase":phase,
                    "attempt":row.try_get::<Option<i64>,_>("attempt").map_err(db_error)?,
                    "last_attempt_at":row.try_get::<Option<i64>,_>("last_attempt_at").map_err(db_error)?,
                    "previous_attempt_at":row.try_get::<Option<i64>,_>("previous_attempt_at").map_err(db_error)?,
                    "high_water":row.try_get::<i64,_>("high_water").map_err(db_error)?,
                }));
            }
            for row in sqlx::query("SELECT * FROM recovery_events ORDER BY id DESC LIMIT ?")
                .bind(super::MAX_RECENT_TRANSITIONS)
                .fetch_all(&mut *tx)
                .await
                .map_err(db_error)?
            {
                events.push(json!({
                    "id":row.try_get::<i64,_>("id").map_err(db_error)?,
                    "at":row.try_get::<i64,_>("at").map_err(db_error)?,
                    "unit":row.try_get::<String,_>("unit").map_err(db_error)?,
                    "policy":row.try_get::<Option<String>,_>("policy").map_err(db_error)?,
                    "revision":row.try_get::<Option<i64>,_>("revision").map_err(db_error)?,
                    "service_incident":row.try_get::<Option<i64>,_>("service_incident").map_err(db_error)?,
                    "ready_incident":row.try_get::<Option<i64>,_>("ready_incident").map_err(db_error)?,
                    "decision":row.try_get::<String,_>("decision").map_err(db_error)?,
                    "reason":row.try_get::<String,_>("reason").map_err(db_error)?,
                    "attempt":row.try_get::<Option<i64>,_>("attempt").map_err(db_error)?,
                }));
            }
        }
        tx.commit().await.map_err(db_error)?;
        Ok(json!({"services":services,"events":events}))
    }
}

async fn transition(
    tx: &mut Transaction<'_, Sqlite>,
    unit: &str,
    phase: &str,
    reason: &str,
    now: i64,
) -> Result<(), String> {
    sqlx::query("UPDATE recovery_services SET phase=? WHERE unit=?")
        .bind(phase)
        .bind(unit)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    sqlx::query("INSERT INTO recovery_events(unit,policy,revision,service_incident,ready_incident,decision,reason,attempt,at)
                 SELECT unit,policy,revision,service_incident,ready_incident,phase,?,attempt,? FROM recovery_services WHERE unit=?")
        .bind(reason).bind(now).bind(unit).execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;

    const UNIT: &str = "disposable.service";
    async fn failure(store: &HealthStore, at: i64) -> RecoveryEvidence {
        for key in ["local/service", "local/ready"] {
            store
                .record(key, "healthy", "ok", at - 1, 1, 1, false)
                .await
                .unwrap();
            store
                .record(key, "unhealthy", "private-detail", at, 1, 1, false)
                .await
                .unwrap();
        }
        store.recovery_evidence("service", "ready").await.unwrap()
    }

    fn request(e: &RecoveryEvidence, now: i64) -> RecoveryRequest<'_> {
        RecoveryRequest {
            unit: UNIT,
            policy: "original",
            revision: e.revision,
            now,
            evidence: e,
        }
    }

    #[tokio::test]
    async fn separate_runners_cannot_reserve_twice_or_replay_after_restart() {
        let (directory, store) = fixture().await;
        store
            .recovery_provision(UNIT, "original", 99)
            .await
            .unwrap();
        let other = HealthStore::open(&directory.database()).await.unwrap();
        let evidence = failure(&store, 100).await;
        let req = request(&evidence, 100);
        let (a, b) = tokio::join!(store.recovery_reserve(&req), other.recovery_reserve(&req));
        let ids: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().flatten().collect();
        assert_eq!(ids.len(), 1);
        let id = ids[0];
        store.pool.close().await;
        other.pool.close().await;
        let restarted = HealthStore::open(&directory.database()).await.unwrap();
        let next = failure(&restarted, DAY).await;
        let req = request(&next, DAY);
        assert_eq!(restarted.recovery_reserve(&req).await.unwrap(), None);
        let status = restarted.recovery_status().await.unwrap();
        assert_eq!(status["services"][0]["blocked"], true);
        assert_eq!(status["events"][0]["reason"], "reconciliation_required");
        restarted.recovery_reconcile(UNIT, DAY).await.unwrap();
        let second = restarted.recovery_reserve(&req).await.unwrap().unwrap();
        assert!(
            restarted
                .recovery_outcome(id, "started", DAY)
                .await
                .is_err()
        );
        assert!(
            restarted
                .recovery_outcome(second, "verified", DAY)
                .await
                .is_err()
        );
        for outcome in ["started", "dispatched", "timeout"] {
            restarted
                .recovery_outcome(second, outcome, DAY)
                .await
                .unwrap();
        }
        let next = failure(&restarted, DAY * 3).await;
        assert_eq!(
            restarted
                .recovery_reserve(&request(&next, DAY * 3))
                .await
                .unwrap(),
            None
        );
        assert!(
            restarted
                .recovery_outcome(second, "verified", DAY * 3)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn incident_and_rolling_limits_survive_reconfiguration_and_reopen() {
        let (directory, store) = fixture().await;
        store
            .recovery_provision(UNIT, "original", 99)
            .await
            .unwrap();
        let e = failure(&store, 100).await;
        let first = store
            .recovery_reserve(&request(&e, 100))
            .await
            .unwrap()
            .unwrap();
        for phase in ["started", "dispatched", "verified"] {
            store.recovery_outcome(first, phase, 101).await.unwrap();
        }
        store.compare_exchange_config(0, &json!({})).await.unwrap();
        let e = store.recovery_evidence("service", "ready").await.unwrap();
        store.recovery_provision(UNIT, "new", 102).await.unwrap();
        let mut req = request(&e, 102);
        req.policy = "new";
        assert_eq!(store.recovery_reserve(&req).await.unwrap(), None);
        assert_eq!(
            store.recovery_status().await.unwrap()["events"][0]["reason"],
            "incident_limit"
        );
        let e = failure(&store, 103).await;
        let mut req = request(&e, 100 + COOLDOWN - 1);
        req.policy = "new";
        assert_eq!(store.recovery_reserve(&req).await.unwrap(), None);
        assert_eq!(
            store.recovery_status().await.unwrap()["events"][0]["reason"],
            "cooldown"
        );
        req.now += 1;
        let id = store.recovery_reserve(&req).await.unwrap().unwrap();
        store
            .recovery_outcome(id, "cancelled", req.now)
            .await
            .unwrap();
        store.pool.close().await;
        let reopened = HealthStore::open(&directory.database()).await.unwrap();
        reopened
            .recovery_provision(UNIT, "original", DAY)
            .await
            .unwrap();
        let e = failure(&reopened, DAY).await;
        assert_eq!(
            reopened
                .recovery_reserve(&request(&e, 99 + DAY))
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            reopened.recovery_status().await.unwrap()["events"][0]["reason"],
            "daily_limit"
        );
        assert!(
            reopened
                .recovery_reserve(&request(&e, 100 + DAY))
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn clock_fault_latches_until_reconciled_and_rollback_cannot_start() {
        let (_directory, store) = fixture().await;
        store
            .recovery_provision(UNIT, "original", 99)
            .await
            .unwrap();
        let e = failure(&store, 100).await;
        let id = store
            .recovery_reserve(&request(&e, 100))
            .await
            .unwrap()
            .unwrap();
        assert!(store.recovery_outcome(id, "started", 99).await.is_err());
        assert!(store.recovery_reconcile(UNIT, 99).await.is_err());
        assert!(store.recovery_outcome(id, "started", 101).await.is_err());
        assert_eq!(
            store.recovery_status().await.unwrap()["services"][0]["clock_fault"],
            true
        );
        store.recovery_reconcile(UNIT, 102).await.unwrap();
        assert_eq!(
            store.recovery_reserve(&request(&e, 103)).await.unwrap(),
            None
        );
        store
            .recovery_note(&request(&e, 104), "clock_uncertain")
            .await
            .unwrap();
        let next = failure(&store, DAY).await;
        assert_eq!(
            store.recovery_reserve(&request(&next, DAY)).await.unwrap(),
            None
        );
        store.recovery_reconcile(UNIT, DAY).await.unwrap();
        assert!(
            store
                .recovery_reserve(&request(&next, DAY))
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn changed_evidence_and_broken_audit_cannot_dispatch() {
        let (_directory, store) = fixture().await;
        store
            .recovery_provision(UNIT, "original", 99)
            .await
            .unwrap();
        assert!(
            store
                .recovery_evidence("peer/site/service", "ready")
                .await
                .is_err()
        );
        let e = failure(&store, 100).await;
        let newer = failure(&store, 102).await;
        assert_eq!(
            store.recovery_reserve(&request(&e, 103)).await.unwrap(),
            None
        );
        let req = request(&newer, 104);
        for _ in 0..3 {
            store.recovery_note(&req, "observe_eligible").await.unwrap();
        }
        let status = store.recovery_status().await.unwrap();
        assert_eq!(status["events"].as_array().unwrap().len(), 2);
        assert!(!status.to_string().contains("private-detail"));
        sqlx::raw_sql(
            "CREATE TRIGGER fail_reservation BEFORE UPDATE OF attempt ON recovery_services
                      BEGIN SELECT RAISE(ABORT,'fixture write failure'); END;",
        )
        .execute(&store.pool)
        .await
        .unwrap();
        assert!(store.recovery_reserve(&req).await.is_err());
        assert_eq!(store.recovery_status().await.unwrap(), status);
        sqlx::query("DROP TABLE recovery_events")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store.recovery_reserve(&req).await.is_err());
        assert!(store.recovery_status().await.is_err());
    }

    #[tokio::test]
    async fn decisions_cannot_create_missing_grants_or_restore_stale_ones() {
        let (_directory, store) = fixture().await;
        let e = failure(&store, 100).await;
        let req = request(&e, 100);
        assert!(!store.recovery_authorized(UNIT, "original").await.unwrap());
        assert!(store.recovery_note(&req, "grace").await.is_err());
        assert!(store.recovery_reserve(&req).await.is_err());
        let mut tx = store.pool.begin().await.unwrap();
        assert!(!installed(&mut tx).await.unwrap());
        tx.commit().await.unwrap();
        store
            .recovery_provision(UNIT, "original", 100)
            .await
            .unwrap();
        assert!(store.recovery_authorized(UNIT, "original").await.unwrap());
        sqlx::query("DELETE FROM recovery_services WHERE unit=?")
            .bind(UNIT)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store.recovery_note(&req, "grace").await.is_err());
        assert!(store.recovery_reserve(&req).await.is_err());
        assert!(!store.recovery_authorized(UNIT, "original").await.unwrap());
        store
            .recovery_provision(UNIT, "original", 100)
            .await
            .unwrap();
        let id = store.recovery_reserve(&req).await.unwrap().unwrap();
        assert!(!store.recovery_authorized(UNIT, "original").await.unwrap());
        store
            .recovery_provision(UNIT, "replacement", 100)
            .await
            .unwrap();
        assert!(store.recovery_outcome(id, "started", 100).await.is_err());
        assert!(
            !store
                .recovery_authorized(UNIT, "replacement")
                .await
                .unwrap()
        );
        store.recovery_reconcile(UNIT, 101).await.unwrap();
        assert!(!store.recovery_authorized(UNIT, "original").await.unwrap());
        assert!(store.recovery_note(&req, "clock_uncertain").await.is_err());
        assert!(store.recovery_reserve(&req).await.is_err());
        assert!(
            store
                .recovery_authorized(UNIT, "replacement")
                .await
                .unwrap()
        );
    }
}
