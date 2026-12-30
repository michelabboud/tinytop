use super::*;
use mesh::{LocalObservation, LocalSnapshot, ObservationState};
use std::{sync::Arc, time::Instant};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, watch},
    task::JoinSet,
    time::{self, MissedTickBehavior},
};

const PARALLELISM: usize = 4;
const PULSE_POLL: Duration = Duration::from_millis(250);
const CONFIG_POLL: Duration = Duration::from_secs(1);
const WEBHOOK: &str = "TINYTOP_PACKWATCH_WEBHOOK";
const HEADERS: &str = "TINYTOP_PACKWATCH_HEADERS";

pub(super) fn now() -> i64 {
    ::time::OffsetDateTime::now_utc().unix_timestamp()
}
pub(super) fn unix_ms() -> u64 {
    (::time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .try_into()
        .unwrap_or_default()
}
fn boot_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| "cannot create PackWatch session ID")?;
    let id = u128::from_le_bytes(bytes);
    Ok(format!("{id:032x}"))
}
fn timer(period: Duration) -> time::Interval {
    let mut ticker = time::interval(period);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    ticker
}
pub(super) async fn send(data: &Value) -> Result<(), String> {
    let url =
        std::env::var(WEBHOOK).map_err(|_| format!("set {WEBHOOK} in the service environment"))?;
    let parsed = reqwest::Url::parse(&url).map_err(|_| "invalid PackWatch webhook")?;
    if !tinytop_store::alert_settings::is_valid_webhook_url(&url)
        || (parsed.scheme() != "https"
            && !parsed
                .host_str()
                .is_some_and(|h| matches!(h, "127.0.0.1" | "[::1]" | "localhost")))
    {
        return Err("webhook requires HTTPS or loopback HTTP".into());
    }
    let headers = crate::alerts::load_headers(HEADERS, |name| std::env::var(name).ok())?;
    crate::alerts::deliver(&url, &headers, data)
        .await
        .map(|_| ())
        .map_err(|_| "PackWatch webhook delivery failed".into())
}

async fn deliveries(store: HealthStore) -> Result<(), String> {
    let mut ticker = timer(CONFIG_POLL);
    let mut sends = JoinSet::new();
    loop {
        tokio::select! {
            _=ticker.tick(),if sends.len()<PARALLELISM=>{
                for event in store.pending_notifications(now(),(PARALLELISM-sends.len()) as u32).await?{
                    let db=store.clone();
                    sends.spawn(async move{
                        let payload=json!({"version":1,"event":"packwatch.incident","event_id":event.dedup_key,"observer_id":event.observer_id,
                            "key":event.key,"incident_id":event.incident_id,"sequence":event.sequence,
                            "transition":event.transition,"reason":event.reason,"observed_at":event.observed_at,
                            "opening_outcome":event.opening_outcome});
                        let result=send(&payload).await;
                        db.finish_notification(event.id,event.attempt,result.is_ok(),now(),if result.is_ok(){"delivered"}else{"delivery_failed"}).await
                    });
                }
            }
            Some(r)=sends.join_next(),if !sends.is_empty()=>r.map_err(|_|"PackWatch notification task failed")??,
        }
    }
}

use tinytop_store::packwatch::HealthResult;
use tokio::sync::mpsc;

// Coalesce simultaneous completions. A slow probe never delays an earlier
// result by a full interval. Publish only after the durable commit succeeds.
const COALESCE: Duration = Duration::from_millis(10);
struct Completed {
    evidence: HealthResult,
    sample: LocalObservation,
}

#[derive(Clone)]
struct Session {
    db: HealthStore,
    revision: i64,
    cfg: Arc<Config>,
    publish: Arc<tokio::sync::Mutex<()>>,
}
impl Session {
    async fn record(
        &self,
        key: &str,
        state: &str,
        reason: &str,
        threshold: u32,
    ) -> Result<(), String> {
        self.db
            .record_if_current(
                self.revision,
                key,
                state,
                reason,
                now(),
                threshold,
                self.cfg.recoveries,
                self.cfg.alerts,
            )
            .await
    }
    fn evidence(&self, key: &str, state: &str, reason: &str) -> HealthResult {
        HealthResult {
            expires_at: None,
            sample_at: None,
            key: key.into(),
            state: state.into(),
            reason: reason.into(),
            now: now(),
            failures: self.cfg.failures,
            recoveries: self.cfg.recoveries,
            notify: self.cfg.alerts,
        }
    }
    fn peer_sample(
        &self,
        key: &str,
        state: &str,
        reason: &str,
        age_ms: u64,
        received_at: Instant,
    ) -> HealthResult {
        let mut result = self.evidence(key, state, reason);
        let transport_age = Duration::from_millis(age_ms).saturating_add(received_at.elapsed());
        let age_seconds =
            i64::try_from(transport_age.as_millis().div_ceil(1000)).unwrap_or(i64::MAX);
        result.sample_at = Some(result.now.saturating_sub(age_seconds).max(0));
        result
    }

    async fn publish_completed(
        &self,
        mut rx: mpsc::Receiver<Completed>,
        snapshot: watch::Sender<Option<LocalSnapshot>>,
    ) -> Result<(), String> {
        while let Some(first) = rx.recv().await {
            let mut items = vec![first.evidence];
            let mut samples = vec![first.sample];
            let deadline = time::Instant::now() + COALESCE;
            while items.len() < self.cfg.checks.len() {
                let Ok(Some(other)) = time::timeout_at(deadline, rx.recv()).await else {
                    break;
                };
                items.push(other.evidence);
                samples.push(other.sample);
            }
            let _guard = self.publish.lock().await;
            self.db
                .record_batch_if_current(self.revision, &items)
                .await?;
            snapshot.send_modify(move |current| {
                if let Some(batch) = current {
                    for mut sample in samples {
                        if sample.observed_at.elapsed()
                            >= self.cfg.local_freshness(&sample.check_id)
                        {
                            sample.state = ObservationState::Stale;
                            sample.reason_code = "observation_expired".into();
                        }
                        batch
                            .observations
                            .retain(|old| old.check_id != sample.check_id);
                        batch.observations.push(sample);
                    }
                }
            });
        }
        Err("all PackWatch probes stopped".into())
    }
    async fn local(
        &self,
        check: Check,
        permits: Arc<Semaphore>,
        out: mpsc::Sender<Completed>,
    ) -> Result<(), String> {
        let interval = Duration::from_secs(check.interval.unwrap_or(self.cfg.interval));
        let timeout = Duration::from_secs(check.timeout.unwrap_or(self.cfg.timeout));
        let mut ticker = timer(interval);
        let mut sequence = 0;
        let key = format!("local/{}", check.id);
        loop {
            let due = ticker.tick().await;
            let started = Instant::now();
            // A stalled check can consume only its own slot. Never pile up
            // executions of the same check or treat a missed slot as a failure.
            let (state, reason) =
                match time::timeout_at(due + interval - timeout, permits.acquire()).await {
                    Ok(Ok(_permit)) => probes::probe(&check, timeout).await,
                    _ => ("unknown", "capacity_skipped".into()),
                };
            sequence += 1;
            let result = LocalObservation {
                check_id: check.id.clone(),
                sequence,
                config_revision: self.revision as u64,
                observed_at: Instant::now(),
                observed_unix_ms: unix_ms(),
                duration_ms: started.elapsed().as_millis() as u64,
                state: match state {
                    "healthy" => ObservationState::Healthy,
                    "unhealthy" => ObservationState::Unhealthy,
                    _ => ObservationState::Unknown,
                },
                reason_code: reason.clone(),
            };
            out.send(Completed {
                evidence: HealthResult {
                    expires_at: Some(result.observed_at + interval * self.cfg.freshness_intervals),
                    failures: check.failures.unwrap_or(self.cfg.failures),
                    recoveries: check.recoveries.unwrap_or(self.cfg.recoveries),
                    ..self.evidence(&key, state, &reason)
                },
                sample: result,
            })
            .await
            .map_err(|_| "PackWatch observation writer stopped")?;
        }
    }
}

pub(super) async fn run(
    dir: PathBuf,
    store: HealthStore,
    mut rev: i64,
    mut config: Config,
) -> Result<(), String> {
    let initial = config.profile;
    let mut poll = timer(CONFIG_POLL);
    loop {
        store.begin_session(now()).await?;
        let current = Session {
            db: store.clone(),
            revision: rev,
            cfg: Arc::new(config),
            publish: Arc::new(tokio::sync::Mutex::new(())),
        };
        let mut jobs = JoinSet::new();
        let (snapshots, rx) = watch::channel(Some(LocalSnapshot {
            boot_id: boot_id()?,
            observations: vec![],
        }));
        let mut liveness = timer(PULSE_POLL);
        let permits = Arc::new(Semaphore::new(PARALLELISM));
        if current.cfg.checks.iter().any(|c| c.enabled) {
            let (out, completed) = mpsc::channel(MAX_CHECKS);
            let publisher = current.clone();
            let view = snapshots.clone();
            jobs.spawn(async move { publisher.publish_completed(completed, view).await });
            for check in current.cfg.checks.iter().filter(|c| c.enabled).cloned() {
                let (session, slots, out) = (current.clone(), permits.clone(), out.clone());
                jobs.spawn(async move { session.local(check, slots, out).await });
            }
        }
        let reporting = hub::Reporter {
            directory: dir.clone(),
            store: store.clone(),
            revision: rev,
            config: current.cfg.clone(),
            observations: rx.clone(),
            publish: current.publish.clone(),
        };
        jobs.spawn(reporting.run());
        jobs.spawn(recovery::worker::run(
            dir.clone(),
            store.clone(),
            rev,
            current.cfg.clone(),
        ));
        if current.cfg.alerts {
            jobs.spawn(deliveries(store.clone()));
        }
        let (stop, stop_rx) = watch::channel(false);
        if let Some(addr) = current.cfg.listen {
            let identity = Arc::new(mesh::MeshIdentity::load_or_create(&dir)?);
            let trust = mesh::MeshStore::new(dir.clone());
            let listener = TcpListener::bind(addr)
                .await
                .map_err(|e| format!("binding PackWatch {addr}: {e}"))?;
            let remote_slots = Arc::new(Semaphore::new(PARALLELISM));
            for peer in trust.peers()? {
                let (session, identity, slots, other) = (
                    current.clone(),
                    identity.clone(),
                    remote_slots.clone(),
                    mesh::MeshStore::new(dir.clone()),
                );
                jobs.spawn(async move { session.remote(identity, other, peer, slots).await });
            }
            jobs.spawn(async move { mesh::serve(listener, identity, trust, rx, stop_rx).await });
        }
        println!("PackWatch active at configuration revision {rev}");
        loop {
            tokio::select! {
                _=liveness.tick()=>{
                    // Do not answer a reader until over-age local observations
                    // are visibly stale. The transport also validates age.
                    let overdue:Vec<_>=snapshots.borrow().as_ref().into_iter()
                        .flat_map(|s| s.observations.iter())
                        .filter(|o|o.observed_at.elapsed()>=current.cfg.local_freshness(&o.check_id))
                        .map(|o|(o.check_id.clone(),o.sequence)).collect();
                    for (id,seq) in overdue{
                        let key=format!("local/{id}");
                        // Recheck the original sequence under the same guard
                        // used for publishing. A newer sample always wins.
                        let _guard=current.publish.lock().await;
                        if snapshots.borrow().as_ref().is_some_and(|s|s.observations.iter().any(|o|o.check_id==id&&o.sequence==seq)){
                            if let Err(e)=current.record(&key,"stale","observation_expired",current.cfg.failures).await{
                                if store.config().await?.0!=rev{break}
                                return Err(e)
                            }
                            snapshots.send_modify(|s|if let Some(s)=s{s.observations.retain(|o|o.check_id!=id)});
                        }
                    }
                    store.answer_pulse().await?;
                },
                _=poll.tick()=>if reconcile(&dir,&store).await?!=rev{break},
                Some(r)=jobs.join_next(),if !jobs.is_empty()=>{
                    if reconcile(&dir,&store).await?!=rev{break}
                    return Err(match r{Ok(Err(e))=>e,_=>"PackWatch task terminated unexpectedly".into()})
                }
            }
        }
        let _ = stop.send(true);
        jobs.shutdown().await;
        (rev, config) = load(&store).await?;
        if config.profile != initial {
            return Ok(());
        }
    }
}

impl Session {
    async fn while_expiring<T>(
        &self,
        peer: &str,
        expiries: &mut std::collections::BTreeMap<String, Instant>,
        pending: impl std::future::Future<Output = T>,
    ) -> Result<T, String> {
        tokio::pin!(pending);
        while let Some((check, deadline)) = expiries.iter().min_by_key(|(_, d)| **d) {
            tokio::select! {
                biased;
                ()=time::sleep_until((*deadline).into())=>{
                    let check=check.clone();
                    self.record(&format!("peer/{peer}/{check}"),"stale","observation_expired",self.cfg.failures).await?;
                    expiries.remove(&check);
                }
                result=&mut pending=>return Ok(result),
            }
        }
        Ok(pending.await)
    }
    async fn remote(
        &self,
        identity: Arc<mesh::MeshIdentity>,
        trust: mesh::MeshStore,
        peer: mesh::Peer,
        slots: Arc<Semaphore>,
    ) -> Result<(), String> {
        let interval = self.cfg.interval();
        let freshness = interval * self.cfg.freshness_intervals;
        let mut ticker = timer(interval);
        let heartbeat = format!("heartbeat/{}", peer.id);
        let mut last_reply = Instant::now();
        let mut cursor = mesh::ObservationCursor::default();
        // Each reported result has its own monotonic expiry. A healthy peer
        // heartbeat never renews a cached application result.
        let mut expiries = std::collections::BTreeMap::<String, Instant>::new();
        loop {
            // The pending operation includes the next tick, slot admission and
            // network I/O. An expiry must not cancel or restart any of them.
            let poll = async {
                let due = ticker.tick().await;
                let permit = time::timeout_at(due + interval - self.cfg.timeout(), slots.acquire())
                    .await
                    .ok()?
                    .ok()?;
                let reply = time::timeout(
                    self.cfg.timeout(),
                    mesh::fetch(
                        &identity,
                        &trust,
                        &peer.id,
                        &peer.outbound_checks,
                        freshness,
                    ),
                )
                .await;
                drop(permit);
                Some(reply)
            };
            let Some(response) = self.while_expiring(&peer.id, &mut expiries, poll).await? else {
                self.record(&heartbeat, "unknown", "capacity_skipped", self.cfg.failures)
                    .await?;
                continue;
            };
            match response {
                Ok(Ok(batch)) if batch.round_trip <= self.cfg.timeout() => {
                    let accepted = match cursor.accept(&trust, &batch, freshness) {
                        Ok(results) => results,
                        Err(_) => {
                            self.record(
                                &heartbeat,
                                "unknown",
                                "peer_observation_rejected",
                                self.cfg.failures,
                            )
                            .await?;
                            continue;
                        }
                    };
                    last_reply = batch.received_at;

                    let mut results = vec![HealthResult {
                        expires_at: Some(batch.received_at + freshness),
                        ..self.evidence(&heartbeat, "healthy", "peer_replied")
                    }];
                    for check in &peer.outbound_checks {
                        let key = format!("peer/{}/{check}", peer.id);
                        let Some(obs) = batch.observations.iter().find(|o| o.check_id == *check)
                        else {
                            expiries.remove(check);
                            results.push(self.evidence(&key, "unknown", "not_observed"));
                            continue;
                        };
                        if obs.state == ObservationState::Unknown && obs.sequence == 0 {
                            expiries.remove(check);
                            results.push(self.evidence(&key, "unknown", "not_observed"));
                            continue;
                        }
                        if obs.state == ObservationState::Stale {
                            expiries.remove(check);
                            results.push(self.peer_sample(
                                &key,
                                "stale",
                                "observation_expired",
                                obs.age_ms,
                                batch.received_at,
                            ));
                            continue;
                        }
                        if !accepted.iter().any(|item| item.check_id == *check) {
                            continue;
                        }
                        let deadline = batch.received_at
                            + freshness.saturating_sub(Duration::from_millis(obs.age_ms));
                        if deadline <= Instant::now() {
                            expiries.remove(check);
                            results.push(self.peer_sample(
                                &key,
                                "stale",
                                "observation_expired",
                                obs.age_ms,
                                batch.received_at,
                            ));
                            continue;
                        }
                        expiries.insert(check.clone(), deadline);
                        let state = match obs.state {
                            ObservationState::Healthy => "healthy",
                            ObservationState::Unhealthy => "unhealthy",
                            ObservationState::Unknown | ObservationState::Stale => "unknown",
                        };
                        results.push(HealthResult {
                            expires_at: Some(deadline),
                            ..self.peer_sample(
                                &key,
                                state,
                                &obs.reason_code,
                                obs.age_ms,
                                batch.received_at,
                            )
                        });
                    }
                    self.db
                        .record_batch_if_current(self.revision, &results)
                        .await?;
                }
                _ => {
                    // Only the observer's path is known to have failed. The
                    // peer's own checks age independently and never inherit it.
                    let stale = last_reply.elapsed() >= freshness;
                    let threshold = if stale { self.cfg.failures } else { u32::MAX };
                    self.record(&heartbeat, "unhealthy", "peer_path_unknown", threshold)
                        .await?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn first_stale_peer_sample_retains_its_age() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("private");
        prepare(&dir).unwrap();
        let db = HealthStore::open(&dir.join(DATABASE)).await.unwrap();
        let session = Session {
            db,
            revision: 0,
            cfg: Arc::new(Config::default()),
            publish: Default::default(),
        };
        let key = format!("peer/{}/ready", "a".repeat(64));
        let first =
            session.peer_sample(&key, "stale", "observation_expired", 20_000, Instant::now());
        session
            .db
            .record_batch_if_current(0, &[first])
            .await
            .unwrap();
        let snapshot = session.db.status().await.unwrap();
        let row = &snapshot["states"][0];
        assert_eq!(row["state"], "stale");
        assert!(row["age_seconds"].as_u64().unwrap() >= 20);
        assert_eq!(
            session
                .peer_sample(
                    &key,
                    "stale",
                    "observation_expired",
                    u64::MAX,
                    Instant::now()
                )
                .sample_at,
            Some(0)
        );
    }

    #[tokio::test]
    async fn pending_fetch_does_not_extend_remote_health() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("private");
        prepare(&dir).unwrap();
        let db = HealthStore::open(&dir.join(DATABASE)).await.unwrap();
        let session = Session {
            db,
            revision: 0,
            cfg: Arc::new(Config::default()),
            publish: Default::default(),
        };
        let peer = "a".repeat(64);
        let key = format!("peer/{peer}/ready");
        session.record(&key, "healthy", "ok", 3).await.unwrap();
        let mut deadlines = std::collections::BTreeMap::from([(
            "ready".to_string(),
            Instant::now() + Duration::from_millis(20),
        )]);
        let pending = session.while_expiring(&peer, &mut deadlines, std::future::pending::<()>());
        tokio::pin!(pending);
        let observe = async {
            loop {
                if session.db.status().await.unwrap()["states"][0]["state"] == "stale" {
                    break;
                }
                time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            result=&mut pending=>panic!("poll unexpectedly ended: {result:?}"),
            result=time::timeout(Duration::from_secs(3),observe)=>result.unwrap()
        }
    }
}
