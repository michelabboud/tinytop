//! Requests and replies, version 1.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::limits::{
    DEFAULT_FAST_SECONDS, DEFAULT_SLOW_SECONDS, MAX_FAST_SECONDS, MAX_FILESYSTEMS, MAX_GPUS,
    MAX_MINUTES_PER_BATCH, MAX_PINS, MAX_PROCESSES, MAX_ROWS_PER_BATCH, MAX_SERIES,
    MAX_SLOW_SECONDS, MAX_TEXT_BYTES, MIN_FAST_SECONDS, MIN_SLOW_SECONDS, MINUTE_MS,
};

pub const PROTOCOL_VERSION: u32 = 1;
pub const PATH_IDENTITY: &str = "/ingest/v1/identity";
pub const PATH_JOIN: &str = "/ingest/v1/join";
pub const PATH_BATCH: &str = "/ingest/v1/batch";
/// The name in the certificate of every hub that uses its own authority. The
/// machine checks this name and connects to whatever address it was given.
pub const PINNED_HUB_NAME: &str = "tinytop-hub.internal";

/// Error codes in [`ErrorReply`]. A machine acts on the code, a person reads
/// the message.
pub mod error_code {
    /// The token is unknown or was revoked. Join again.
    pub const NOT_AUTHORIZED: &str = "notAuthorized";
    /// The join code is wrong, used or expired.
    pub const BAD_CODE: &str = "badCode";
    /// The request breaks a rule. Sending it again won't help.
    pub const BAD_REQUEST: &str = "badRequest";
    pub const TOO_LARGE: &str = "tooLarge";
    pub const TOO_MANY: &str = "tooManyRequests";
    pub const INTERNAL: &str = "internal";
}

/// Who the hub is. Sent before the machine trusts it, so it holds no secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityReply {
    pub app: String,
    pub protocols: Vec<u32>,
    /// The hub's own certificate authority as hexadecimal DER, or `None` with a
    /// public certificate. The join line holds the SHA-256 of these bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRequest {
    pub code: String,
    pub agent_version: String,
    pub hostname: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinReply {
    pub machine_id: String,
    /// The name the hub's owner gave this machine.
    pub machine_name: String,
    /// Valid only for sending this machine's data. Never log it.
    pub token: String,
}

/// How often to send. A suggestion: the machine applies its own minimum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pace {
    pub fast_seconds: u32,
    pub slow_seconds: u32,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            fast_seconds: DEFAULT_FAST_SECONDS,
            slow_seconds: DEFAULT_SLOW_SECONDS,
        }
    }
}

impl Pace {
    /// Within the protocol's limits, and never faster than `floor`.
    pub fn at_least(self, floor: Pace) -> Self {
        let fast = self
            .fast_seconds
            .clamp(MIN_FAST_SECONDS, MAX_FAST_SECONDS)
            .max(floor.fast_seconds)
            .min(MAX_FAST_SECONDS);
        let slow = self
            .slow_seconds
            .clamp(MIN_SLOW_SECONDS, MAX_SLOW_SECONDS)
            .max(floor.slow_seconds)
            .min(MAX_SLOW_SECONDS);
        Self {
            fast_seconds: fast,
            slow_seconds: slow.max(fast),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Unit {
    Percent,
    Celsius,
    BytesPerSecond,
    PerSecond,
    Rpm,
    Watt,
    Number,
    /// A unit from a newer machine. Shown without a unit.
    #[serde(other)]
    Unknown,
}

/// What one series is. Sent in the slow tier, because it hardly ever changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesDef {
    /// Stable name, for example `cpu.percent` or `temp:hwmon-coretemp-0-temp1`.
    pub key: String,
    pub unit: Unit,
    pub label: String,
    /// The sensor's own limits, when it reports them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critical: Option<f64>,
}

/// Numbers for the live view, sent every few seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FastSample {
    pub captured_at_ms: i64,
    /// Which catalog `values` refers to.
    pub catalog_id: String,
    pub uptime_seconds: u64,
    /// One value per catalog entry, by position. `None` means no reading. May
    /// be shorter than the catalog: the rest has no reading.
    pub values: Vec<Option<f64>>,
    /// Only when the machine's owner turned it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processes: Option<Vec<ProcessLine>>,
}

/// Name, CPU and memory. There is deliberately no command line and no user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessLine {
    pub name: String,
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub rss_bytes: u64,
}

/// Facts that change rarely, sent every few minutes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlowSample {
    pub captured_at_ms: i64,
    /// Any text that changes when `catalog` changes.
    pub catalog_id: String,
    pub catalog: Vec<SeriesDef>,
    pub hostname: String,
    pub platform: String,
    pub arch: String,
    pub distro: String,
    pub kernel: String,
    /// `Linux`, `WSL`, `Windows` or `macOS`.
    pub runtime: String,
    pub cores: u32,
    pub memory_total_bytes: u64,
    pub swap_total_bytes: u64,
    #[serde(default)]
    pub gpus: Vec<GpuFacts>,
    pub filesystems: Vec<FilesystemFacts>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuFacts {
    pub id: String,
    pub vendor: String,
    pub name: String,
    pub driver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_total_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesystemFacts {
    /// The mount path, or a neutral name like `disk 3fa9c1` when the owner hides
    /// paths.
    pub mount: String,
    pub fs_type: String,
    pub size_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inode_used_percent: Option<f64>,
}

/// One series over one minute, written as `[series, min, average, max, count]`.
///
/// Unlike everything else here it can't grow: a reader refuses a list that is
/// longer than it knows. A sixth number needs a new protocol version.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Summary(pub u32, pub f64, pub f64, pub f64, pub u32);

impl Summary {
    pub fn series(&self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Minute {
    pub start_ms: i64,
    pub rows: Vec<Summary>,
}

/// Finished minutes, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MinuteBlock {
    /// The block speaks for every minute from here…
    pub from_ms: i64,
    /// …up to here, not included. A minute that is missing in between has no
    /// data on the machine either.
    pub to_ms: i64,
    /// What the rows' series numbers mean. History can hold a sensor that the
    /// current catalog no longer has, so a block carries its own list.
    pub series: Vec<SeriesDef>,
    pub minutes: Vec<Minute>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub agent_version: String,
    /// The machine's clock at the moment of sending.
    pub sent_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast: Option<FastSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slow: Option<SlowSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<MinuteBlock>,
    /// The intervals the machine keeps to, its own minimum included. The hub
    /// judges silence by them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pace: Option<Pace>,
    /// Fingerprints of the hub authorities this machine accepts. Lets a hub know
    /// when every machine is ready for a new one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trusts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchReply {
    pub pace: Pace,
    /// Start of the first minute the hub still wants.
    pub next_minute_ms: i64,
    /// The hub needs the slow facts with the next batch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub want_slow: bool,
    /// Every hub authority to accept from now on, as hexadecimal DER. Sent only
    /// when the machine's `trusts` differ, for example before the hub changes to
    /// a new one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authorities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorReply {
    pub error: String,
    pub message: String,
}

/// Characters that change how the text around them looks: control characters,
/// and the ones that reverse the reading direction, which can make a name look
/// like another one.
pub fn is_deceptive(character: char) -> bool {
    character.is_control() || matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn check_text(what: &str, text: &str) -> Result<(), String> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!("{what} is longer than {MAX_TEXT_BYTES} bytes"));
    }
    if text.chars().any(is_deceptive) {
        return Err(format!(
            "{what} holds a control character or changes the reading direction"
        ));
    }
    Ok(())
}

fn check_count(what: &str, count: usize, most: usize) -> Result<(), String> {
    if count > most {
        return Err(format!("{count} {what}, at most {most} are allowed"));
    }
    Ok(())
}

fn check_series(series: &[SeriesDef]) -> Result<(), String> {
    check_count("series", series.len(), MAX_SERIES)?;
    let mut seen = HashSet::with_capacity(series.len());
    for entry in series {
        if entry.key.is_empty() {
            return Err("a series has no key".to_string());
        }
        check_text("a series key", &entry.key)?;
        check_text("a series label", &entry.label)?;
        if !seen.insert(entry.key.as_str()) {
            return Err(format!("the series {} is listed twice", entry.key));
        }
    }
    Ok(())
}

impl Pace {
    fn validate(self) -> Result<(), String> {
        if !(MIN_FAST_SECONDS..=MAX_FAST_SECONDS).contains(&self.fast_seconds)
            || !(MIN_SLOW_SECONDS..=MAX_SLOW_SECONDS).contains(&self.slow_seconds)
        {
            return Err("the pace is outside the allowed range".to_string());
        }
        Ok(())
    }
}

impl SlowSample {
    fn validate(&self) -> Result<(), String> {
        check_text("catalogId", &self.catalog_id)?;
        check_series(&self.catalog)?;
        for (what, text) in [
            ("hostname", &self.hostname),
            ("platform", &self.platform),
            ("arch", &self.arch),
            ("distro", &self.distro),
            ("kernel", &self.kernel),
            ("runtime", &self.runtime),
        ] {
            check_text(what, text)?;
        }
        check_count("GPUs", self.gpus.len(), MAX_GPUS)?;
        for gpu in &self.gpus {
            for text in [&gpu.id, &gpu.vendor, &gpu.name, &gpu.driver] {
                check_text("a GPU field", text)?;
            }
        }
        check_count("file systems", self.filesystems.len(), MAX_FILESYSTEMS)?;
        for filesystem in &self.filesystems {
            check_text("a mount path", &filesystem.mount)?;
            check_text("a file system type", &filesystem.fs_type)?;
        }
        Ok(())
    }
}

impl FastSample {
    fn validate(&self) -> Result<(), String> {
        check_text("catalogId", &self.catalog_id)?;
        check_count("values", self.values.len(), MAX_SERIES)?;
        if let Some(processes) = &self.processes {
            check_count("processes", processes.len(), MAX_PROCESSES)?;
            for process in processes {
                check_text("a program name", &process.name)?;
            }
        }
        Ok(())
    }
}

impl MinuteBlock {
    fn validate(&self, sent_at_ms: i64) -> Result<(), String> {
        check_series(&self.series)?;
        check_count("minutes", self.minutes.len(), MAX_MINUTES_PER_BATCH)?;
        if self.from_ms % MINUTE_MS != 0 || self.to_ms % MINUTE_MS != 0 {
            return Err("a block must start and end on a whole minute".to_string());
        }
        if self.from_ms < 0 || self.to_ms <= self.from_ms {
            return Err("a block must end after it starts".to_string());
        }
        if self.to_ms > sent_at_ms {
            return Err("a block must not hold unfinished minutes".to_string());
        }
        let rows = self.minutes.iter().map(|minute| minute.rows.len()).sum();
        check_count("rows", rows, MAX_ROWS_PER_BATCH)?;
        let mut previous = None;
        for minute in &self.minutes {
            let start = minute.start_ms;
            if start % MINUTE_MS != 0 || start < self.from_ms || start >= self.to_ms {
                return Err("a minute lies outside its block".to_string());
            }
            if previous.is_some_and(|previous| start <= previous) {
                return Err("minutes must be in order and not repeat".to_string());
            }
            previous = Some(start);
            check_count("rows in a minute", minute.rows.len(), MAX_SERIES)?;
            let mut seen = vec![false; self.series.len()];
            for row in &minute.rows {
                match seen.get_mut(row.series()) {
                    None => return Err("a row names a series that is not listed".to_string()),
                    Some(true) => return Err("a series appears twice in a minute".to_string()),
                    Some(slot) => *slot = true,
                }
                let Summary(_, min, average, max, count) = *row;
                // JSON can't carry NaN or infinity, but a huge exponent parses
                // to infinity on some readers.
                if ![min, average, max].iter().all(|value| value.is_finite()) {
                    return Err("a row holds a value that is not a number".to_string());
                }
                if count == 0 || min > average || average > max {
                    return Err("a row's minimum, average and maximum don't fit".to_string());
                }
            }
        }
        Ok(())
    }
}

impl Batch {
    /// Every rule a batch must follow. The hub checks it on arrival, and tests
    /// use it to prove that the sending side never breaks one.
    pub fn validate(&self) -> Result<(), String> {
        check_text("agentVersion", &self.agent_version)?;
        check_count("pins", self.trusts.len(), MAX_PINS)?;
        for pin in &self.trusts {
            check_text("a pin", pin)?;
        }
        if self.sent_at_ms <= 0 {
            return Err("sentAtMs must be a time".to_string());
        }
        if let Some(pace) = self.pace {
            pace.validate()?;
        }
        if let Some(fast) = &self.fast {
            fast.validate()?;
        }
        if let Some(slow) = &self.slow {
            slow.validate()?;
        }
        if let Some(minutes) = &self.minutes {
            minutes.validate(self.sent_at_ms)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_BATCH: &str = include_str!("../samples/v1/batch.json");
    const SAMPLE_REPLY: &str = include_str!("../samples/v1/batch-reply.json");
    const SAMPLE_JOIN: &str = include_str!("../samples/v1/join.json");
    const SAMPLE_JOIN_REPLY: &str = include_str!("../samples/v1/join-reply.json");
    const SAMPLE_IDENTITY: &str = include_str!("../samples/v1/identity-reply.json");

    fn same_json<T: Serialize + for<'de> Deserialize<'de>>(sample: &str) -> T {
        let expected: serde_json::Value = serde_json::from_str(sample).expect("sample is JSON");
        let parsed: T = serde_json::from_str(sample).expect("sample fits the type");
        assert_eq!(serde_json::to_value(&parsed).expect("serialize"), expected);
        parsed
    }

    fn sample_batch() -> Batch {
        serde_json::from_str(SAMPLE_BATCH).expect("sample batch")
    }

    /// The sample files are the contract. A change that breaks one of them is a
    /// change of protocol version, not a change of the sample.
    #[test]
    fn the_sample_files_are_the_format() {
        let batch: Batch = same_json(SAMPLE_BATCH);
        batch.validate().expect("the sample is valid");
        let _: BatchReply = same_json(SAMPLE_REPLY);
        let _: JoinRequest = same_json(SAMPLE_JOIN);
        let _: JoinReply = same_json(SAMPLE_JOIN_REPLY);
        let _: IdentityReply = same_json(SAMPLE_IDENTITY);
    }

    #[test]
    fn fields_and_units_from_a_newer_side_are_accepted() {
        let mut value: serde_json::Value = serde_json::from_str(SAMPLE_BATCH).expect("json");
        value["somethingNew"] = serde_json::json!({ "a": 1 });
        value["slow"]["somethingNew"] = serde_json::json!(true);
        value["slow"]["catalog"][0]["unit"] = serde_json::json!("furlongs");
        let batch: Batch = serde_json::from_value(value).expect("still a batch");
        assert_eq!(batch.slow.expect("slow").catalog[0].unit, Unit::Unknown);
    }

    /// Every other type accepts more fields. This one doesn't, so an added number
    /// would make every older hub refuse the whole history.
    #[test]
    fn a_summary_has_exactly_five_numbers() {
        let read = |text: &str| serde_json::from_str::<Summary>(text);
        assert!(read("[0, 1.0, 2.0, 3.0, 4]").is_ok());
        assert!(read("[0, 1.0, 2.0, 3.0, 4, 5.0]").is_err());
        assert!(read("[0, 1.0, 2.0, 3.0]").is_err());
    }

    #[test]
    fn a_minimum_from_a_changed_file_stays_within_the_limits() {
        let floor = Pace {
            fast_seconds: u32::MAX,
            slow_seconds: u32::MAX,
        };
        let pace = Pace::default().at_least(floor);
        pace.validate().expect("a pace that a hub accepts");
    }

    #[test]
    fn a_command_line_has_nowhere_to_go() {
        let mut value: serde_json::Value = serde_json::from_str(SAMPLE_BATCH).expect("json");
        value["fast"]["processes"][0]["command"] = serde_json::json!("program --password hunter2");
        let batch: Batch = serde_json::from_value(value).expect("batch");
        let sent_on = serde_json::to_string(&batch).expect("json");
        assert!(!sent_on.contains("hunter2"));
    }

    #[test]
    fn refuses_what_breaks_a_rule() {
        type Change = fn(&mut Batch);
        let changes: Vec<(&str, Change)> = vec![
            ("too many series", |batch| {
                let slow = batch.slow.as_mut().expect("slow");
                let entry = slow.catalog[0].clone();
                slow.catalog = (0..=MAX_SERIES)
                    .map(|index| SeriesDef {
                        key: format!("s{index}"),
                        ..entry.clone()
                    })
                    .collect();
            }),
            ("a series twice", |batch| {
                let slow = batch.slow.as_mut().expect("slow");
                slow.catalog[1].key = slow.catalog[0].key.clone();
            }),
            ("long text", |batch| {
                batch.slow.as_mut().expect("slow").hostname = "h".repeat(MAX_TEXT_BYTES + 1);
            }),
            ("a control character", |batch| {
                batch.slow.as_mut().expect("slow").hostname = "a\u{1b}[31mb".to_string();
            }),
            ("a changed reading direction", |batch| {
                batch.slow.as_mut().expect("slow").catalog[0].label = "a\u{202e}b".to_string();
            }),
            ("a pace in the wrong unit", |batch| {
                batch.pace = Some(Pace {
                    fast_seconds: 5_000,
                    slow_seconds: 300,
                });
            }),
            ("a pace that never ends", |batch| {
                batch.pace = Some(Pace {
                    fast_seconds: 5,
                    slow_seconds: u32::MAX,
                });
            }),
            ("an unfinished minute", |batch| {
                batch.minutes.as_mut().expect("minutes").to_ms =
                    batch.sent_at_ms + 2 * MINUTE_MS - batch.sent_at_ms % MINUTE_MS;
            }),
            ("a block backwards", |batch| {
                let block = batch.minutes.as_mut().expect("minutes");
                block.to_ms = block.from_ms;
            }),
            ("a minute outside the block", |batch| {
                let block = batch.minutes.as_mut().expect("minutes");
                block.minutes[0].start_ms = block.to_ms;
            }),
            ("a repeated minute", |batch| {
                let block = batch.minutes.as_mut().expect("minutes");
                let first = block.minutes[0].clone();
                block.minutes.insert(1, first);
            }),
            ("a series that is not listed", |batch| {
                batch.minutes.as_mut().expect("minutes").minutes[0].rows[0].0 = 99;
            }),
            ("a minimum above the average", |batch| {
                let row = &mut batch.minutes.as_mut().expect("minutes").minutes[0].rows[0];
                row.1 = row.2 + 1.0;
            }),
            ("infinity", |batch| {
                batch.minutes.as_mut().expect("minutes").minutes[0].rows[0].3 = f64::INFINITY;
            }),
            ("no samples", |batch| {
                batch.minutes.as_mut().expect("minutes").minutes[0].rows[0].4 = 0;
            }),
        ];
        for (what, change) in changes {
            let mut batch = sample_batch();
            change(&mut batch);
            assert!(batch.validate().is_err(), "{what} must be refused");
        }
    }

    #[test]
    fn a_machine_never_sends_faster_than_its_own_minimum() {
        let floor = Pace {
            fast_seconds: 10,
            slow_seconds: 600,
        };
        let eager = Pace {
            fast_seconds: 0,
            slow_seconds: 0,
        };
        assert_eq!(eager.at_least(floor), floor);
        let calm = Pace {
            fast_seconds: 60,
            slow_seconds: 3_600,
        };
        assert_eq!(calm.at_least(floor), calm);
        // The slow tier is never sent more often than the fast one.
        let odd = Pace {
            fast_seconds: 900,
            slow_seconds: 30,
        };
        assert_eq!(odd.at_least(Pace::default()).slow_seconds, 900);
    }
}
