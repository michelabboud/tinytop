//! Local decisions only. The regular scheduler owns all incident transitions.
//! A stopped worker loses its grace period. A stopped dispatch leaves a durable
//! reservation that must be reconciled locally.
use super::super::{Check, Config, lock, probes, runtime::now};
use super::{Policy, check_policy, manager, read};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tinytop_store::packwatch::{HealthStore, RecoveryEvidence, RecoveryReading, RecoveryRequest};
use tokio::time;

const GRACE: Duration = Duration::from_secs(60);
const VERIFY: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_secs(1);

struct Pair<'a> {
    cfg: &'a Config,
    checks: [&'a Check; 2],
}

impl<'a> Pair<'a> {
    fn new(cfg: &'a Config, p: &Policy) -> Result<Self, String> {
        let find = |id: &str| {
            cfg.checks
                .iter()
                .find(|c| c.enabled && c.id == id)
                .ok_or_else(|| "recovery check unavailable".to_string())
        };
        Ok(Self {
            cfg,
            checks: [find(&p.service)?, find(&p.ready)?],
        })
    }

    fn fresh(&self, i: usize, r: &RecoveryReading, at: i64) -> bool {
        let c = self.checks[i];
        r.key.strip_prefix("local/") == Some(c.id.as_str())
            && r.observed_at <= at
            && at.abs_diff(r.observed_at) < self.cfg.local_freshness(&c.id).as_secs()
    }

    fn failures(&self, e: &RecoveryEvidence, at: i64) -> Option<[Sample; 2]> {
        let readings = [e.service.as_ref()?, e.ready.as_ref()?];
        if readings[0].reason != "service_not_running"
            || !matches!(
                readings[1].reason.as_str(),
                "http_unexpected_status" | "http_request_failed" | "http_timeout"
            )
        {
            return None;
        }
        let mut samples = [Sample::default(); 2];
        for (i, r) in readings.into_iter().enumerate() {
            let threshold = self.checks[i].failures.unwrap_or(self.cfg.failures);
            if !self.fresh(i, r, at)
                || r.state != "unhealthy"
                || r.consecutive_failures < i64::from(threshold)
            {
                return None;
            }
            samples[i] = Sample {
                incident: r.incident_id?,
                at: r.observed_at,
                streak: r.consecutive_failures,
            };
        }
        Some(samples)
    }

    async fn reprobe(&self) -> bool {
        let probe = |c: &'a Check| {
            probes::probe(
                c,
                Duration::from_secs(c.timeout.unwrap_or(self.cfg.timeout)),
            )
        };
        let ((service, reason), (ready, _)) =
            tokio::join!(probe(self.checks[0]), probe(self.checks[1]));
        service == "unhealthy" && reason == "service_not_running" && ready == "unhealthy"
    }

    // Count distinct post-dispatch samples only. Never credit an old streak,
    // even when an incident closed while systemctl was still returning.
    fn verified(
        &self,
        e: &RecoveryEvidence,
        after: i64,
        at: i64,
        seen: &mut [(i64, u32); 2],
    ) -> bool {
        for (i, r) in [e.service.as_ref(), e.ready.as_ref()]
            .into_iter()
            .enumerate()
        {
            let Some(r) =
                r.filter(|r| self.fresh(i, r, at) && r.observed_at > after && r.state == "healthy")
            else {
                seen[i] = (0, 0);
                continue;
            };
            if r.observed_at > seen[i].0 {
                seen[i] = (
                    r.observed_at,
                    (seen[i].1 + 1).min(u32::try_from(r.consecutive_recoveries).unwrap_or(0)),
                );
            }
        }
        [e.service.as_ref(), e.ready.as_ref()]
            .into_iter()
            .enumerate()
            .all(|(i, r)| {
                r.is_some_and(|r| {
                    r.incident_id.is_none()
                        && seen[i].0 == r.observed_at
                        && seen[i].1 >= self.checks[i].recoveries.unwrap_or(self.cfg.recoveries)
                })
            })
    }
}

#[derive(Clone, Copy, Default)]
struct Sample {
    incident: i64,
    at: i64,
    streak: i64,
}

struct Grace {
    failed_exit: u64,
    start: Instant,
    wall: i64,
    samples: [Sample; 2],
}

impl Grace {
    fn observe(&mut self, exit: u64, samples: [Sample; 2], wall: i64, instant: Instant) {
        // A rapid external start and failure may never appear as healthy
        // in either probe. Its manager exit still starts a new grace period.
        if self.failed_exit != exit {
            self.failed_exit = exit;
            self.start = instant;
            self.wall = wall;
        }
        self.samples = samples;
    }

    fn elapsed(&self, at: i64, instant: Instant) -> bool {
        let elapsed = instant.saturating_duration_since(self.start);
        elapsed >= GRACE
            && self
                .wall
                .saturating_add(elapsed.as_secs() as i64)
                .abs_diff(at)
                <= 1
    }

    fn continues(&self, next: [Sample; 2], pair: &Pair<'_>) -> bool {
        self.samples
            .iter()
            .zip(next)
            .enumerate()
            .all(|(i, (old, new))| {
                old.incident == new.incident
                    && ((new.at == old.at && new.streak == old.streak)
                        || (new.at > old.at
                            && new.streak > old.streak
                            && new.at.abs_diff(old.at)
                                < pair.cfg.local_freshness(&pair.checks[i].id).as_secs()))
            })
    }
}

async fn failed_exit(p: &Policy) -> Option<u64> {
    manager::inspect(&p.unit, &p.url, &p.observer)
        .await
        .ok()
        .filter(|status| status.identity == p.identity)
        .and_then(|status| status.failed_exit)
}

// On Linux a suspend can advance wall time without advancing Instant.
// Whole-second observation timestamps permit at most one second of rounding.
fn within_window(after: i64, at: i64, elapsed: Duration) -> bool {
    at >= after
        && at.abs_diff(after) <= VERIFY.as_secs()
        && elapsed <= VERIFY
        && at.abs_diff(after).abs_diff(elapsed.as_secs()) <= 1
}

struct Worker {
    dir: PathBuf,
    store: HealthStore,
    rev: i64,
    cfg: Arc<Config>,
}

impl Worker {
    async fn evidence(&self, p: &Policy) -> Result<RecoveryEvidence, String> {
        self.store.recovery_evidence(&p.service, &p.ready).await
    }

    fn current(&self, p: &Policy, e: &RecoveryEvidence) -> bool {
        e.revision == self.rev
            && check_policy(p, self.rev, &self.cfg, &e.observer_id, &self.dir).is_ok()
    }

    fn armed(&self, p: &Policy, e: &RecoveryEvidence) -> bool {
        p.armed
            && self.current(p, e)
            && read(&self.dir).is_ok_and(|policy| policy.as_ref() == Some(p))
    }

    async fn verify(&self, p: &Policy, after: i64) -> Result<&'static str, String> {
        let pair = Pair::new(&self.cfg, p)?;
        let mut seen = [(0, 0); 2];
        let start = Instant::now();
        loop {
            time::sleep(POLL).await;
            let e = self.evidence(p).await?;
            let at = now();
            if !self.current(p, &e) || !within_window(after, at, start.elapsed()) {
                return Ok("uncertain");
            }
            if pair.verified(&e, after, at, &mut seen) {
                let same_manager = manager::inspect(&p.unit, &p.url, &p.observer)
                    .await
                    .is_ok_and(|status| status.identity == p.identity && status.running);
                if !same_manager {
                    return Ok("uncertain");
                }
                let latest = self.evidence(p).await?;
                let at = now();
                if self.current(p, &latest)
                    && within_window(after, at, start.elapsed())
                    && pair.verified(&latest, after, at, &mut seen)
                {
                    return Ok("verified");
                }
            }
        }
    }

    async fn dispatch(&self, p: &Policy, pair: &Pair<'_>, grace: &Grace) -> Result<(), String> {
        let guard = lock(&self.dir, "edit.lock");
        let e = self.evidence(p).await?;
        let Ok(guard) = guard else {
            return self.store.recovery_note(&request(p, &e), "edit_busy").await;
        };
        if !self.armed(p, &e)
            || !grace.elapsed(now(), Instant::now())
            || !pair
                .failures(&e, now())
                .is_some_and(|s| grace.continues(s, pair))
        {
            return self
                .store
                .recovery_note(&request(p, &e), "grant_or_evidence_changed")
                .await;
        }
        let req = request(p, &e);
        let Some(id) = self.store.recovery_reserve(&req).await? else {
            return Ok(());
        };
        self.store.recovery_outcome(id, "started", now()).await?;
        let latest = self.evidence(p).await?;
        if !self.armed(p, &latest)
            || !grace.elapsed(now(), Instant::now())
            || !pair
                .failures(&latest, now())
                .is_some_and(|s| grace.continues(s, pair))
        {
            return self.store.recovery_outcome(id, "cancelled", now()).await;
        }
        let result =
            manager::start(&p.unit, &p.url, &p.observer, &p.identity, grace.failed_exit).await;
        drop(guard);
        let after = now();
        let outcome = if result.is_ok() {
            let deadline = time::Instant::now() + VERIFY;
            self.store.recovery_outcome(id, "dispatched", after).await?;
            time::timeout_at(deadline, self.verify(p, after))
                .await
                .unwrap_or(Ok("timeout"))?
        } else {
            "uncertain"
        };
        self.store.recovery_outcome(id, outcome, now()).await?;
        if outcome != "verified" {
            eprintln!("PackWatch recovery {outcome}. Check the service and reconcile locally.");
        }
        Ok(())
    }

    async fn watch(&self, p: &Policy) -> Result<(), String> {
        let mut grace: Option<Grace> = None;
        let mut previous = "";
        let wall = now();
        let start = Instant::now();
        loop {
            let e = self.evidence(p).await?;
            let at = now();
            if at.abs_diff(wall.saturating_add(start.elapsed().as_secs() as i64)) > 1 {
                self.store
                    .recovery_note(&request(p, &e), "clock_uncertain")
                    .await?;
                return Err("recovery clock changed".into());
            }
            let mut decision = "policy_invalid";
            if self.current(p, &e) {
                let pair = Pair::new(&self.cfg, p)?;
                decision = "local_failure_unconfirmed";
                if let Some(samples) = pair.failures(&e, at) {
                    if !grace.as_ref().is_some_and(|g| g.continues(samples, &pair)) {
                        grace = None;
                    }
                    let exit = match &grace {
                        Some(g) if g.samples[0].at == samples[0].at => Some(g.failed_exit),
                        _ => failed_exit(p).await,
                    };
                    if let Some(exit) = exit {
                        let instant = Instant::now();
                        let wall = now();
                        let g = grace.get_or_insert(Grace {
                            failed_exit: exit,
                            start: instant,
                            wall,
                            samples,
                        });
                        g.observe(exit, samples, wall, instant);
                        decision = "grace";
                        if g.elapsed(now(), Instant::now()) {
                            decision = if !pair.reprobe().await
                                || failed_exit(p).await != Some(g.failed_exit)
                            {
                                "recheck_failed"
                            } else if !p.armed {
                                "observe_eligible"
                            } else {
                                self.dispatch(p, &pair, g).await?;
                                "evaluated"
                            };
                        }
                    } else {
                        decision = "manager_unconfirmed";
                    }
                }
            }
            if decision != "grace" {
                grace = None;
            }
            if decision != previous && decision != "evaluated" {
                self.store.recovery_note(&request(p, &e), decision).await?;
            }
            previous = decision;
            time::sleep(POLL).await;
            if read(&self.dir)?.as_ref() != Some(p) {
                return Ok(());
            }
        }
    }
}

fn request<'a>(p: &'a Policy, e: &'a RecoveryEvidence) -> RecoveryRequest<'a> {
    RecoveryRequest {
        unit: &p.unit,
        policy: &p.id,
        revision: p.revision,
        now: now(),
        evidence: e,
    }
}

pub(crate) async fn run(
    dir: PathBuf,
    store: HealthStore,
    rev: i64,
    cfg: Arc<Config>,
) -> Result<(), String> {
    let worker = Worker {
        dir,
        store,
        rev,
        cfg,
    };
    let mut warned = false;
    let mut inhibited = None;
    loop {
        match read(&worker.dir) {
            Ok(Some(p)) if inhibited.as_ref() == Some(&p.id) => {}
            Ok(Some(p)) => {
                if worker.watch(&p).await.is_err() {
                    // Never retry this grant on an audit error. A concurrent
                    // replacement can also invalidate an in-flight note. Keep
                    // polling for a new grant with a fresh grace period. The
                    // ledger still inhibits any unresolved dispatch.
                    eprintln!(
                        "PackWatch recovery inhibited. Inspect local policy, clock and audit store before restarting monitoring."
                    );
                    inhibited = Some(p.id);
                }
            }
            Ok(None) => {
                warned = false;
            }
            Err(_) if !warned => {
                warned = true;
                eprintln!("PackWatch recovery policy unavailable. Recovery inhibited.");
            }
            Err(_) => {}
        }
        time::sleep(POLL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stale_grant_error_does_not_park_the_replacement_policy() {
        use crate::packwatch::{
            prepare,
            recovery::{off, write_private},
        };
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("private");
        prepare(&dir).unwrap();
        let db = HealthStore::open(&dir.join("packwatch.sqlite"))
            .await
            .unwrap();
        let path = dir.join("recovery.json");
        let mut p = Policy {
            id: "a".repeat(32),
            unit: "demo.service".into(),
            service: "svc".into(),
            ready: "ready".into(),
            revision: 1,
            armed: false,
            identity: String::new(),
            url: String::new(),
            observer: String::new(),
        };
        write_private(&path, &p, true).unwrap();
        // The next grant has committed while the old worker still holds p.
        let next = "b".repeat(32);
        db.recovery_provision(&p.unit, &next, now()).await.unwrap();
        let worker = Worker {
            dir: dir.clone(),
            store: db.clone(),
            rev: 1,
            cfg: Arc::new(config()),
        };
        assert!(worker.watch(&p).await.is_err());
        let runner = tokio::spawn(run(dir.clone(), db.clone(), 1, worker.cfg));
        time::sleep(Duration::from_millis(1500)).await;
        off(&dir).unwrap();
        p.id = next;
        write_private(&path, &p, true).unwrap();
        time::timeout(Duration::from_secs(8), async {
            loop {
                if db.recovery_status().await.unwrap()["events"][0]["policy"] == p.id {
                    break;
                }
                time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
        runner.abort();
        let _ = runner.await;
    }

    fn config() -> Config {
        serde_json::from_value(serde_json::json!({"checks":[
            {"id":"svc","kind":"service","target":"user:demo.service","failures":2},
            {"id":"ready","kind":"http","target":"http://127.0.0.1:9000","interval":3}
        ]}))
        .unwrap()
    }

    fn pair(cfg: &Config) -> Pair<'_> {
        Pair {
            cfg,
            checks: [&cfg.checks[0], &cfg.checks[1]],
        }
    }

    fn evidence() -> RecoveryEvidence {
        let reading = |id: &str, reason: &str, incident: i64| {
            Some(RecoveryReading {
                key: format!("local/{id}"),
                state: "unhealthy".into(),
                reason: reason.into(),
                observed_at: 100,
                incident_id: Some(incident),
                consecutive_failures: incident,
                consecutive_recoveries: 0,
            })
        };
        RecoveryEvidence {
            observer_id: "this-host".into(),
            revision: 1,
            service: reading("svc", "service_not_running", 2),
            ready: reading("ready", "http_request_failed", 3),
        }
    }

    #[test]
    fn require_both_local_incidents_fresh_at_their_individual_thresholds() {
        let cfg = config();
        let pair = pair(&cfg);
        let mut e = evidence();
        assert!(pair.failures(&e, 108).is_some());
        assert!(pair.failures(&e, 109).is_none());
        assert!(pair.failures(&e, 99).is_none());
        e.ready.as_mut().unwrap().consecutive_failures = 2;
        assert!(pair.failures(&e, 100).is_none());
        e.ready.as_mut().unwrap().consecutive_failures = 3;
        e.ready.as_mut().unwrap().key = "peer/other/ready".into();
        assert!(pair.failures(&e, 100).is_none());
        e.ready = evidence().ready;
        e.service.as_mut().unwrap().reason = "service_missing".into();
        assert!(pair.failures(&e, 100).is_none());
        e.service = evidence().service;
        e.service.as_mut().unwrap().incident_id = None;
        assert!(pair.failures(&e, 100).is_none());
    }

    #[test]
    fn grace_requires_monotonic_time_and_unbroken_streaks_in_the_same_incidents() {
        let cfg = config();
        let pair = pair(&cfg);
        let samples = pair.failures(&evidence(), 100).unwrap();
        let start = Instant::now();
        let g = Grace {
            failed_exit: 1,
            start,
            wall: 100,
            samples,
        };
        assert!(!g.elapsed(160, start + Duration::from_secs(59)));
        assert!(!g.elapsed(158, start + Duration::from_secs(60)));
        assert!(!g.elapsed(220, start + Duration::from_secs(60)));
        assert!(g.elapsed(160, start + Duration::from_secs(60)));
        let mut next = samples;
        next[1].at += 3;
        next[1].streak += 1;
        assert!(g.continues(next, &pair));
        next[1].incident += 1;
        assert!(!g.continues(next, &pair));
        next[1].incident -= 1;
        next[1].streak -= 1;
        assert!(!g.continues(next, &pair));
        next[1].streak += 1;
        next[1].at = 109;
        assert!(!g.continues(next, &pair));
    }

    #[test]
    fn second_failed_invocation_cannot_inherit_grace_even_when_no_probe_saw_success() {
        let cfg = config();
        let pair = pair(&cfg);
        let mut samples = pair.failures(&evidence(), 100).unwrap();
        let start = Instant::now();
        let mut g = Grace {
            failed_exit: 1001,
            start,
            wall: 100,
            samples,
        };
        for n in 1..=12 {
            for sample in &mut samples {
                sample.at += 5;
                sample.streak += 1;
            }
            assert!(g.continues(samples, &pair));
            let exit = if n == 12 { 2002 } else { 1001 };
            g.observe(
                exit,
                samples,
                100 + n * 5,
                start + Duration::from_secs((n * 5) as u64),
            );
        }
        assert_eq!(g.failed_exit, 2002);
        assert!(!g.elapsed(160, start + GRACE));
        assert!(!g.elapsed(219, start + Duration::from_secs(119)));
        assert!(g.elapsed(220, start + GRACE * 2));
    }

    #[test]
    fn suspend_rollback_and_late_samples_cannot_certify_recovery() {
        assert!(within_window(100, 220, VERIFY));
        assert!(!within_window(100, 221, VERIFY));
        assert!(!within_window(100, 99, Duration::ZERO));
        assert!(!within_window(100, 160, Duration::from_secs(1)));
        assert!(!within_window(100, 220, VERIFY + Duration::from_millis(1)));
    }

    #[test]
    fn verification_needs_distinct_post_start_successes_and_normal_closure() {
        let cfg = config();
        let pair = pair(&cfg);
        let mut e = evidence();
        let mut seen = [(0, 0); 2];
        for r in [e.service.as_mut().unwrap(), e.ready.as_mut().unwrap()] {
            r.state = "healthy".into();
            r.consecutive_recoveries = 10;
            r.incident_id = None;
        }
        assert!(!pair.verified(&e, 100, 101, &mut seen));
        e.service.as_mut().unwrap().observed_at = 105;
        e.ready.as_mut().unwrap().observed_at = 103;
        assert!(!pair.verified(&e, 100, 105, &mut seen));
        assert!(!pair.verified(&e, 100, 106, &mut seen));
        e.service.as_mut().unwrap().observed_at = 110;
        e.ready.as_mut().unwrap().observed_at = 109;
        e.ready.as_mut().unwrap().incident_id = Some(3);
        assert!(!pair.verified(&e, 100, 110, &mut seen));
        e.ready.as_mut().unwrap().incident_id = None;
        assert!(pair.verified(&e, 100, 110, &mut seen));
        e.ready.as_mut().unwrap().state = "unknown".into();
        assert!(!pair.verified(&e, 100, 110, &mut seen));
    }
}
