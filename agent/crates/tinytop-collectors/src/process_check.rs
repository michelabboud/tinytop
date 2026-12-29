//! Minimal process-presence checks, independent of ranked process telemetry.

use std::{
    ffi::OsStr,
    time::{Duration, Instant},
};

use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

const MAX_PROCESS_NAME_BYTES: usize = 255;
const LINUX_COMM_MAX_BYTES: usize = 15;
#[cfg(target_os = "linux")]
const MAX_PROC_MOUNTS_BYTES: u64 = 64 * 1024;

/// A selector names exactly one PID or executable basename, never a command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessSelector {
    Pid(u32),
    Name(String),
}

impl ProcessSelector {
    pub fn parse(target: &str) -> Result<Self, &'static str> {
        if let Some(raw) = target.strip_prefix("pid:") {
            return raw
                .parse::<u32>()
                .ok()
                .filter(|pid| *pid > 0 && raw.bytes().all(|byte| byte.is_ascii_digit()))
                .map(Self::Pid)
                .ok_or("invalid_process_pid");
        }
        let name = target.strip_prefix("name:").unwrap_or(target);
        if name.is_empty()
            || name.len() > MAX_PROCESS_NAME_BYTES
            || name.trim() != name
            || name
                .chars()
                .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?'))
            || matches!(name, "." | "..")
        {
            return Err("invalid_process_name");
        }
        Ok(Self::Name(name.to_owned()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessPresence {
    Present,
    Missing,
    Ambiguous,
    Inaccessible,
    NotRunning,
    TimedOut,
    Unsupported,
}

/// Reads no CPU, memory, command line, environment, open files or task telemetry.
/// Name checks enumerate identities to detect ambiguous matches; PID checks ask
/// sysinfo to refresh that PID only. Run this synchronous OS call off the async
/// executor. Its caller must bound outstanding workers as OS calls cannot be
/// forcibly cancelled by dropping an async timeout.
pub fn check_process(selector: &ProcessSelector, budget: Duration) -> ProcessPresence {
    if !sysinfo::IS_SUPPORTED_SYSTEM {
        return ProcessPresence::Unsupported;
    }
    let started = Instant::now();
    if budget.is_zero() {
        return ProcessPresence::TimedOut;
    }
    let mut system = System::new();
    let refresh = ProcessRefreshKind::nothing()
        .with_exe(UpdateKind::OnlyIfNotSet)
        .without_tasks();
    match selector {
        ProcessSelector::Pid(pid) => {
            let pids = [Pid::from_u32(*pid)];
            system.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, refresh);
        }
        ProcessSelector::Name(_) => {
            system.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh);
        }
    }
    if started.elapsed() >= budget {
        return ProcessPresence::TimedOut;
    }
    // hidepid can omit processes entirely; absence and uniqueness cannot be
    // established by enumerating a process table with restricted visibility.
    #[cfg(target_os = "linux")]
    let restricted = matches!(selector, ProcessSelector::Name(_)) && restricted_proc_visibility();
    #[cfg(not(target_os = "linux"))]
    let restricted = false;
    let mut matched = 0;
    let mut stopped = false;
    let mut inaccessible = false;
    for (pid, process) in system.processes() {
        if started.elapsed() >= budget {
            return ProcessPresence::TimedOut;
        }
        let selected = match selector {
            ProcessSelector::Pid(expected) => pid.as_u32() == *expected,
            ProcessSelector::Name(expected) => {
                let name = exact_name(process.name(), process.exe());
                if name.is_empty() {
                    inaccessible = true;
                    continue;
                }
                // Linux truncates comm at 15 bytes. An unreadable executable
                // cannot disprove a match against a longer configured name.
                if cfg!(target_os = "linux")
                    && process.name().len() >= LINUX_COMM_MAX_BYTES
                    && process.exe().is_none()
                    && expected.starts_with(name.to_string_lossy().as_ref())
                {
                    inaccessible = true;
                }
                same_name(name, OsStr::new(expected))
            }
        };
        if selected {
            matched += 1;
            if matched > 1 {
                return ProcessPresence::Ambiguous;
            }
            stopped = matches!(
                process.status(),
                ProcessStatus::Zombie | ProcessStatus::Stop | ProcessStatus::Tracing
            );
        }
    }
    if inaccessible || restricted {
        return ProcessPresence::Inaccessible;
    }
    match matched {
        1 if stopped => ProcessPresence::NotRunning,
        1 => ProcessPresence::Present,
        _ => {
            // A PID may exist but be unreadable (for example /proc hidepid).
            #[cfg(target_os = "linux")]
            if let ProcessSelector::Pid(pid) = selector {
                match std::fs::metadata(format!("/proc/{pid}")) {
                    Ok(_) => return ProcessPresence::Inaccessible,
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return ProcessPresence::Inaccessible;
                    }
                    Err(_) => {}
                }
            }
            if system.processes().is_empty() && matches!(selector, ProcessSelector::Name(_)) {
                ProcessPresence::Inaccessible
            } else {
                ProcessPresence::Missing
            }
        }
    }
}

fn same_name(actual: &OsStr, expected: &OsStr) -> bool {
    if cfg!(target_os = "windows") {
        actual
            .to_string_lossy()
            .eq_ignore_ascii_case(&expected.to_string_lossy())
    } else {
        actual == expected
    }
}

fn exact_name<'a>(name: &'a OsStr, path: Option<&'a std::path::Path>) -> &'a OsStr {
    if let Some(file) = path.and_then(std::path::Path::file_name) {
        let raw_file = file.to_str().unwrap_or_default();
        let raw_file = raw_file.strip_suffix(" (deleted)").unwrap_or(raw_file);
        if name.is_empty()
            || (cfg!(target_os = "linux")
                && name.len() >= LINUX_COMM_MAX_BYTES
                && raw_file.starts_with(name.to_str().unwrap_or("\0")))
        {
            return OsStr::new(raw_file);
        }
    }
    name
}

#[cfg(target_os = "linux")]
fn restricted_proc_visibility() -> bool {
    use std::io::Read;
    let Ok(file) = std::fs::File::open("/proc/mounts") else {
        return true;
    };
    let mut mounts = String::new();
    if file
        .take(MAX_PROC_MOUNTS_BYTES + 1)
        .read_to_string(&mut mounts)
        .is_err()
        || mounts.len() as u64 > MAX_PROC_MOUNTS_BYTES
    {
        return true;
    }
    mounts.lines().any(|line| {
        let mut fields = line.split_whitespace();
        let _source = fields.next();
        if fields.next() != Some("/proc") {
            return false;
        }
        let _filesystem = fields.next();
        fields.next().is_some_and(|options| {
            options.split(',').any(|option| {
                option
                    .strip_prefix("hidepid=")
                    .is_some_and(|value| value != "0" && value != "off")
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selector_is_exact_and_cannot_be_a_command_or_wildcard() {
        assert_eq!(
            ProcessSelector::parse("pid:42"),
            Ok(ProcessSelector::Pid(42))
        );
        assert_eq!(
            ProcessSelector::parse("name:Google Chrome"),
            Ok(ProcessSelector::Name("Google Chrome".into()))
        );
        for invalid in [
            "",
            "pid:0",
            "pid:-1",
            "pid:+1",
            "pid:4294967296",
            "name:",
            "worker*",
            "app?",
            "../app",
            "app\n",
            "C:\\app.exe",
        ] {
            assert!(ProcessSelector::parse(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn targeted_pid_finds_this_process_without_telemetry_sampling() {
        if sysinfo::IS_SUPPORTED_SYSTEM {
            assert_eq!(
                check_process(
                    &ProcessSelector::Pid(std::process::id()),
                    Duration::from_secs(10)
                ),
                ProcessPresence::Present
            );
        }
    }

    #[test]
    fn expired_budget_never_reports_success() {
        if sysinfo::IS_SUPPORTED_SYSTEM {
            assert_eq!(
                check_process(&ProcessSelector::Pid(std::process::id()), Duration::ZERO),
                ProcessPresence::TimedOut
            );
        }
    }

    #[test]
    fn process_identity_is_never_sanitized_into_another_name() {
        assert!(!same_name(
            exact_name(OsStr::new(" worker"), None),
            OsStr::new("worker")
        ));
        assert!(!same_name(
            exact_name(OsStr::new("worker\n"), None),
            OsStr::new("worker")
        ));
    }

    #[test]
    fn absent_exact_name_does_not_match_a_substring_of_this_process() {
        if sysinfo::IS_SUPPORTED_SYSTEM {
            assert!(matches!(
                check_process(
                    &ProcessSelector::Name("tinytop-absence-739852-check".into()),
                    Duration::from_secs(10)
                ),
                ProcessPresence::Missing | ProcessPresence::Inaccessible
            ));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn multiple_exact_process_names_are_ambiguous() {
        struct Children(Vec<std::process::Child>);
        impl Drop for Children {
            fn drop(&mut self) {
                for child in &mut self.0 {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
        let _children = Children(
            (0..2)
                .map(|_| {
                    std::process::Command::new("/bin/sleep")
                        .arg("30")
                        .spawn()
                        .unwrap()
                })
                .collect(),
        );
        assert_eq!(
            check_process(
                &ProcessSelector::Name("sleep".into()),
                Duration::from_secs(10)
            ),
            ProcessPresence::Ambiguous
        );
    }
}
