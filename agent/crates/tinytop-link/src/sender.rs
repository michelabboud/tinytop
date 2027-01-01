//! The sending loop: what to put in each request, and what to do when the hub
//! doesn't answer.
//!
//! It keeps no queue. A minute that could not be sent is still in the machine's
//! own history, and the hub says where to continue.

use std::{collections::HashSet, future::Future, path::PathBuf, time::Duration};

use tokio::{sync::watch, time::Instant};

use crate::{
    Batch, BatchReply, FastSample, FilesystemFacts, GpuFacts, Minute, MinuteBlock, Pace,
    ProcessLine, SeriesDef, SlowSample, Summary, Unit,
    client::{HubClient, LinkError, check_authorities, pack},
    error_code, fitting,
    limits::{
        MAX_BODY_BYTES, MAX_FILESYSTEMS, MAX_GPUS, MAX_MINUTES_PER_BATCH, MAX_PINS, MAX_PROCESSES,
        MAX_ROWS_PER_BATCH, MAX_SERIES, MAX_TEXT_BYTES, MINUTE_MS,
    },
    sha256,
    state::{LinkState, Replay, pins_of},
    to_hex,
};

/// Wait after a minute ends, so the machine has written its last sample.
const MINUTE_SETTLE_MS: i64 = 3_000;
/// Further behind than this, live reports travel alone, so that a long refill
/// doesn't hold them up.
const REFILLING_MINUTES: i64 = 5;
/// A refill request that takes longer than this is too large for this hub…
const SLOW_REFILL: Duration = Duration::from_secs(1);
/// …and one that takes less could be larger.
const QUICK_REFILL: Duration = Duration::from_millis(300);
/// Between two requests while refilling, so a long refill stays polite.
const REFILL_PAUSE: Duration = Duration::from_millis(250);
/// Also the shortest wait when the hub names none or a shorter one.
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(60);
/// After a revoke. It still asks now and then, because a hub restored from a
/// backup may know this machine again.
const REVOKED_RETRY: Duration = Duration::from_secs(600);
const TOO_MANY_RETRY: Duration = Duration::from_secs(30);
#[cfg(feature = "discover")]
const SEARCH_AFTER_FAILURES: u32 = 3;
#[cfg(feature = "discover")]
const SEARCH_AGAIN: Duration = Duration::from_secs(5 * 60);
/// After the history could not be read, or while the hub refuses all of it.
const HISTORY_RETRY: Duration = Duration::from_secs(300);
/// When the next minute is not complete in the machine's own history yet.
const NOT_READY_RETRY: Duration = Duration::from_secs(5);
/// So many minutes in a row refused for the same reason mean that the hub refuses
/// this machine's history, and not that a minute is bad.
const ALIKE_REFUSALS: usize = 3;
/// …and so many for any reasons.
const MOST_REFUSALS: usize = 30;
/// A hub restored from a backup asks for minutes again once. More often is a fault.
const STALLS_BEFORE_A_FAULT: u32 = 2;
const DISK_KEY_PREFIX: &str = "disk.percent:";
const CATALOG_ID_CHARS: usize = 16;
const NEUTRAL_NAME_CHARS: usize = 6;

/// Numbers for the live view.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub captured_at_ms: i64,
    pub uptime_seconds: u64,
    /// Always in the same order for the same set of series.
    pub series: Vec<(SeriesDef, Option<f64>)>,
    /// Ignored unless the owner turned processes on.
    pub processes: Vec<ProcessLine>,
}

/// Everything in the slow tier except the catalog, which comes from the reading.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    pub hostname: String,
    pub platform: String,
    pub arch: String,
    pub distro: String,
    pub kernel: String,
    pub runtime: String,
    pub cores: u32,
    pub memory_total_bytes: u64,
    pub swap_total_bytes: u64,
    pub gpus: Vec<GpuFacts>,
    pub filesystems: Vec<FilesystemFacts>,
}

/// Where the data comes from: tinytop's collector and database, or a simulator.
pub trait Source: Send {
    /// The machine's clock.
    fn now_ms(&self) -> i64;
    /// Observed clock rollback, before the sender reads history again. Storage
    /// sources can require a new committed generation before replay advances.
    /// Already-complete simulators need no barrier. Errors must leave storage
    /// sources waiting until readiness can be established again.
    fn clock_rolled_back(&mut self) -> impl Future<Output = Result<(), String>> + Send {
        std::future::ready(Ok(()))
    }
    /// `None` when there is no sample yet.
    fn reading(&mut self) -> impl Future<Output = Option<Reading>> + Send;
    fn facts(&mut self) -> impl Future<Output = Option<Facts>> + Send;
    /// Finished minutes from `from_ms` up to `to_ms`, at most
    /// [`MAX_MINUTES_PER_BATCH`] of them. Set the block's `to_ms` to the end of
    /// what was really looked at, so that long empty stretches cost one request.
    ///
    /// A minute that is sent is never asked for again. If a sample can be stored
    /// late, end the block before the minute it belongs to; a `to_ms` equal to
    /// `from_ms` means that nothing is complete yet.
    fn minutes(
        &mut self,
        from_ms: i64,
        to_ms: i64,
    ) -> impl Future<Output = Result<MinuteBlock, String>> + Send;
    /// The same for a caller that uses only the first `most` minutes with data.
    /// Worth implementing where reading more than that costs something.
    fn minutes_at_most(
        &mut self,
        from_ms: i64,
        to_ms: i64,
        most: usize,
    ) -> impl Future<Output = Result<MinuteBlock, String>> + Send {
        let _ = most;
        self.minutes(from_ms, to_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LinkStatus {
    pub connected: bool,
    pub last_success_ms: Option<i64>,
    /// Why the last attempt failed. Empty after a success.
    pub last_error: Option<String>,
    pub revoked: bool,
    pub pace: Pace,
    /// Finished minutes the hub does not have yet.
    pub minutes_behind: i64,
    /// Why no history is sent although live reports work.
    pub history_error: Option<String>,
    /// Minutes the hub refused, so that they are missing there.
    pub minutes_left_out: u64,
}

/// Refusals remain pending until later data is accepted. A compact record keeps
/// an indefinitely incompatible hub from growing a queue in memory.
#[derive(Debug)]
struct RefusedMinutes {
    notice: String,
    /// Retry even if there is no later nonempty minute to prove recovery.
    retry_at: Instant,
    first_ms: i64,
    last_ms: i64,
    reason: String,
    alike: usize,
    count: u64,
}

/// What a request said about the history.
struct SentBlock {
    from_ms: i64,
    to_ms: i64,
    /// Where its data starts. `None` when it says that there is none.
    first_ms: Option<i64>,
    minutes: usize,
}

pub struct Sender<S> {
    source: S,
    state: LinkState,
    state_path: Option<PathBuf>,
    agent_version: String,
    client: Option<HubClient>,
    pace: Pace,
    next_fast: Instant,
    next_slow: Instant,
    /// The catalog the hub is known to have.
    known_catalog: Option<String>,
    next_minute_ms: Option<i64>,
    last_clock_ms: i64,
    /// A backwards clock puts new samples behind the hub's cursor. Replay those
    /// minutes independently until the clock reaches the old cursor again.
    replay: Option<Replay>,
    starting: bool,
    replay_save_error: Option<String>,
    history_after: Option<Instant>,
    /// Minutes in one refill request, adjusted to what the hub manages.
    refill_minutes: usize,
    /// The hub refused a report that also held history. Until a block gets
    /// through, history travels alone, so that it is clear what is refused.
    history_goes_alone: bool,
    /// The next minutes with data, which the hub refused one by one. They are left
    /// out only together with a later minute that it accepts, so its cursor stays
    /// in front of them until then.
    refused: Option<RefusedMinutes>,
    /// While held, retry the oldest minute before probing one later minute.
    probe_later: bool,
    /// The hub refuses the history as such. Now and then one minute asks again.
    is_history_held: bool,
    history_error: Option<String>,
    minutes_left_out: u64,
    /// Accepted blocks after which the hub still wanted the same or an earlier
    /// minute, and the furthest minute where that happened.
    stalls: u32,
    stalled_at_ms: i64,
    /// The hub does not match its newest authorities, so the ones before are used.
    uses_proven: bool,
    failures: u32,
    /// The saved address, while another one is being tried.
    #[cfg(feature = "discover")]
    home: Option<(String, u16)>,
    #[cfg(feature = "discover")]
    search_after: Instant,
    status: watch::Sender<LinkStatus>,
}

fn floor_minute(ms: i64) -> i64 {
    ms - ms.rem_euclid(MINUTE_MS)
}

/// Digits nobody can see on a chart only cost traffic.
fn rounded(value: f64, unit: Unit) -> f64 {
    let scale = match unit {
        Unit::BytesPerSecond | Unit::Rpm => 1.0,
        Unit::PerSecond | Unit::Celsius => 10.0,
        Unit::Percent | Unit::Watt | Unit::Number | Unit::Unknown => 100.0,
    };
    (value * scale).round() / scale
}

fn fit(text: &mut String) {
    *text = fitting(std::mem::take(text), MAX_TEXT_BYTES);
}

/// Drops the emptiest file systems when there are more than a report may hold,
/// and keeps the order of the others.
fn fullest(filesystems: Vec<FilesystemFacts>) -> Vec<FilesystemFacts> {
    if filesystems.len() <= MAX_FILESYSTEMS {
        return filesystems;
    }
    let mut ranked: Vec<(usize, FilesystemFacts)> = filesystems.into_iter().enumerate().collect();
    // Stable, so of several that are equally full the first ones stay.
    ranked.sort_by(|(_, a), (_, b)| b.used_percent.total_cmp(&a.used_percent));
    ranked.truncate(MAX_FILESYSTEMS);
    ranked.sort_by_key(|(place, _)| *place);
    ranked.into_iter().map(|(_, disk)| disk).collect()
}

fn catalog_id(catalog: &[SeriesDef]) -> String {
    // Serializing plain structs can't fail. An empty text would still be a valid
    // id, only one that never changes.
    let text = serde_json::to_vec(catalog).unwrap_or_default();
    let mut id = to_hex(&sha256(&text));
    id.truncate(CATALOG_ID_CHARS);
    id
}

impl<S: Source> Sender<S> {
    /// `state_path` is the file `state` was read from, where a change of the
    /// hub's certificate or address is saved. Without it the change lasts until
    /// the program ends.
    pub fn new(
        source: S,
        state: LinkState,
        state_path: Option<PathBuf>,
        agent_version: &str,
    ) -> Self {
        let now = Instant::now();
        let pace = Pace::default().at_least(state.floor);
        let last_clock_ms = source.now_ms();
        Self {
            source,
            state,
            state_path,
            agent_version: agent_version.to_string(),
            client: None,
            pace,
            next_fast: now,
            next_slow: now,
            known_catalog: None,
            next_minute_ms: None,
            last_clock_ms,
            replay: None,
            starting: true,
            replay_save_error: None,
            history_after: None,
            refill_minutes: MAX_MINUTES_PER_BATCH,
            history_goes_alone: false,
            refused: None,
            probe_later: false,
            is_history_held: false,
            history_error: None,
            minutes_left_out: 0,
            stalls: 0,
            stalled_at_ms: i64::MIN,
            uses_proven: false,
            failures: 0,
            #[cfg(feature = "discover")]
            home: None,
            #[cfg(feature = "discover")]
            search_after: now,
            status: watch::Sender::new(LinkStatus {
                pace,
                ..LinkStatus::default()
            }),
        }
    }

    pub fn status(&self) -> watch::Receiver<LinkStatus> {
        self.status.subscribe()
    }

    /// For tests and simulators that change the source while it runs.
    pub fn source_mut(&mut self) -> &mut S {
        &mut self.source
    }

    /// Runs until `stop` becomes true or its sender is gone.
    pub async fn run(mut self, mut stop: watch::Receiver<bool>) {
        loop {
            let wait = tokio::select! {
                wait = self.step() => wait,
                _ = stop.wait_for(|stop| *stop) => return,
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                _ = stop.wait_for(|stop| *stop) => return,
            }
        }
    }

    /// One request, and how long to wait before the next.
    pub async fn step(&mut self) -> Duration {
        match self.exchange().await {
            Ok(()) => {
                self.failures = 0;
                #[cfg(feature = "discover")]
                self.keep_address();
                if self.has_finished_minutes() {
                    return REFILL_PAUSE.min(self.until_next_fast());
                }
                self.until_next_fast()
            }
            Err(error) => {
                #[cfg(feature = "discover")]
                self.look_elsewhere(&error).await;
                self.after_failure(&error)
            }
        }
    }

    /// Changes the saved file, and only what `change` touches: the owner may have
    /// changed a switch in it, or left the hub, since this loop started.
    fn save(&self, change: impl FnOnce(&mut LinkState)) -> std::io::Result<()> {
        let Some(path) = &self.state_path else {
            return Ok(());
        };
        let _lock = LinkState::lock(path)?;
        match LinkState::load(path)? {
            Some(mut saved) if self.same_registration(&saved) => {
                change(&mut saved);
                saved.save(path)
            }
            _ => Ok(()),
        }
    }

    /// The address that was found works, and the certificate proved that it is
    /// the same hub.
    #[cfg(feature = "discover")]
    fn keep_address(&mut self) {
        if self.home.take().is_none() {
            return;
        }
        let (host, port) = (self.state.host.clone(), self.state.port);
        if let Err(error) = self.save(|saved| (saved.host, saved.port) = (host, port)) {
            self.status.send_modify(|status| {
                status.last_error = Some(format!("the hub's new address was not saved: {error}"));
            });
        }
    }

    /// Searches the local network once in a while when the hub does not answer
    /// at its address. A hub with a public certificate has a name that follows
    /// it, so it is not searched for.
    #[cfg(feature = "discover")]
    async fn look_elsewhere(&mut self, error: &LinkError) {
        // The hub itself says this, so the address is right.
        if matches!(error, LinkError::TooMany { .. }) {
            return;
        }
        if let Some((host, port)) = self.home.take() {
            (self.state.host, self.state.port) = (host, port);
            return;
        }
        let is_gone = matches!(
            error,
            LinkError::Unreachable(_) | LinkError::TooSlow(_) | LinkError::NotTrusted(_)
        );
        if !is_gone
            || self.state.is_public()
            || self.failures < SEARCH_AFTER_FAILURES
            || Instant::now() < self.search_after
        {
            return;
        }
        self.search_after = Instant::now() + SEARCH_AGAIN;
        let Some((host, port)) = crate::discover::find(&self.pins()).await else {
            return;
        };
        if (&host, port) != (&self.state.host, self.state.port) {
            let host = std::mem::replace(&mut self.state.host, host);
            let port = std::mem::replace(&mut self.state.port, port);
            self.home = Some((host, port));
        }
    }

    fn until_next_fast(&self) -> Duration {
        self.next_fast.saturating_duration_since(Instant::now())
    }

    fn finished_until(&self) -> i64 {
        floor_minute(self.source.now_ms().saturating_sub(MINUTE_SETTLE_MS))
    }

    fn has_finished_minutes(&self) -> bool {
        self.history_after
            .is_none_or(|after| Instant::now() >= after)
            && self
                .history_cursor()
                .is_some_and(|next| next < self.finished_until())
    }

    fn history_cursor(&self) -> Option<i64> {
        self.next_minute_ms.map(|next| {
            self.replay
                .as_ref()
                .map_or(next, |replay| next.min(replay.next_ms))
        })
    }

    fn same_registration(&self, link: &LinkState) -> bool {
        link.token == self.state.token && link.machine_id == self.state.machine_id
    }

    /// Settings may have been read before the previous sender stopped. Pick
    /// up even its last rewind, but never import another registration's range.
    fn load_replay(&mut self) -> Result<(), LinkError> {
        if let Some(path) = &self.state_path {
            let saved = LinkState::load(path)
                .map_err(|error| LinkError::Local(format!("cannot read hub link: {error}")))?
                .filter(|link| self.same_registration(link))
                .ok_or_else(|| LinkError::Local("the hub registration changed".to_string()))?;
            self.state.pending_replay = saved.pending_replay;
        }
        self.replay = self.state.pending_replay;
        Ok(())
    }

    /// The in-memory range may move ahead of the last successful write.
    /// Retry on the next exchange while continuing to send live readings.
    fn save_replay(&mut self) {
        if self.replay == self.state.pending_replay {
            self.replay_save_error = None;
            return;
        }
        match self.save(|saved| saved.pending_replay = self.replay) {
            Ok(()) => {
                self.state.pending_replay = self.replay;
                self.replay_save_error = None;
            }
            Err(error) => {
                let problem = format!("hub replay progress was not saved: {error}");
                self.status
                    .send_modify(|status| status.history_error = Some(problem.clone()));
                self.replay_save_error = Some(problem);
            }
        }
    }

    async fn observe_clock(&mut self, now_ms: i64) {
        let restoring = self.starting && self.replay.is_some();
        let rollback = now_ms < self.last_clock_ms || restoring;
        if rollback {
            let next_ms = floor_minute(now_ms).max(0);
            // A second rollback can precede even the first reply after restart.
            let until_ms = self
                .next_minute_ms
                .unwrap_or_default()
                .max(self.replay.map_or(0, |old| old.until_ms));
            if next_ms < until_ms {
                self.replay = Some(Replay {
                    next_ms: self.replay.map_or(next_ms, |old| old.next_ms.min(next_ms)),
                    until_ms,
                });
                self.clear_refusals();
                self.history_after = None;
            }
        }
        // A stop can cancel the next await. Record the correction first.
        self.save_replay();
        if rollback && let Err(error) = self.source.clock_rolled_back().await {
            self.history_error = Some(format!("history waits after clock rollback: {error}"));
        }
        self.starting = false;
        self.last_clock_ms = now_ms;
    }

    fn clear_refusals(&mut self) {
        if self.refused.take().is_some() || self.is_history_held {
            self.history_after = None;
            self.history_error = None;
        }
        self.is_history_held = false;
        self.probe_later = false;
    }

    async fn exchange(&mut self) -> Result<(), LinkError> {
        if self.starting {
            self.load_replay()?;
        }
        if self.client.is_none() {
            // A new client also looks the address up again.
            let mut state = self.state.clone();
            state.authorities = self.authorities().to_vec();
            self.client = Some(HubClient::connect(&state, &self.agent_version).await?);
        }
        // Fixed before the work starts: a report that becomes due while history
        // is being sent must still go out next.
        let was_live = Instant::now() >= self.next_fast;
        let batch = self.next_batch(was_live).await;
        let sent_catalog = batch.slow.as_ref().map(|slow| slow.catalog_id.clone());
        let (batch, body) = pack_within_limit(batch)?;
        // Keep the newest clock reading from building this request until the reply.
        self.last_clock_ms = self.last_clock_ms.max(batch.sent_at_ms);
        let block = batch.minutes.as_ref().map(|block| SentBlock {
            from_ms: block.from_ms,
            to_ms: block.to_ms,
            first_ms: block.minutes.first().map(|minute| minute.start_ms),
            minutes: block.minutes.len(),
        });
        let had_live = batch.fast.is_some();
        let Some(client) = &self.client else {
            return Err(LinkError::Local("no connection was made".to_string()));
        };
        let started = Instant::now();
        let reply = match client.send(body).await {
            Ok(reply) => reply,
            Err(error) => {
                let is_held = block
                    .as_ref()
                    .is_some_and(|block| self.after_failed_block(block, had_live, &error));
                // Then only the history has a problem, and the hub answered.
                return if is_held { Ok(()) } else { Err(error) };
            }
        };
        if block.is_some() {
            self.history_goes_alone = false;
            let took = started.elapsed();
            if took > SLOW_REFILL {
                self.refill_minutes = (self.refill_minutes / 2).max(1);
            } else if took < QUICK_REFILL {
                self.refill_minutes = (self.refill_minutes * 2).min(MAX_MINUTES_PER_BATCH);
            }
        }
        self.accept(reply, sent_catalog, was_live, block.as_ref())
            .await;
        Ok(())
    }

    /// Makes the next block smaller, or finds out which minute the hub refuses, so
    /// that one bad minute doesn't hold up everything after it. Returns whether the
    /// history as a whole is held back now.
    fn after_failed_block(&mut self, block: &SentBlock, had_live: bool, error: &LinkError) -> bool {
        let (code, message) = match error {
            LinkError::TooSlow(_) => {
                self.shrink_refill(block);
                return false;
            }
            LinkError::Refused { code, message } => (code.as_str(), message),
            _ => return false,
        };
        if code == error_code::INTERNAL {
            self.shrink_refill(block);
            return false;
        }
        if code != error_code::BAD_REQUEST && code != error_code::TOO_LARGE {
            return false;
        }
        if had_live {
            self.history_goes_alone = true;
            return false;
        }
        if block.minutes > 1 {
            self.shrink_refill(block);
            return false;
        }
        let problem = format!(
            "the hub refuses this machine's history ({code}): {message}. Retrying automatically. Check the hub version and logs before local history expires"
        );
        if let Some(start_ms) = block.first_ms {
            // The same fault can name another column or count in every minute.
            let reason: String = message
                .chars()
                .filter(|char| !char.is_ascii_digit())
                .collect();
            if self.is_history_held && !self.probe_later {
                // The oldest minute is still damaged. Try one later minute,
                // keeping the hub's cursor in front of the whole refused run.
                self.probe_later = true;
                self.history_after = None;
                return true;
            }
            let refused = self.refused.get_or_insert_with(|| RefusedMinutes {
                notice: problem.clone(),
                retry_at: Instant::now() + HISTORY_RETRY,
                first_ms: start_ms,
                last_ms: start_ms,
                reason: reason.clone(),
                alike: 0,
                count: 0,
            });
            refused.alike = if refused.reason == reason {
                refused.alike + 1
            } else {
                1
            };
            refused.reason = reason;
            refused.last_ms = start_ms;
            refused.count = refused.count.saturating_add(1);
            if !self.is_history_held
                && refused.alike < ALIKE_REFUSALS
                && refused.count < MOST_REFUSALS as u64
            {
                // Keep probing before reporting a stalled history stream.
                // A later accepted minute may immediately resolve this run.
                return false;
            }
        }
        // Nothing was skipped: the hub's cursor still is in front of all of them.
        self.is_history_held = true;
        self.probe_later = false;
        self.history_after = Some(Instant::now() + HISTORY_RETRY);
        self.history_error = Some(problem);
        let history_error = self.history_error.clone();
        self.status
            .send_modify(|status| status.history_error = history_error);
        true
    }

    fn shrink_refill(&mut self, block: &SentBlock) {
        self.refill_minutes = (self.refill_minutes.min(block.minutes) / 2).max(1);
    }

    fn is_refilling(&self) -> bool {
        self.history_cursor().is_some_and(|next| {
            self.finished_until().saturating_sub(next) > REFILLING_MINUTES * MINUTE_MS
        })
    }

    async fn next_batch(&mut self, is_live_due: bool) -> Batch {
        self.observe_clock(self.source.now_ms()).await;
        let now = Instant::now();
        let mut batch = Batch {
            agent_version: self.agent_version.clone(),
            sent_at_ms: 0,
            fast: None,
            slow: None,
            minutes: None,
            pace: Some(self.pace),
            trusts: self.pins(),
        };
        if is_live_due && let Some(reading) = self.source.reading().await {
            let mut keys = HashSet::new();
            let (catalog, values): (Vec<_>, Vec<_>) = reading
                .series
                .into_iter()
                .map(|(mut series, value)| {
                    fit(&mut series.key);
                    fit(&mut series.label);
                    (series, value)
                })
                .filter(|(series, _)| keys.insert(series.key.clone()))
                .take(MAX_SERIES)
                .map(|(series, value)| {
                    let value = value
                        .filter(|value| value.is_finite())
                        .map(|value| rounded(value, series.unit));
                    (series, value)
                })
                .unzip();
            let id = catalog_id(&catalog);
            let catalog_is_new = self.known_catalog.as_deref() != Some(id.as_str());
            if catalog_is_new || now >= self.next_slow {
                batch.slow = self.slow_sample(reading.captured_at_ms, &id, catalog).await;
            }
            batch.fast = Some(FastSample {
                captured_at_ms: reading.captured_at_ms,
                catalog_id: id,
                uptime_seconds: reading.uptime_seconds,
                values,
                processes: self.state.send_processes.then(|| {
                    let mut processes = reading.processes;
                    processes.truncate(MAX_PROCESSES);
                    for process in &mut processes {
                        fit(&mut process.name);
                    }
                    processes
                }),
            });
        }
        let live_goes_alone =
            batch.fast.is_some() && (self.is_refilling() || self.history_goes_alone);
        if self.has_finished_minutes()
            && !live_goes_alone
            && let Some(from_ms) = self.history_cursor()
        {
            batch.minutes = self.next_block(from_ms).await;
        }
        batch.sent_at_ms = self.source.now_ms();
        batch
    }

    /// The minutes from `from_ms` on that fit in one request, or `None` when there
    /// is nothing to send now.
    async fn next_block(&mut self, from_ms: i64) -> Option<MinuteBlock> {
        let to_ms = self.finished_until();
        // A quiet source can have no more minutes to probe. Recheck the
        // original minute on the slow schedule without advancing the cursor.
        if self
            .refused
            .as_ref()
            .is_some_and(|run| Instant::now() >= run.retry_at)
        {
            self.is_history_held = true;
        }
        let most = if self.is_history_held {
            1
        } else {
            self.refill_minutes
        };
        let read_from_ms = self
            .refused
            .as_ref()
            .filter(|_| !self.is_history_held || self.probe_later)
            .map_or(from_ms, |minutes| minutes.last_ms.saturating_add(MINUTE_MS));
        let block = if read_from_ms < to_ms {
            self.source
                .minutes_at_most(read_from_ms, to_ms, most)
                .await
                .map(Some)
        } else {
            Ok(None)
        };
        let problem = match block {
            Ok(Some(mut block)) if block.to_ms > read_from_ms && block.to_ms <= to_ms => {
                keep_first(&mut block, most);
                // Refused minutes need a later one with data that is accepted.
                if self.refused.is_none() || !block.minutes.is_empty() {
                    block.from_ms = from_ms;
                    return Some(self.tidy_block(block));
                }
                None
            }
            Ok(Some(block)) if block.to_ms != read_from_ms => {
                Some("the history that was read is not the one that was asked for".to_string())
            }
            Ok(_) => None,
            Err(error) => Some(format!("the history can't be read: {error}")),
        };
        // A held range gets one later probe. If it yielded no usable block,
        // the next slow retry starts with the oldest minute again.
        let wait = if std::mem::take(&mut self.probe_later) || problem.is_some() {
            HISTORY_RETRY
        } else {
            NOT_READY_RETRY
        };
        self.history_after = Some(Instant::now() + wait);
        if let Some(problem) = problem {
            self.history_error = Some(problem);
        } else if let Some(run) = &self.refused {
            // No later sample exists to distinguish one bad minute from a
            // rejected stream. Report it on the next successful live exchange.
            self.history_error = Some(run.notice.clone());
        }
        None
    }

    async fn slow_sample(
        &mut self,
        captured_at_ms: i64,
        catalog_id: &str,
        catalog: Vec<SeriesDef>,
    ) -> Option<SlowSample> {
        let mut facts = self.source.facts().await?;
        for text in [
            &mut facts.hostname,
            &mut facts.platform,
            &mut facts.arch,
            &mut facts.distro,
            &mut facts.kernel,
            &mut facts.runtime,
        ] {
            fit(text);
        }
        facts.gpus.truncate(MAX_GPUS);
        for gpu in &mut facts.gpus {
            for text in [&mut gpu.id, &mut gpu.vendor, &mut gpu.name, &mut gpu.driver] {
                fit(text);
            }
        }
        let filesystems = fullest(facts.filesystems)
            .into_iter()
            .map(|filesystem| FilesystemFacts {
                mount: self.mount_name(&filesystem.mount),
                fs_type: fitting(filesystem.fs_type, MAX_TEXT_BYTES),
                ..filesystem
            })
            .collect();
        Some(SlowSample {
            captured_at_ms,
            catalog_id: catalog_id.to_string(),
            catalog,
            hostname: facts.hostname,
            platform: facts.platform,
            arch: facts.arch,
            distro: facts.distro,
            kernel: facts.kernel,
            runtime: facts.runtime,
            cores: facts.cores,
            memory_total_bytes: facts.memory_total_bytes,
            swap_total_bytes: facts.swap_total_bytes,
            gpus: facts.gpus,
            filesystems,
        })
    }

    /// The path itself, or a neutral name that stays the same for the same path.
    /// `/` and a bare drive letter say nothing about their owner.
    fn mount_name(&self, mount: &str) -> String {
        let is_drive = mount.len() <= 3 && mount.as_bytes().get(1) == Some(&b':');
        if !self.state.hide_mounts || mount == "/" || is_drive {
            // Short enough that its series key fits too, and the same in both.
            return fitting(mount.to_string(), MAX_TEXT_BYTES - DISK_KEY_PREFIX.len());
        }
        let mut name = to_hex(&sha256(
            format!("{}\0{mount}", self.state.name_salt).as_bytes(),
        ));
        name.truncate(NEUTRAL_NAME_CHARS);
        format!("disk {name}")
    }

    fn tidy_block(&self, mut block: MinuteBlock) -> MinuteBlock {
        let mut keys = HashSet::new();
        let mut kept: Vec<SeriesDef> = Vec::with_capacity(block.series.len());
        // Where each series went. `None` when it is left out.
        let mut places: Vec<Option<u32>> = Vec::with_capacity(block.series.len());
        for mut series in block.series {
            if let Some(mount) = series.key.strip_prefix(DISK_KEY_PREFIX) {
                let name = self.mount_name(mount);
                series.key = format!("{DISK_KEY_PREFIX}{name}");
                series.label = name;
            }
            fit(&mut series.key);
            fit(&mut series.label);
            // Two hidden mounts can get the same neutral name, and the hub refuses
            // a block that lists a series twice. The first one stays, as in a live
            // report.
            let place = u32::try_from(kept.len())
                .ok()
                .filter(|_| kept.len() < MAX_SERIES && keys.insert(series.key.clone()));
            if place.is_some() {
                kept.push(series);
            }
            places.push(place);
        }
        block.series = kept;
        for Minute { rows, .. } in &mut block.minutes {
            rows.retain_mut(|row| {
                let Some(place) = places.get(row.series()) else {
                    // Names no series at all. Not something to hide from the hub.
                    return true;
                };
                let Some(place) = *place else {
                    return false;
                };
                row.0 = place;
                let unit = block
                    .series
                    .get(row.series())
                    .map_or(Unit::Unknown, |series| series.unit);
                for value in [&mut row.1, &mut row.2, &mut row.3] {
                    *value = rounded(*value, unit);
                }
                true
            });
        }
        block
    }

    async fn accept(
        &mut self,
        reply: BatchReply,
        sent_catalog: Option<String>,
        was_live: bool,
        sent: Option<&SentBlock>,
    ) {
        let now = Instant::now();
        self.pace = reply.pace.at_least(self.state.floor);
        let next_fast = now + Duration::from_secs(self.pace.fast_seconds.into());
        self.next_fast = if was_live {
            next_fast
        } else {
            // Only history went out, so a live report that has become due in the
            // meantime stays due. A faster pace takes effect at once.
            self.next_fast.min(next_fast)
        };
        if sent_catalog.is_some() {
            self.known_catalog = sent_catalog;
            self.next_slow = now + Duration::from_secs(self.pace.slow_seconds.into());
        }
        if reply.want_slow {
            self.known_catalog = None;
        }
        self.continue_at(reply.next_minute_ms, sent).await;
        let trust_problem = self
            .confirm_trust()
            .and_then(|()| self.trust(reply.authorities))
            .err();
        let behind = self.history_cursor().map_or(0, |next| {
            self.finished_until().saturating_sub(next).max(0) / MINUTE_MS
        });
        let now_ms = self.source.now_ms();
        self.status.send_modify(|status| {
            *status = LinkStatus {
                connected: true,
                last_success_ms: Some(now_ms),
                last_error: trust_problem,
                revoked: false,
                pace: self.pace,
                minutes_behind: behind,
                history_error: self
                    .replay_save_error
                    .clone()
                    .or_else(|| self.history_error.clone()),
                minutes_left_out: self.minutes_left_out,
            };
        });
    }

    /// Follows the hub to the minute it wants next, unless that makes no sense.
    async fn continue_at(&mut self, next_ms: i64, sent: Option<&SentBlock>) {
        let now_ms = self.source.now_ms();
        let rolled_back = now_ms < self.last_clock_ms;
        // The reply can acknowledge a minute that was complete when we sent it.
        let latest_ms = floor_minute(now_ms.max(self.last_clock_ms));
        let is_possible = next_ms >= 0
            && next_ms % MINUTE_MS == 0
            && next_ms
                <= self
                    .replay
                    .as_ref()
                    .map_or(latest_ms, |replay| replay.until_ms.max(latest_ms));
        if !is_possible {
            self.observe_clock(now_ms).await;
            self.clear_refusals();
            self.next_minute_ms = None;
            self.history_error =
                Some("the hub asks for a minute that can't be, so no history is sent".to_string());
            return;
        }
        let previous_cursor = self.history_cursor();
        self.next_minute_ms = Some(next_ms);
        self.observe_clock(now_ms).await;
        // Keep the new replay at its start when the request crossed a rollback.
        if !rolled_back && let (Some(sent), Some(replay)) = (sent, &mut self.replay) {
            if next_ms >= sent.to_ms {
                replay.next_ms = replay.next_ms.max(sent.to_ms);
            }
            if replay.next_ms >= replay.until_ms {
                self.replay = None;
            }
            self.save_replay();
        }
        // Pending refusals belong to the range scanned from the previous cursor.
        let cursor_changed = self.history_cursor() != previous_cursor;
        let Some(sent) = sent else {
            if cursor_changed {
                self.clear_refusals();
            }
            return;
        };
        if let Some(refused) = self.refused.take() {
            if sent
                .first_ms
                .is_some_and(|first| first > refused.last_ms && next_ms > first)
            {
                self.minutes_left_out = self.minutes_left_out.saturating_add(refused.count);
            } else if !cursor_changed
                && (sent.first_ms != Some(refused.first_ms) || next_ms <= refused.first_ms)
            {
                self.refused = Some(refused);
            }
            // Acceptance of the oldest minute means the hub recovered. Read
            // all pending minutes again instead of counting them as omitted.
        }
        self.is_history_held = false;
        self.probe_later = false;
        if next_ms > self.stalled_at_ms {
            self.stalls = 0;
        }
        if next_ms > sent.from_ms {
            self.history_error = None;
            return;
        }
        // Right after a hub was restored from a backup, and otherwise a fault that
        // must not turn into sending the same minutes for ever.
        self.stalls = self.stalls.saturating_add(1);
        self.stalled_at_ms = self.stalled_at_ms.max(sent.from_ms);
        self.history_after = Some(Instant::now() + doubled(self.stalls, HISTORY_RETRY));
        if self.stalls >= STALLS_BEFORE_A_FAULT {
            self.history_error =
                Some("the hub takes the history but keeps asking for the same minutes".to_string());
        }
    }

    /// SHA-256 of every authority in use, for [`Batch::trusts`].
    fn pins(&self) -> Vec<String> {
        pins_of(self.authorities())
    }

    /// The authorities that a connection is checked against now.
    fn authorities(&self) -> &[String] {
        if self.uses_proven {
            &self.state.proven_authorities
        } else {
            &self.state.authorities
        }
    }

    /// The hub proved itself with its newest authorities, so the ones before are no
    /// longer needed.
    fn confirm_trust(&mut self) -> Result<(), String> {
        if self.uses_proven || self.state.proven_authorities.is_empty() {
            return Ok(());
        }
        self.save(|saved| saved.proven_authorities.clear())
            .map_err(|error| format!("the hub's old certificate was not removed: {error}"))?;
        self.state.proven_authorities.clear();
        Ok(())
    }

    /// Replaces the accepted authorities. The list came over a connection that
    /// the current ones verified, so it is as trustworthy as they are. The current
    /// ones stay until a connection has worked with the new ones, or one wrong
    /// reply would lock this machine out for good.
    fn trust(&mut self, authorities: Vec<String>) -> Result<(), String> {
        // A hub with a public certificate has no authority to hand out.
        if self.state.is_public() {
            return Ok(());
        }
        if authorities.is_empty() || authorities == self.authorities() {
            // The hub agrees with what is in use.
            return if self.uses_proven {
                self.replace_authorities(self.state.proven_authorities.clone(), Vec::new())
            } else {
                Ok(())
            };
        }
        if self.uses_proven && authorities == self.state.authorities {
            return Err(
                "the hub doesn't match the new certificate it announced, so the old one stays"
                    .to_string(),
            );
        }
        if authorities.len() > MAX_PINS || check_authorities(&authorities).is_err() {
            return Err(
                "the hub announced a new certificate that can't be used, so the old one stays"
                    .to_string(),
            );
        }
        self.replace_authorities(authorities, self.authorities().to_vec())?;
        self.client = None;
        Ok(())
    }

    /// Not saved means not trusted, so that the hub keeps waiting for this machine
    /// instead of locking it out after a restart.
    fn replace_authorities(
        &mut self,
        authorities: Vec<String>,
        proven: Vec<String>,
    ) -> Result<(), String> {
        self.save(|saved| {
            saved.authorities.clone_from(&authorities);
            saved.proven_authorities.clone_from(&proven);
        })
        .map_err(|error| format!("the hub's new certificate was not saved: {error}"))?;
        self.state.authorities = authorities;
        self.state.proven_authorities = proven;
        self.uses_proven = false;
        Ok(())
    }

    fn after_failure(&mut self, error: &LinkError) -> Duration {
        self.next_fast = Instant::now();
        if !matches!(error, LinkError::TooMany { .. }) {
            // Start over with a new connection and a fresh address look-up.
            self.client = None;
            self.failures = self.failures.saturating_add(1);
        }
        if matches!(error, LinkError::NotTrusted(_)) && !self.state.proven_authorities.is_empty() {
            self.uses_proven = !self.uses_proven;
        }
        let revoked = matches!(error, LinkError::Refused { code, .. }
            if code == error_code::NOT_AUTHORIZED);
        self.status.send_modify(|status| {
            status.connected = false;
            status.revoked = revoked;
            status.last_error = Some(error.to_string());
        });
        match error {
            _ if revoked => REVOKED_RETRY,
            LinkError::TooMany { retry_after } => retry_after
                .unwrap_or(TOO_MANY_RETRY)
                .clamp(FIRST_RETRY, REVOKED_RETRY),
            _ => retry_wait(self.failures),
        }
    }
}

/// One second, then two, then four, up to `longest`.
fn doubled(times: u32, longest: Duration) -> Duration {
    FIRST_RETRY
        .saturating_mul(2_u32.saturating_pow(times.saturating_sub(1)))
        .min(longest)
}

/// Doubles up to a minute, then takes between half and all of that, so machines
/// that lost the hub together don't return together.
fn retry_wait(failures: u32) -> Duration {
    let full = doubled(failures, LONGEST_RETRY);
    let mut random = [0_u8; 1];
    // Without randomness the wait is simply the full one.
    if getrandom::fill(&mut random).is_err() {
        return full;
    }
    full / 2 + full.mul_f64(f64::from(random[0]) / 512.0)
}

/// Drops the newest half of the minutes until the request fits. The hub's reply
/// then says where to continue.
fn pack_within_limit(mut batch: Batch) -> Result<(Batch, Vec<u8>), LinkError> {
    if let Some(block) = &mut batch.minutes {
        let mut rows = 0;
        let fitting = block.minutes.iter().take_while(|minute| {
            rows += minute.rows.len();
            rows <= MAX_ROWS_PER_BATCH
        });
        let fitting = fitting.count();
        keep_first(block, fitting);
    }
    loop {
        let body = pack(&batch)?;
        if body.len() <= MAX_BODY_BYTES {
            return Ok((batch, body));
        }
        let Some(block) = batch
            .minutes
            .as_mut()
            .filter(|block| block.minutes.len() > 1)
        else {
            return Err(LinkError::Local(
                "the report is too large to send".to_string(),
            ));
        };
        let keep = block.minutes.len() / 2;
        keep_first(block, keep);
    }
}

/// Cuts a block after its first `count` minutes with data.
fn keep_first(block: &mut MinuteBlock, count: usize) {
    if let Some(first_dropped) = block.minutes.get(count) {
        block.to_ms = first_dropped.start_ms;
        block.minutes.truncate(count);
    }
}

/// Turns samples into a [`MinuteBlock`]. Feed it in time order.
#[derive(Debug, Default)]
pub struct MinuteBuilder {
    series: Vec<SeriesDef>,
    positions: std::collections::HashMap<String, usize>,
    minutes: std::collections::BTreeMap<i64, Vec<Option<Tally>>>,
}

#[derive(Debug, Clone, Copy)]
struct Tally {
    min: f64,
    max: f64,
    sum: f64,
    count: u32,
}

impl MinuteBuilder {
    /// Adds one sample.
    pub fn add(&mut self, at_ms: i64, series: &SeriesDef, value: f64) {
        self.add_summary(at_ms, series, value, value, value, 1);
    }

    /// Adds an existing summary, for example from an older roll-up.
    pub fn add_summary(
        &mut self,
        at_ms: i64,
        series: &SeriesDef,
        min: f64,
        average: f64,
        max: f64,
        count: u32,
    ) {
        let is_usable = min.is_finite() && average.is_finite() && max.is_finite() && count > 0;
        if !is_usable {
            return;
        }
        let (min, max) = (min.min(max), max.max(min));
        let position = match self.positions.get(&series.key) {
            Some(position) => {
                // The newest description wins, for example a sensor's new label.
                if self.series[*position] != *series {
                    self.series[*position] = series.clone();
                }
                *position
            }
            None => {
                self.series.push(series.clone());
                self.positions
                    .insert(series.key.clone(), self.series.len() - 1);
                self.series.len() - 1
            }
        };
        let slots = self.minutes.entry(floor_minute(at_ms)).or_default();
        if slots.len() <= position {
            slots.resize(position + 1, None);
        }
        let added = average * f64::from(count);
        match &mut slots[position] {
            Some(tally) => {
                tally.min = tally.min.min(min);
                tally.max = tally.max.max(max);
                tally.sum += added;
                tally.count = tally.count.saturating_add(count);
            }
            empty => {
                *empty = Some(Tally {
                    min,
                    max,
                    sum: added,
                    count,
                });
            }
        }
    }

    pub fn minute_count(&self) -> usize {
        self.minutes.len()
    }

    /// The block for `from_ms..to_ms`, cut to the protocol's limit.
    pub fn build(self, from_ms: i64, to_ms: i64) -> MinuteBlock {
        let minutes: Vec<Minute> = self
            .minutes
            .into_iter()
            .filter(|(start_ms, _)| (from_ms..to_ms).contains(start_ms))
            .map(|(start_ms, slots)| Minute {
                start_ms,
                rows: slots
                    .into_iter()
                    .enumerate()
                    .filter_map(|(position, tally)| {
                        let tally = tally?;
                        let average = tally.sum / f64::from(tally.count);
                        Some(Summary(
                            u32::try_from(position).ok()?,
                            tally.min,
                            // Rounding in the sum can push it just past an end.
                            average.clamp(tally.min, tally.max),
                            tally.max,
                            tally.count,
                        ))
                    })
                    .collect(),
            })
            .collect();
        let mut block = MinuteBlock {
            from_ms,
            to_ms,
            series: self.series,
            minutes,
        };
        keep_first(&mut block, MAX_MINUTES_PER_BATCH);
        block
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cpu() -> SeriesDef {
        SeriesDef {
            key: "cpu.percent".to_string(),
            unit: Unit::Percent,
            label: "CPU".to_string(),
            high: None,
            critical: None,
        }
    }

    #[test]
    fn retry_waits_grow_and_stay_within_a_minute() {
        for failures in 1..40 {
            let wait = retry_wait(failures);
            assert!(wait >= FIRST_RETRY / 2);
            assert!(wait <= LONGEST_RETRY);
        }
        assert!(retry_wait(40) >= LONGEST_RETRY / 2);
    }

    #[test]
    fn a_full_disk_is_never_the_one_that_is_dropped() {
        let disk = |number: usize, used_percent| FilesystemFacts {
            mount: format!("/{number}"),
            fs_type: "ext4".to_string(),
            size_bytes: 100,
            used_bytes: 0,
            available_bytes: 100,
            used_percent,
            inode_used_percent: None,
        };
        // Many that are equally empty come before the only one that matters.
        let mut all: Vec<_> = (0..150).map(|number| disk(number, 0.0)).collect();
        all.push(disk(150, 80.0));
        let kept = fullest(all);
        assert_eq!(kept.len(), MAX_FILESYSTEMS);
        assert_eq!(kept[0].mount, "/0");
        assert_eq!(kept.last().expect("a disk").mount, "/150");
    }

    #[test]
    fn minutes_hold_minimum_average_and_maximum() {
        let mut builder = MinuteBuilder::default();
        for (second, value) in [(0, 10.0), (20, 30.0), (40, 20.0), (60, 5.0)] {
            builder.add(second * 1_000, &cpu(), value);
        }
        builder.add(1_000, &cpu(), f64::NAN);
        let block = builder.build(0, 2 * MINUTE_MS);
        assert_eq!(block.minutes[0].rows, [Summary(0, 10.0, 20.0, 30.0, 3)]);
        assert_eq!(block.minutes[1].rows, [Summary(0, 5.0, 5.0, 5.0, 1)]);
        assert_eq!(block.to_ms, 2 * MINUTE_MS);
    }

    #[test]
    fn a_long_stretch_is_cut_where_the_next_block_starts() {
        let mut builder = MinuteBuilder::default();
        for minute in 0..200 {
            builder.add(minute * MINUTE_MS, &cpu(), 1.0);
        }
        let block = builder.build(0, 200 * MINUTE_MS);
        assert_eq!(block.minutes.len(), MAX_MINUTES_PER_BATCH);
        assert_eq!(block.to_ms, 120 * MINUTE_MS);
    }

    #[test]
    fn a_report_that_is_too_large_loses_its_newest_minutes_first() {
        // Digits that gzip can't shrink.
        let mut seed = 1_u64;
        let mut noise = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            f64::from(u32::try_from(seed >> 33).unwrap_or(0))
        };
        let series: Vec<SeriesDef> = (0..500)
            .map(|index| SeriesDef {
                key: format!("s{index}"),
                ..cpu()
            })
            .collect();
        let mut builder = MinuteBuilder::default();
        for minute in 0..120 {
            for entry in &series {
                let base = noise();
                builder.add_summary(
                    minute * MINUTE_MS,
                    entry,
                    base,
                    base + noise(),
                    base + 1e10 + noise(),
                    40,
                );
            }
        }
        let batch = Batch {
            agent_version: "test".to_string(),
            sent_at_ms: 121 * MINUTE_MS,
            fast: None,
            slow: None,
            minutes: Some(builder.build(0, 120 * MINUTE_MS)),
            pace: None,
            trusts: Vec::new(),
        };
        assert!(pack(&batch).expect("pack").len() > MAX_BODY_BYTES);
        let (batch, body) = pack_within_limit(batch).expect("fits after cutting");
        assert!(body.len() <= MAX_BODY_BYTES);
        batch.validate().expect("still valid");
        let block = batch.minutes.expect("minutes");
        assert_eq!(block.from_ms, 0);
        assert_eq!(
            block.to_ms,
            i64::try_from(block.minutes.len()).expect("count") * MINUTE_MS
        );
    }
}
