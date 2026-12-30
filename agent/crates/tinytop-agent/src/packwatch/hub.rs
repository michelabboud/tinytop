//! Optional local summaries. No telemetry source, peer credentials, outbox,
//! raw diagnostics or historic samples are part of this sender.
use super::*;
use crate::hub_link::{HubPaths, legacy_is_shared, link_path, load_link};
use mesh::{
    LocalSnapshot, ObservationState,
    state::{read_private, write_private},
};
use std::{collections::BTreeMap, sync::Arc};
use tinytop_link::{
    client::{HubClient, LinkError},
    packwatch::{CAPABILITY, Check as Report, Incident, Snapshot, valid_reason},
    sha256,
    state::LinkState,
    to_hex,
};
use tokio::{
    sync::watch,
    time::{self, Instant},
};

const FILE: &str = "hub-reporting.json";
const LOCK: &str = "hub-reporting.lock";
const POLL: Duration = Duration::from_secs(1);
const CANCEL_POLL: Duration = Duration::from_millis(250);
const REQUEST_BUDGET: Duration = Duration::from_secs(15);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
const RECHECK_UNSUPPORTED: Duration = Duration::from_secs(300);
const MAX_TTL: Duration = Duration::from_secs(3600);
const RESELECT: &str = "preview and confirm this Hub and selection again";

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    grant: Option<Grant>,
    // A sequence is reserved durably before each POST. Gaps are legal.
    sequence: u64,
    generation: u64,
    last_success: Option<i64>,
    last_result: String,
    skipped: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    labels: Vec<String>,
    // Exclude closed incidents predating consent, even if a label has
    // changed owners. Open incidents can still recover across restarts.
    previously_closed: BTreeMap<String, i64>,
    binding: String,
    recipient: Recipient,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipient {
    host: String,
    port: u16,
    machine_id: String,
}

fn read(dir: &Path) -> Result<State, String> {
    let path = dir.join(FILE);
    if !path
        .try_exists()
        .map_err(|_| "cannot inspect PackWatch Hub selection")?
    {
        return Ok(State::default());
    }
    read_private(&path).map_err(|_| "cannot read private PackWatch Hub selection".into())
}

fn save(dir: &Path, state: &State) -> Result<(), String> {
    write_private(&dir.join(FILE), state, true)
        .map_err(|_| "cannot save private PackWatch Hub selection".into())
}

fn enrollment(dir: &Path) -> Result<LinkState, String> {
    // directory() appends exactly one suffix without converting paths to UTF-8.
    let db = HubPaths::new(&dir.with_extension("")).map_err(|_| "cannot resolve Hub enrollment")?;
    if legacy_is_shared(&db) {
        return Err("adopt the shared Hub link for this database before sharing health".into());
    }
    load_link(&link_path(&db), &db)
        .map_err(|_| "cannot load Hub enrollment")?
        .ok_or_else(|| "join a Hub before selecting PackWatch checks".into())
}

fn binding(rev: i64, cfg: &Config, ids: &[String], link: &LinkState) -> Result<String, String> {
    if cfg.profile == Profile::Monitor {
        return Err("choose a watchdog profile before sharing checks".into());
    }
    if ids.is_empty()
        || ids.len() > MAX_CHECKS
        || ids.windows(2).any(|w| w[0] >= w[1])
        || ids.iter().any(|id| {
            !cfg.checks
                .iter()
                .any(|c| *id == c.id && c.enabled && c.privacy == Privacy::ExplicitGrant)
        })
    {
        return Err("select unique enabled local checks with explicit-grant privacy".into());
    }
    // Include the authenticated enrollment, not just its display name. None
    // of the credential or check definition bytes are persisted in this file.
    let data = serde_json::to_vec(&(
        CAPABILITY,
        rev,
        cfg,
        ids,
        &link.host,
        link.port,
        &link.machine_id,
        &link.token,
        &link.authorities,
    ))
    .map_err(|_| "cannot bind PackWatch selection")?;
    Ok(to_hex(&sha256(&data)))
}

pub(super) fn select(
    dir: &Path,
    rev: i64,
    cfg: &Config,
    mut labels: Vec<String>,
    confirm: Option<String>,
    incidents: BTreeMap<String, tinytop_store::packwatch::LocalIncident>,
) -> Result<Value, String> {
    labels.sort();
    let link = enrollment(dir)?;
    let binding = binding(rev, cfg, &labels, &link)?;
    let recipient = Recipient {
        host: link.host,
        port: link.port,
        machine_id: link.machine_id,
    };
    let Some(confirm) = confirm else {
        return Ok(
            json!({"recipient":recipient, "labels":labels, "confirmation":binding,
            "fields":["label","state","reason","age_ms","ttl_ms","incident","delivery"],
            "sends_nothing":true}),
        );
    };
    if confirm != binding {
        return Err(RESELECT.into());
    }
    let _lock = lock(dir, LOCK)?;
    let old = read(dir)?;
    save(
        dir,
        &State {
            grant: Some(Grant {
                previously_closed: labels
                    .iter()
                    .filter_map(|id| {
                        incidents
                            .get(&format!("local/{id}"))
                            .filter(|incident| incident.state == "recovered")
                            .map(|incident| (id.clone(), incident.id))
                    })
                    .collect(),
                labels,
                binding,
                recipient,
            }),
            generation: old
                .generation
                .checked_add(1)
                .ok_or("reporting generation exhausted")?,
            sequence: old.sequence,
            last_result: "awaiting_runner".into(),
            ..State::default()
        },
    )?;
    status(dir, rev, cfg)
}

pub(super) fn off(dir: &Path) -> Result<Value, String> {
    let _lock = lock(dir, LOCK)?;
    let mut state = read(dir)?;
    if state.grant.take().is_some() {
        save(dir, &state)?;
    }
    Ok(json!({"enabled":false}))
}

fn authorized(dir: &Path, grant: &Grant, rev: i64, cfg: &Config) -> Result<LinkState, String> {
    let link = enrollment(dir)?;
    if binding(rev, cfg, &grant.labels, &link)? != grant.binding {
        return Err(RESELECT.into());
    }
    Ok(link)
}

pub(super) fn status(dir: &Path, rev: i64, cfg: &Config) -> Result<Value, String> {
    let state = read(dir)?;
    let Some(grant) = state.grant else {
        return Ok(json!({"enabled":false}));
    };
    let valid = authorized(dir, &grant, rev, cfg).is_ok();
    Ok(json!({
        "enabled":valid, "recipient":grant.recipient, "labels":grant.labels,
        "last_result":if valid { &state.last_result } else { RESELECT },
        "last_success":state.last_success,
        "age_seconds":state.last_success.and_then(|s|runtime::now().checked_sub(s)).filter(|v| *v>=0),
        "skipped":state.skipped
    }))
}

pub(super) struct Reporter {
    pub directory: PathBuf,
    pub store: HealthStore,
    pub revision: i64,
    pub config: Arc<Config>,
    pub observations: watch::Receiver<Option<LocalSnapshot>>,
    pub publish: Arc<tokio::sync::Mutex<()>>,
}

fn diagnosis(error: LinkError) -> &'static str {
    match error {
        LinkError::BadReply(_) => "unsupported_or_invalid_reply",
        LinkError::Refused { code, .. } => match code.as_str() {
            "401" => "enrollment_refused",
            "403" => "not_enabled_on_hub",
            "409" => "window_or_sequence_rejected",
            _ => "request_refused",
        },
        LinkError::TooMany { .. } => "rate_limited",
        LinkError::NotTrusted(_) => "untrusted_hub",
        LinkError::TooSlow(_) => "timeout",
        LinkError::Unreachable(_) => "unreachable",
        LinkError::Local(_) => "invalid_snapshot",
    }
}

const CANCELLED: &str = "cancelled";
const STORAGE: &str = "local_store_unavailable";

enum Update {
    Reserve(u64),
    Outcome(&'static str),
}

impl Reporter {
    /// Synchronous data-file flushes run off the async executor. Never
    /// resurrect a grant that the CLI replaced while an upload was in flight.
    async fn update(&self, generation: u64, update: Update) -> Result<u64, &'static str> {
        let dir = self.directory.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = lock(&dir, LOCK).map_err(|_| STORAGE)?;
            let mut state = read(&dir).map_err(|_| STORAGE)?;
            if state.generation != generation || state.grant.is_none() {
                return Err(CANCELLED);
            }
            if let Update::Outcome(result) = update {
                state.last_result = result.into();
                if result == "accepted" {
                    state.last_success = Some(runtime::now());
                } else {
                    state.skipped = state.skipped.saturating_add(1);
                }
            } else if let Update::Reserve(watermark) = update {
                // A restored counter must never catch up by retrying old numbers.
                if state.sequence < watermark {
                    return Err("restored_sender_reenroll");
                }
                state.sequence = state.sequence.checked_add(1).ok_or(STORAGE)?;
            }
            save(&dir, &state).map_err(|_| STORAGE)?;
            Ok(state.sequence)
        })
        .await
        .map_err(|_| STORAGE)?
    }

    async fn still_enabled(&self, generation: u64) -> Result<(), &'static str> {
        if self.store.config().await.map_err(|_| STORAGE)?.0 != self.revision {
            return Err(CANCELLED);
        }
        let state = read(&self.directory).map_err(|_| STORAGE)?;
        if state.generation != generation {
            return Err(CANCELLED);
        }
        let grant = state.grant.ok_or(CANCELLED)?;
        authorized(&self.directory, &grant, self.revision, &self.config).map_err(|_| CANCELLED)?;
        Ok(())
    }

    async fn upload(
        &self,
        grant: &Grant,
        generation: u64,
        link: &LinkState,
    ) -> Result<(), &'static str> {
        let client = HubClient::connect(link, env!("CARGO_PKG_VERSION"))
            .await
            .map_err(diagnosis)?;
        self.still_enabled(generation).await?;
        let tinytop_link::packwatch::Capabilities {
            window, watermark, ..
        } = client.packwatch_window().await.map_err(diagnosis)?;
        let sequence = self.update(generation, Update::Reserve(watermark)).await?;
        // Read current evidence only AFTER negotiation. No offline backlog,
        // replay of a prior success or dependency on telemetry collection.
        let mut observed = self.observations.clone();
        observed.mark_unchanged();
        let incidents = self.store.local_incidents().await.map_err(|_| STORAGE)?;
        self.still_enabled(generation).await?;
        let checks = {
            // Never hold the publication lock for a query or network I/O.
            // A concurrent probe commit changes the watch generation. Skip
            // this attempt instead of combining evidence from two samples.
            let _guard = self.publish.try_lock().map_err(|_| "sample_changed")?;
            let current = observed.borrow();
            if current.has_changed() {
                return Err("sample_changed");
            }
            reports(&self.config, grant, current.as_ref(), incidents)
        };
        let snapshot = Snapshot {
            capability: CAPABILITY.into(),
            revision: self.revision.try_into().map_err(|_| STORAGE)?,
            window,
            sequence,
            checks,
        };
        client.send_packwatch(&snapshot).await.map_err(diagnosis)
    }

    // One in-flight request per runner. Dropping this future (including on
    // revision change) drops the network request. No network wait is shared
    // with a check, the mesh transport, or the notification worker.
    async fn attempt(
        &self,
        grant: &Grant,
        generation: u64,
        link: &LinkState,
    ) -> Result<(), &'static str> {
        let request = self.upload(grant, generation, link);
        tokio::pin!(request);
        let deadline = Instant::now() + REQUEST_BUDGET;
        loop {
            tokio::select! {
                biased;
                _ = time::sleep_until(deadline) => return Err("timeout"),
                _ = time::sleep(CANCEL_POLL) => self.still_enabled(generation).await?,
                result = &mut request => return result,
            }
        }
    }

    pub(super) async fn run(self) -> Result<(), String> {
        let mut generation = 0;
        let mut next = Instant::now();
        let mut backoff = POLL;
        let mut warned = false;
        loop {
            time::sleep(POLL).await;
            let state = match read(&self.directory) {
                Ok(state) => state,
                Err(_) => {
                    if !warned {
                        eprintln!("PackWatch Hub reporting paused: cannot read private selection");
                        warned = true;
                    }
                    continue;
                }
            };
            let Some(grant) = state.grant else {
                continue;
            };
            if state.generation != generation {
                generation = state.generation;
                next = Instant::now();
                backoff = POLL;
            }
            if Instant::now() < next {
                continue;
            }
            let Ok(link) = authorized(&self.directory, &grant, self.revision, &self.config) else {
                continue;
            };
            let period = grant
                .labels
                .iter()
                .filter_map(|id| self.config.checks.iter().find(|c| c.id == *id))
                .map(|check| check.interval.unwrap_or(self.config.interval))
                .min()
                .unwrap_or(DEFAULT_INTERVAL)
                .min(DEFAULT_INTERVAL);
            let outcome = self.attempt(&grant, generation, &link).await;
            if outcome == Err(CANCELLED) {
                continue;
            }
            let result = outcome.err().unwrap_or("accepted");
            if self
                .update(generation, Update::Outcome(result))
                .await
                .is_err()
            {
                if !warned {
                    eprintln!("PackWatch Hub reporting: could not record delivery status");
                    warned = true;
                }
            } else {
                warned = false;
            }
            let delay = match outcome {
                Ok(()) => {
                    backoff = POLL;
                    Duration::from_secs(period)
                }
                Err(
                    "unsupported_or_invalid_reply"
                    | "enrollment_refused"
                    | "restored_sender_reenroll",
                ) => RECHECK_UNSUPPORTED,
                Err(_) => {
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                    backoff
                }
            };
            next = Instant::now() + delay;
        }
    }
}

fn reports(
    cfg: &Config,
    grant: &Grant,
    current: Option<&LocalSnapshot>,
    mut incidents: BTreeMap<String, tinytop_store::packwatch::LocalIncident>,
) -> Vec<Report> {
    grant
        .labels
        .iter()
        .map(|id| {
            let ttl = cfg.local_freshness(id).min(MAX_TTL);
            let sample = current.and_then(|s| s.observations.iter().find(|o| o.check_id == *id));
            let (state, reason, age) = match sample {
                None => ("unknown", "not_observed", Duration::ZERO),
                Some(o) => {
                    // On some platforms monotonic time pauses during sleep.
                    // Never let a wall-clock jump make evidence look fresher.
                    let wall_age = runtime::unix_ms()
                        .checked_sub(o.observed_unix_ms)
                        .map(Duration::from_millis)
                        .unwrap_or(ttl);
                    let age = o.observed_at.elapsed().max(wall_age);
                    if age >= ttl {
                        ("stale", "observation_expired", age)
                    } else {
                        let state = match o.state {
                            ObservationState::Healthy => "healthy",
                            ObservationState::Unhealthy => "unhealthy",
                            ObservationState::Stale => "stale",
                            ObservationState::Unknown => "unknown",
                        };
                        let reason = if valid_reason(&o.reason_code) {
                            &o.reason_code[..]
                        } else {
                            "unavailable"
                        };
                        (state, reason, age)
                    }
                }
            };
            let incident = incidents
                .remove(&format!("local/{id}"))
                .filter(|i| grant.previously_closed.get(id) != Some(&i.id))
                .map(|i| Incident {
                    id: i.id as u64,
                    sequence: i.sequence as u64,
                    state: i.state,
                    delivery: i.delivery,
                });
            Report {
                label: id.clone(),
                state: state.into(),
                reason: reason.into(),
                incident,
                age_ms: age
                    .as_millis()
                    .min(u128::from(tinytop_link::packwatch::MAX_NUMBER))
                    as u64,
                ttl_ms: ttl.as_millis() as u64,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh::LocalObservation;

    fn grant() -> Grant {
        Grant {
            labels: vec!["web".into()],
            previously_closed: BTreeMap::new(),
            binding: "test".into(),
            recipient: Recipient {
                host: "127.0.0.1".into(),
                port: 4280,
                machine_id: "fixture".into(),
            },
        }
    }

    #[test]
    fn projection_excludes_unselected_labels_and_raw_errors_and_expires_successes() {
        let cfg = Config::default();
        let mut web = LocalObservation {
            check_id: "web".into(),
            sequence: 1,
            config_revision: 1,
            observed_at: std::time::Instant::now(),
            observed_unix_ms: runtime::unix_ms(),
            duration_ms: 1,
            state: ObservationState::Healthy,
            reason_code: "private-path".into(),
        };
        let mut batch = LocalSnapshot {
            boot_id: "private-boot".into(),
            observations: vec![
                web.clone(),
                LocalObservation {
                    check_id: "private".into(),
                    ..web.clone()
                },
            ],
        };
        let projection = reports(&cfg, &grant(), Some(&batch), BTreeMap::new());
        assert_eq!(projection.len(), 1);
        assert_eq!(projection[0].reason, "unavailable");
        assert!(
            !serde_json::to_string(&projection)
                .unwrap()
                .contains("private")
        );
        batch.observations[0].observed_unix_ms = u64::MAX;
        assert_eq!(
            reports(&cfg, &grant(), Some(&batch), BTreeMap::new())[0].state,
            "stale"
        );
        web.observed_at -= cfg.local_freshness("web");
        batch.observations[0] = web;
        let expired = reports(&cfg, &grant(), Some(&batch), BTreeMap::new());
        assert_eq!(expired[0].state, "stale");
        assert_eq!(expired[0].reason, "observation_expired");
        assert_eq!(
            reports(&cfg, &grant(), None, BTreeMap::new())[0].state,
            "unknown"
        );
    }

    #[test]
    fn a_reused_label_cannot_expose_an_old_incident() {
        let mut sharing = grant();
        sharing.previously_closed.insert("web".into(), 1);
        let project = |id| {
            let incident = tinytop_store::packwatch::LocalIncident {
                id,
                sequence: 2,
                state: "recovered".into(),
                delivery: "disabled".into(),
            };
            reports(
                &Config::default(),
                &sharing,
                None,
                BTreeMap::from([("local/web".into(), incident)]),
            )
        };
        assert!(project(1)[0].incident.is_none());
        assert_eq!(project(2)[0].incident.as_ref().unwrap().id, 2);
    }

    #[tokio::test]
    async fn disable_cancels_a_stalled_hub_without_locking_publication() {
        let tmp = tempfile::tempdir().unwrap();
        let directory = tmp.path().join("history.sqlite.packwatch");
        prepare(&directory).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cert = rcgen::CertificateParams::new(vec![tinytop_link::PINNED_HUB_NAME.into()])
            .unwrap()
            .self_signed(&rcgen::KeyPair::generate().unwrap())
            .unwrap();
        let link = LinkState {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            authorities: vec![to_hex(cert.der())],
            proven_authorities: vec![],
            machine_id: "test".into(),
            machine_name: "test".into(),
            token: "fixture".into(),
            send_processes: false,
            hide_mounts: false,
            name_salt: "fixture".into(),
            floor: tinytop_link::Pace::default(),
            pending_replay: None,
        };
        link.save(&tmp.path().join("history.sqlite.hub-link.json"))
            .unwrap();
        let config: Config = serde_json::from_value(
            json!({"profile":"watchdog-only","checks":[{"id":"web","kind":"agent"}]}),
        )
        .unwrap();
        let store = HealthStore::open(&directory.join(DATABASE)).await.unwrap();
        let revision = store
            .compare_exchange_config(0, &serde_json::to_value(&config).unwrap())
            .await
            .unwrap();
        let labels = vec!["web".to_owned()];
        let proposal = select(
            &directory,
            revision,
            &config,
            labels.clone(),
            None,
            BTreeMap::new(),
        )
        .unwrap();
        select(
            &directory,
            revision,
            &config,
            labels,
            Some(proposal["confirmation"].as_str().unwrap().to_owned()),
            BTreeMap::new(),
        )
        .unwrap();
        let sender = Reporter {
            directory: directory.clone(),
            store,
            revision,
            config: Arc::new(config),
            observations: watch::channel(None).1,
            publish: Arc::new(tokio::sync::Mutex::new(())),
        };
        let state = read(&directory).unwrap();
        let request = sender.attempt(state.grant.as_ref().unwrap(), state.generation, &link);
        tokio::pin!(request);
        let _socket = tokio::select! {
            result=&mut request=>panic!("request terminated early: {result:?}"),
            accepted=time::timeout(Duration::from_secs(5),listener.accept())=>accepted.unwrap().unwrap(),
        };
        let _guard = sender.publish.try_lock().unwrap();
        off(&directory).unwrap();
        assert_eq!(
            time::timeout(Duration::from_secs(3), request)
                .await
                .unwrap(),
            Err(CANCELLED)
        );
        assert_eq!(read(&directory).unwrap().sequence, 0);
    }

    #[tokio::test]
    async fn reservations_survive_restart_and_late_completions_cannot_restore_sharing() {
        let tmp = tempfile::tempdir().unwrap();
        let directory = tmp.path().join("history.sqlite.packwatch");
        prepare(&directory).unwrap();
        let make = || async {
            Reporter {
                directory: directory.clone(),
                store: HealthStore::open(&directory.join(DATABASE)).await.unwrap(),
                revision: 0,
                config: Arc::new(Config::default()),
                observations: watch::channel(None).1,
                publish: Arc::new(tokio::sync::Mutex::new(())),
            }
        };
        save(
            &directory,
            &State {
                grant: Some(grant()),
                generation: 1,
                ..State::default()
            },
        )
        .unwrap();
        let sender = make().await;
        assert_eq!(sender.update(1, Update::Reserve(0)).await.unwrap(), 1);
        drop(sender);
        let sender = make().await;
        for _ in 0..3 {
            assert_eq!(
                sender.update(1, Update::Reserve(2)).await,
                Err("restored_sender_reenroll")
            );
        }
        assert_eq!(sender.update(1, Update::Reserve(1)).await.unwrap(), 2);
        sender
            .update(1, Update::Outcome("unreachable"))
            .await
            .unwrap();
        assert_eq!(read(&directory).unwrap().skipped, 1);
        off(&directory).unwrap();
        assert_eq!(
            sender.update(1, Update::Outcome("accepted")).await,
            Err(CANCELLED)
        );
        let mut state = read(&directory).unwrap();
        assert!(state.grant.is_none());
        state.generation += 1;
        state.grant = Some(grant());
        save(&directory, &state).unwrap();
        assert_eq!(
            sender.update(1, Update::Outcome("accepted")).await,
            Err(CANCELLED)
        );
        assert_eq!(sender.update(2, Update::Reserve(2)).await.unwrap(), 3);
        assert_eq!(read(&directory).unwrap().last_success, None);
    }
}
