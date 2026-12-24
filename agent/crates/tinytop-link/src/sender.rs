//! The sending loop: what to put in each request, and what to do when the hub
//! doesn't answer.
//!
//! It keeps no queue. A minute that could not be sent is still in the machine's
//! own history, and the hub says where to continue.

use std::{
    collections::HashSet,
    future::Future,
    path::PathBuf,
    time::{Duration, Instant},
};

use reqwest::Certificate;
use tokio::sync::watch;

use crate::{
    Batch, BatchReply, FastSample, FilesystemFacts, GpuFacts, Minute, MinuteBlock, Pace,
    ProcessLine, SeriesDef, SlowSample, Summary, Unit,
    client::{HubClient, LinkError, pack},
    error_code, from_hex,
    limits::{
        MAX_BODY_BYTES, MAX_FILESYSTEMS, MAX_GPUS, MAX_MINUTES_PER_BATCH, MAX_PINS, MAX_PROCESSES,
        MAX_ROWS_PER_BATCH, MAX_SERIES, MAX_TEXT_BYTES, MINUTE_MS,
    },
    sha256,
    state::LinkState,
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
/// After the history could not be read.
const HISTORY_RETRY: Duration = Duration::from_secs(300);
const DISK_KEY_PREFIX: &str = "disk.percent:";
const CATALOG_ID_CHARS: usize = 16;
const NEUTRAL_NAME_CHARS: usize = 6;
const FITTING_MARK_CHARS: usize = 12;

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
    /// `None` when there is no sample yet.
    fn reading(&mut self) -> impl Future<Output = Option<Reading>> + Send;
    fn facts(&mut self) -> impl Future<Output = Option<Facts>> + Send;
    /// Finished minutes from `from_ms` up to `to_ms`, at most
    /// [`MAX_MINUTES_PER_BATCH`] of them. Set the block's `to_ms` to the end of
    /// what was really looked at, so that long empty stretches cost one request.
    fn minutes(
        &mut self,
        from_ms: i64,
        to_ms: i64,
    ) -> impl Future<Output = Result<MinuteBlock, String>> + Send;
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
    history_after: Option<Instant>,
    /// Minutes in one refill request, adjusted to what the hub manages.
    refill_minutes: usize,
    /// The hub refused a report that also held history. Until a block gets
    /// through, history travels alone, so that it is clear what is refused.
    history_goes_alone: bool,
    /// The hub refuses this one minute whatever comes with it, so it is left out.
    refused_minute_ms: Option<i64>,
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

/// The text itself, or a shorter one that is still different for every long text.
/// The hub refuses a whole report over one text that is too long.
fn fitting(text: String, most_bytes: usize) -> String {
    let has_control = text.chars().any(char::is_control);
    if text.len() <= most_bytes && !has_control {
        return text;
    }
    let mut mark = to_hex(&sha256(text.as_bytes()));
    mark.truncate(FITTING_MARK_CHARS);
    let mut short: String = text.chars().filter(|char| !char.is_control()).collect();
    let mut end = short.len().min(most_bytes.saturating_sub(mark.len() + 1));
    while !short.is_char_boundary(end) {
        end -= 1;
    }
    short.truncate(end);
    format!("{short}~{mark}")
}

fn fit(text: &mut String) {
    *text = fitting(std::mem::take(text), MAX_TEXT_BYTES);
}

/// Drops the emptiest file systems when there are more than a report may hold,
/// and keeps the order of the others.
fn fullest(mut filesystems: Vec<FilesystemFacts>) -> Vec<FilesystemFacts> {
    if filesystems.len() > MAX_FILESYSTEMS {
        let mut used: Vec<f64> = filesystems.iter().map(|disk| disk.used_percent).collect();
        used.sort_by(|a, b| b.total_cmp(a));
        let least = used[MAX_FILESYSTEMS - 1];
        // Several can be exactly as full as the last one that fits.
        filesystems.retain(|disk| disk.used_percent.total_cmp(&least).is_ge());
        filesystems.truncate(MAX_FILESYSTEMS);
    }
    filesystems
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
            history_after: None,
            refill_minutes: MAX_MINUTES_PER_BATCH,
            history_goes_alone: false,
            refused_minute_ms: None,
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
        match LinkState::load(path)? {
            Some(mut saved) if saved.token == self.state.token => {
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
        if let Some((host, port)) = self.home.take() {
            (self.state.host, self.state.port) = (host, port);
            return;
        }
        let is_gone = matches!(error, LinkError::Unreachable(_) | LinkError::NotTrusted(_));
        if !is_gone
            || self.state.is_public()
            || self.failures < SEARCH_AFTER_FAILURES
            || Instant::now() < self.search_after
        {
            return;
        }
        self.search_after = Instant::now() + SEARCH_AGAIN;
        let Some((host, port)) = crate::discover::find(&self.state.pins()).await else {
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
        floor_minute(self.source.now_ms() - MINUTE_SETTLE_MS)
    }

    fn has_finished_minutes(&self) -> bool {
        self.history_after
            .is_none_or(|after| Instant::now() >= after)
            && self
                .next_minute_ms
                .is_some_and(|next| next < self.finished_until())
    }

    async fn exchange(&mut self) -> Result<(), LinkError> {
        if self.client.is_none() {
            // A new client also looks the address up again.
            self.client = Some(HubClient::connect(&self.state, &self.agent_version).await?);
        }
        // Fixed before the work starts: a report that becomes due while history
        // is being sent must still go out next.
        let was_live = Instant::now() >= self.next_fast;
        let batch = self.next_batch(was_live).await;
        let sent_catalog = batch.slow.as_ref().map(|slow| slow.catalog_id.clone());
        let (batch, body) = pack_within_limit(batch)?;
        let block = batch
            .minutes
            .as_ref()
            .map(|block| (block.from_ms, block.minutes.len()));
        let had_live = batch.fast.is_some();
        let Some(client) = &self.client else {
            return Err(LinkError::Local("no connection was made".to_string()));
        };
        let started = Instant::now();
        let reply = match client.send(body).await {
            Ok(reply) => reply,
            Err(error) => {
                let is_refused = matches!(&error, LinkError::Refused { code, .. }
                        if code == error_code::BAD_REQUEST || code == error_code::TOO_LARGE);
                if is_refused && let Some((from_ms, count)) = block {
                    self.after_refused_block(from_ms, count, had_live);
                }
                return Err(error);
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
        self.accept(reply, sent_catalog, was_live);
        Ok(())
    }

    /// Looks for the minute that the hub refuses, so that one bad minute doesn't
    /// hold up everything after it.
    fn after_refused_block(&mut self, from_ms: i64, count: usize, had_live: bool) {
        if had_live {
            self.history_goes_alone = true;
        } else if count > 1 {
            self.refill_minutes = count / 2;
        } else {
            self.refused_minute_ms = Some(from_ms);
        }
    }

    fn is_refilling(&self) -> bool {
        self.next_minute_ms
            .is_some_and(|next| self.finished_until() - next > REFILLING_MINUTES * MINUTE_MS)
    }

    async fn next_batch(&mut self, is_live_due: bool) -> Batch {
        let now = Instant::now();
        let mut batch = Batch {
            agent_version: self.agent_version.clone(),
            sent_at_ms: 0,
            fast: None,
            slow: None,
            minutes: None,
            pace: Some(self.pace),
            trusts: self.state.pins(),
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
            && let Some(from_ms) = self.next_minute_ms
        {
            let to_ms = self.finished_until();
            let block = if self.refused_minute_ms == Some(from_ms) {
                Ok(MinuteBuilder::default().build(from_ms, from_ms + MINUTE_MS))
            } else {
                self.source.minutes(from_ms, to_ms).await
            };
            batch.minutes = match block {
                Ok(mut block) if block.to_ms > from_ms && block.to_ms <= to_ms => {
                    keep_first(&mut block, self.refill_minutes);
                    Some(self.tidy_block(block))
                }
                Ok(_) | Err(_) => {
                    self.history_after = Some(Instant::now() + HISTORY_RETRY);
                    None
                }
            };
        }
        batch.sent_at_ms = self.source.now_ms();
        batch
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
        for series in &mut block.series {
            if let Some(mount) = series.key.strip_prefix(DISK_KEY_PREFIX) {
                let name = self.mount_name(mount);
                series.key = format!("{DISK_KEY_PREFIX}{name}");
                series.label = name;
            }
            fit(&mut series.key);
            fit(&mut series.label);
        }
        if block.series.len() > MAX_SERIES {
            block.series.truncate(MAX_SERIES);
            for minute in &mut block.minutes {
                minute.rows.retain(|row| row.series() < MAX_SERIES);
            }
        }
        for Minute { rows, .. } in &mut block.minutes {
            for row in rows {
                let unit = block
                    .series
                    .get(row.series())
                    .map_or(Unit::Unknown, |series| series.unit);
                let Summary(series, min, average, max, count) = *row;
                *row = Summary(
                    series,
                    rounded(min, unit),
                    rounded(average, unit),
                    rounded(max, unit),
                    count,
                );
            }
        }
        block
    }

    fn accept(&mut self, reply: BatchReply, sent_catalog: Option<String>, was_live: bool) {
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
        self.next_minute_ms = Some(reply.next_minute_ms);
        let not_saved = self.trust(reply.authorities).err();
        let behind = (self.finished_until() - reply.next_minute_ms).max(0) / MINUTE_MS;
        let now_ms = self.source.now_ms();
        self.status.send_modify(|status| {
            *status = LinkStatus {
                connected: true,
                last_success_ms: Some(now_ms),
                last_error: not_saved,
                revoked: false,
                pace: self.pace,
                minutes_behind: behind,
            };
        });
    }

    /// Replaces the accepted authorities. The list came over a connection that
    /// the current ones verified, so it is as trustworthy as they are.
    fn trust(&mut self, authorities: Vec<String>) -> Result<(), String> {
        let usable = !authorities.is_empty()
            && authorities.len() <= MAX_PINS
            && authorities.iter().all(|authority| {
                from_hex(authority).is_some_and(|der| Certificate::from_der(&der).is_ok())
            });
        // A hub with a public certificate has no authority to hand out.
        if !usable || self.state.is_public() || authorities == self.state.authorities {
            return Ok(());
        }
        let previous = std::mem::replace(&mut self.state.authorities, authorities);
        let accepted = self.state.authorities.clone();
        if let Err(error) = self.save(|saved| saved.authorities = accepted) {
            // Not saved means not trusted, so that the hub keeps waiting for
            // this machine instead of locking it out after a restart.
            self.state.authorities = previous;
            return Err(format!("the hub's new certificate was not saved: {error}"));
        }
        self.client = None;
        Ok(())
    }

    fn after_failure(&mut self, error: &LinkError) -> Duration {
        // Start over with a new connection and a fresh address look-up.
        self.client = None;
        self.next_fast = Instant::now();
        self.failures = self.failures.saturating_add(1);
        let revoked = matches!(error, LinkError::Refused { code, .. }
            if code == error_code::NOT_AUTHORIZED);
        self.status.send_modify(|status| {
            status.connected = false;
            status.revoked = revoked;
            status.last_error = Some(error.to_string());
        });
        match error {
            _ if revoked => REVOKED_RETRY,
            LinkError::TooMany { retry_after } => {
                retry_after.unwrap_or(TOO_MANY_RETRY).min(REVOKED_RETRY)
            }
            _ => retry_wait(self.failures),
        }
    }
}

/// Doubles up to a minute, then takes between half and all of that, so machines
/// that lost the hub together don't return together.
fn retry_wait(failures: u32) -> Duration {
    let exponent = failures.saturating_sub(1).min(6);
    let full = (FIRST_RETRY * 2_u32.pow(exponent)).min(LONGEST_RETRY);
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
