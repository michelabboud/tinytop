//! `tinytop hub join|adopt|status|set|leave`.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use tinytop_link::{
    JoinLine, client,
    limits::{MAX_FAST_SECONDS, MIN_FAST_SECONDS},
    state::{LinkLock, LinkState},
};
use tinytop_store::database_path_from_url;

use crate::{
    default_sqlite_url,
    hub_link::{
        HubPaths, SavedStatus, legacy_is_shared, legacy_link_path, legacy_owner, link_path,
        load_link, mark_scoped, scoped_link_path, status_path, write_legacy_owner,
    },
    normalize_sqlite_url, require_value,
    settings_token::is_memory_url,
};

/// In place of the join line: read it from standard input, so that its code is
/// neither in the shell's history nor in the list of running programs.
const READ_LINE: &str = "-";
/// Longer than any join line.
const MAX_LINE_BYTES: u64 = 4 * 1024;

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Default)]
struct Options {
    line: Option<String>,
    sqlite_url: Option<String>,
    processes: Option<bool>,
    hide_mounts: Option<bool>,
    fastest: Option<u32>,
    replace: bool,
    json: bool,
}

fn switch(option: &str, value: &str, on: &str, off: &str) -> Outcome<bool> {
    if value == on {
        Ok(true)
    } else if value == off {
        Ok(false)
    } else {
        Err(format!("{option} must be {on} or {off} (got {value:?})").into())
    }
}

fn parse(command: &str, args: &[String]) -> Outcome<Options> {
    let mut options = Options::default();
    let mut index = 0;
    while index < args.len() {
        let argument = args[index].as_str();
        let takes_settings = matches!(command, "join" | "set");
        index += match argument {
            "--sqlite" => {
                let value = require_value(args, index, "--sqlite")?;
                options.sqlite_url = Some(normalize_sqlite_url(&value)?);
                2
            }
            "--json" => {
                options.json = true;
                1
            }
            "--processes" if takes_settings => {
                let value = require_value(args, index, "--processes")?;
                options.processes = Some(switch("--processes", &value, "on", "off")?);
                2
            }
            "--mounts" if takes_settings => {
                let value = require_value(args, index, "--mounts")?;
                options.hide_mounts = Some(switch("--mounts", &value, "hide", "show")?);
                2
            }
            "--fastest" if command == "set" => {
                let value = require_value(args, index, "--fastest")?;
                let seconds = value
                    .parse()
                    .ok()
                    .filter(|seconds| (MIN_FAST_SECONDS..=MAX_FAST_SECONDS).contains(seconds))
                    .ok_or_else(|| {
                        format!("--fastest must be {MIN_FAST_SECONDS} to {MAX_FAST_SECONDS} seconds (got {value:?})")
                    })?;
                options.fastest = Some(seconds);
                2
            }
            "--replace" if command == "join" => {
                options.replace = true;
                1
            }
            line if command == "join"
                && options.line.is_none()
                && (line == READ_LINE || !line.starts_with('-')) =>
            {
                options.line = Some(line.to_string());
                1
            }
            other => return Err(format!("unknown hub {command} option: {other}").into()),
        };
    }
    Ok(options)
}

impl Options {
    fn apply(&self, link: &mut LinkState) {
        if let Some(on) = self.processes {
            link.send_processes = on;
        }
        if let Some(hide) = self.hide_mounts {
            link.hide_mounts = hide;
        }
        if let Some(seconds) = self.fastest {
            link.floor.fast_seconds = seconds;
        }
    }

    fn database_url(&self) -> Outcome<String> {
        match &self.sqlite_url {
            Some(url) => Ok(url.clone()),
            None => default_sqlite_url(),
        }
    }

    fn print(&self, document: &Value, text: &str) -> Outcome<()> {
        if self.json {
            println!("{}", serde_json::to_string_pretty(document)?);
        } else {
            println!("{text}");
        }
        Ok(())
    }
}

pub(crate) async fn run(args: &[String]) -> Outcome<()> {
    let usage = "usage: tinytop hub join|adopt|status|set|leave (see tinytop hub --help)";
    let Some((command, rest)) = args.split_first() else {
        return Err(usage.into());
    };
    if !matches!(
        command.as_str(),
        "join" | "adopt" | "status" | "set" | "leave"
    ) {
        return Err(usage.into());
    }
    let options = parse(command, rest)?;
    let url = options.database_url()?;
    if is_memory_url(&url) {
        return Err(
            "a database in memory has no folder to keep a hub link in: use --sqlite with a file"
                .into(),
        );
    }
    let database = HubPaths::new(&database_path_from_url(&url)?)?;
    match command.as_str() {
        "join" => join(&options, &database).await,
        "adopt" => adopt(&options, &database),
        "set" => set(&options, &database),
        "leave" => leave(&options, &database),
        _ => status(&options, &database),
    }
}

const NOT_JOINED: &str =
    "this machine has not joined a hub: run `tinytop hub join` with a line from the hub";
const LINK_CHANGED: &str = "the active hub link or credential changed while this command waited; no changes were made. Check `tinytop hub status`, then retry";

struct LockedLink {
    path: PathBuf,
    link: LinkState,
    _scoped: LinkLock,
    _legacy: LinkLock,
}

/// Every CLI mutation takes the legacy coordination lock before any scoped
/// lock. A sender only takes its own file lock and never takes them in reverse.
fn lock_selected(
    database: &HubPaths,
    expected: &Path,
    original: &LinkState,
) -> Outcome<LockedLink> {
    let legacy = legacy_link_path(database);
    let global_lock = LinkState::lock(&legacy)?;
    if link_path(database) != expected {
        return Err(LINK_CHANGED.into());
    }
    // All aliases share this lock, even while using different configured legacy
    // folders. It also serializes canonical joins against a legacy set/leave.
    let scoped_lock = LinkState::lock(&scoped_link_path(database))?;
    if link_path(database) != expected {
        return Err(LINK_CHANGED.into());
    }
    let link = load_link(expected, database)?.ok_or(NOT_JOINED)?;
    if link.token != original.token
        || link.machine_id != original.machine_id
        || link.name_salt != original.name_salt
    {
        return Err(LINK_CHANGED.into());
    }
    Ok(LockedLink {
        path: expected.to_path_buf(),
        link,
        _legacy: global_lock,
        _scoped: scoped_lock,
    })
}

/// The join line from the arguments, or from standard input.
fn read_line(given: &str) -> Outcome<JoinLine> {
    if given != READ_LINE {
        return Ok(given.parse()?);
    }
    let mut text = String::new();
    std::io::stdin()
        .take(MAX_LINE_BYTES)
        .read_to_string(&mut text)?;
    Ok(text.trim().parse()?)
}

async fn join(options: &Options, database: &HubPaths) -> Outcome<()> {
    let path = &scoped_link_path(database);
    let line = read_line(
        options
            .line
            .as_deref()
            .ok_or("tinytop hub join needs the line that the hub made")?,
    )?;
    // Before the code is used up, which works only once.
    if let Some(old) = load_link(&link_path(database), database)?
        && !options.replace
    {
        return Err(format!(
            "this machine already reports to the hub at {} as {}: leave it first, or use --replace",
            old.host, old.machine_name
        )
        .into());
    }
    if let Some(parent) = database
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        tinytop_store::private_files::create_private_dir_all(parent)?;
    }
    // The hub uses its own name for this computer and shows this one beside it.
    let hostname = tinytop_collectors::host_name().unwrap_or_else(|| "unknown".to_string());
    let mut link = client::join(&line, &hostname, env!("CARGO_PKG_VERSION")).await?;
    options.apply(&mut link);
    {
        let _legacy_lock = LinkState::lock(&legacy_link_path(database))?;
        let _lock = LinkState::lock(path)?;
        if !options.replace && load_link(&link_path(database), database)?.is_some() {
            return Err("another join saved a link while this join was in progress; that link is preserved. This join line has already been used; make a fresh one before trying again".into());
        }
        save_scoped(&link, database).map_err(|error| {
            format!("the hub accepted the join, but local saving failed: {error}. The join line has already been used; inspect `tinytop hub status` before making a fresh one")
        })?;
    }
    let document = json!({
        "status": "ok",
        "hub": format!("{}:{}", link.host, link.port),
        "machineName": link.machine_name,
        "sendsProcesses": link.send_processes,
        "hidesMounts": link.hide_mounts,
    });
    let text = format!(
        "Joined the hub at {} as {}. A running TinyTop starts sending within a few seconds, the \
         stored history included.\n{}\nTo change that: `tinytop hub set --mounts show|hide \
         --processes on|off`. See `tinytop hub status` for how it goes.",
        link.host,
        link.machine_name,
        what_is_sent(&link)
    );
    options.print(&document, &text)
}

/// Do not disable a working legacy link until its replacement is durable.
fn save_scoped(link: &LinkState, database: &HubPaths) -> Outcome<()> {
    link.save(&scoped_link_path(database))?;
    mark_scoped(database).map_err(|error| {
        format!("the new link is saved and active, but its legacy-fallback marker could not be saved: {error}")
    })?;
    Ok(())
}

/// The old link cannot identify its database. Only this explicit command binds
/// it to one; the original remains available for recovery.
fn adopt(options: &Options, database: &HubPaths) -> Outcome<()> {
    let legacy = legacy_link_path(database);
    let path = scoped_link_path(database);
    load_link(&legacy, database)?.ok_or("there is no legacy hub-link.json to adopt")?;
    let _legacy_lock = LinkState::lock(&legacy)?;
    if legacy_owner(database)?.is_some() {
        return Err(
            "the legacy hub link was already adopted; use `tinytop hub status` for this database"
                .into(),
        );
    }
    let link = load_link(&legacy, database)?.ok_or("there is no legacy hub-link.json to adopt")?;
    let _lock = LinkState::lock(&path)?;
    if link_path(database) != legacy {
        return Err("this database already has a scoped hub link; adoption never copies or overwrites credentials".into());
    }
    write_legacy_owner(database, false)?;
    options.print(&json!({ "status": "ok", "machineName": link.machine_name, "link": legacy }),
        "Adopted the legacy hub link for this database with one owner marker. The credential stays in its original file; other databases need their own join.")
}

fn what_is_sent(link: &LinkState) -> String {
    format!(
        "Sent: CPU, memory, load, disks, network, GPU, temperatures, host name and system version. \
         Program names: {}. Mount paths: {}. Command lines are never sent.",
        if link.send_processes {
            "sent"
        } else {
            "not sent"
        },
        if link.hide_mounts { "hidden" } else { "sent" },
    )
}

fn set(options: &Options, database: &HubPaths) -> Outcome<()> {
    let path = link_path(database);
    // Without a link there is nothing to lock, and no file to leave behind.
    let original = load_link(&path, database)?.ok_or(NOT_JOINED)?;
    let mut locked = lock_selected(database, &path, &original)?;
    let link = &mut locked.link;
    options.apply(link);
    link.save(&locked.path)?;
    let document = json!({
        "status": "ok",
        "sendsProcesses": link.send_processes,
        "hidesMounts": link.hide_mounts,
        "fastestSeconds": link.floor.fast_seconds,
    });
    let text = format!(
        "{}\nThis machine never reports more often than every {} seconds.",
        what_is_sent(link),
        link.floor.fast_seconds
    );
    options.print(&document, &text)
}

fn leave(options: &Options, database: &HubPaths) -> Outcome<()> {
    let path = link_path(database);
    let original = load_link(&path, database)?.ok_or(NOT_JOINED)?;
    let locked = lock_selected(database, &path, &original)?;
    let link = &locked.link;
    let old_status_path = status_path(database);
    let was_legacy = locked.path == legacy_link_path(database);
    if was_legacy {
        // One atomic stopped marker disables every user of this shared identity
        // without deleting the credential needed for recovery.
        write_legacy_owner(database, true)?;
    } else {
        mark_scoped(database)?;
        std::fs::remove_file(&locked.path)?;
    }
    match std::fs::remove_file(old_status_path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let text = format!(
        "Left the hub at {}. Running daemons pick up the stop within a few seconds. To remove this machine there as well, run \
         `tinytop-hub revoke {}` on the hub.",
        link.host, link.machine_name
    );
    let text = if was_legacy {
        format!(
            "{text}\nAll databases using this legacy shared link are stopped. Its credential file is preserved for recovery."
        )
    } else {
        text
    };
    options.print(
        &json!({ "status": "ok", "machineName": link.machine_name }),
        &text,
    )
}

/// What the daemon last wrote, in words.
fn describe(saved: &SavedStatus) -> String {
    if saved.revoked {
        return "The hub removed this machine. Join again with a new line, or run `tinytop hub \
                leave`."
            .to_string();
    }
    if let Some(error) = &saved.last_error {
        return format!("Problem: {error}. It keeps trying.");
    }
    let mut text = format!("Connected, every {} seconds.", saved.fast_seconds);
    if let Some(error) = &saved.history_error {
        text.push_str(&format!(" Its history waits: {error}."));
    } else if saved.minutes_behind > 1 {
        text.push_str(&format!(
            " {} minutes of history are still on their way.",
            saved.minutes_behind
        ));
    }
    if saved.minutes_left_out > 0 {
        text.push_str(&format!(
            " Minutes that the hub refused and does not have: {}.",
            saved.minutes_left_out
        ));
    }
    text
}

fn status(options: &Options, database: &HubPaths) -> Outcome<()> {
    let Some(link) = load_link(&link_path(database), database)? else {
        return options.print(
            &json!({ "joined": false }),
            "This machine does not report to a hub.",
        );
    };
    // Missing, unreadable or about an earlier link all mean: not known yet.
    let saved: Option<SavedStatus> = std::fs::read(status_path(database))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(|saved: &SavedStatus| saved.machine_id == link.machine_id);
    let document = json!({
        "joined": true,
        "hub": format!("{}:{}", link.host, link.port),
        "machineName": link.machine_name,
        "sendsProcesses": link.send_processes,
        "hidesMounts": link.hide_mounts,
        "fastestSeconds": link.floor.fast_seconds,
        "daemon": saved,
        "legacySharedLink": legacy_is_shared(database),
    });
    let state = match &saved {
        None => {
            "The daemon has not picked it up yet. Is it running? See `tinytop status`.".to_string()
        }
        Some(saved) => describe(saved),
    };
    let text = format!(
        "Hub: {}:{} (this machine is called {} there)\n{state}\n{}",
        link.host,
        link.port,
        link.machine_name,
        what_is_sent(&link)
    );
    let text = if legacy_is_shared(database) {
        format!(
            "{text}\nThis legacy link is shared by databases in this folder. Run `tinytop hub adopt --sqlite PATH` to assign it explicitly to one database."
        )
    } else {
        text
    };
    options.print(&document, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_set_or_leave_rejects_same_path_credential_replacement() {
        for scoped in [false, true] {
            let folder = tempfile::tempdir().expect("folder");
            let database = HubPaths::new(&folder.path().join("history.sqlite")).expect("paths");
            let original: LinkState = serde_json::from_value(json!({
                "host": "localhost", "port": 4280, "authorities": [],
                "machineId": "m-1", "machineName": "original", "token": "old-credential",
                "nameSalt": "salt"
            }))
            .expect("fixture");
            if scoped {
                save_scoped(&original, &database).expect("scoped original");
            } else {
                original
                    .save(&legacy_link_path(&database))
                    .expect("legacy original");
            }
            let expected = link_path(&database);
            let legacy_lock = LinkState::lock(&legacy_link_path(&database)).expect("legacy lock");
            let mut replacement = original.clone();
            // A credential can change while the hub retains the same machine ID.
            replacement.token = "replacement-credential".to_string();
            std::thread::scope(|scope| {
                let (ready, waiting) = std::sync::mpsc::channel();
                let (database_ref, expected_ref, original_ref) = (&database, &expected, &original);
                let worker = scope.spawn(move || {
                    ready.send(()).expect("ready");
                    lock_selected(database_ref, expected_ref, original_ref)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                });
                waiting
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .expect("waiting");
                {
                    let _scoped =
                        LinkState::lock(&scoped_link_path(&database)).expect("canonical lock");
                    replacement.save(&expected).expect("credential replaced");
                }
                drop(legacy_lock);
                let error = worker
                    .join()
                    .expect("worker")
                    .expect_err("stale identity refused");
                assert!(
                    error.contains("credential changed while this command waited"),
                    "{error}"
                );
            });
            assert_eq!(
                load_link(&expected, &database).expect("read"),
                Some(replacement)
            );
        }
    }

    #[test]
    fn replacing_an_adopted_link_then_leaving_never_reactivates_legacy() {
        let folder = tempfile::tempdir().expect("folder");
        let database = HubPaths::new(&folder.path().join("history.sqlite")).expect("paths");
        let original: LinkState = serde_json::from_value(json!({
            "host": "localhost", "port": 4280, "authorities": [],
            "machineId": "legacy", "machineName": "legacy", "token": "legacy-credential",
            "nameSalt": "salt"
        }))
        .expect("fixture");
        let legacy = legacy_link_path(&database);
        original.save(&legacy).expect("legacy link");
        adopt(&Options::default(), &database).expect("adopt");
        let mut replacement = original.clone();
        replacement.machine_id = "new-registration".to_string();
        replacement.token = "new-credential".to_string();
        {
            let _legacy = LinkState::lock(&legacy).expect("legacy lock");
            let _scoped = LinkState::lock(&scoped_link_path(&database)).expect("scoped lock");
            // The final publication used by `hub join --replace`.
            save_scoped(&replacement, &database).expect("replacement");
        }
        leave(&Options::default(), &database).expect("leave replacement");
        let selected = link_path(&database);
        assert_eq!(selected, scoped_link_path(&database));
        assert_eq!(
            load_link(&selected, &database).expect("scoped stopped"),
            None
        );
        assert_eq!(
            load_link(&legacy, &database).expect("recovery legacy"),
            Some(original)
        );
        assert!(
            adopt(&Options::default(), &database).is_err(),
            "leave does not silently resurrect the old identity"
        );
    }

    #[test]
    fn waiting_commands_reject_adoption_replacement_and_leave_before_mutating() {
        for transition in ["adopt", "replace", "leave"] {
            let folder = tempfile::tempdir().expect("folder");
            let owner_database =
                HubPaths::new(&folder.path().join("owner.sqlite")).expect("owner paths");
            let database = HubPaths::new(&folder.path().join("other.sqlite")).expect("paths");
            let legacy = legacy_link_path(&database);
            let link: LinkState = serde_json::from_value(json!({
                "host": "localhost", "port": 4280, "authorities": [],
                "machineId": "m-1", "machineName": "legacy", "token": "secret",
                "nameSalt": "salt"
            }))
            .expect("link fixture");
            link.save(&legacy).expect("legacy");
            let original = std::fs::read(&legacy).expect("original");
            let expected = link_path(&database);
            let legacy_lock = LinkState::lock(&legacy).expect("hold legacy lock");
            std::thread::scope(|scope| {
                let (ready, waiting) = std::sync::mpsc::channel();
                let (database_ref, expected_ref, original) = (&database, &expected, &link);
                let worker = scope.spawn(move || {
                    ready.send(()).expect("ready");
                    lock_selected(database_ref, expected_ref, original)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                });
                waiting
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .expect("worker ready");
                match transition {
                    "adopt" => {
                        write_legacy_owner(&owner_database, false).expect("adopted elsewhere")
                    }
                    "replace" => {
                        let _scoped_lock =
                            LinkState::lock(&scoped_link_path(&database)).expect("scoped lock");
                        let mut replacement = link.clone();
                        replacement.machine_name = "replacement".to_string();
                        replacement.token = "new-secret".to_string();
                        save_scoped(&replacement, &database).expect("replacement");
                    }
                    "leave" => write_legacy_owner(&owner_database, true).expect("legacy stopped"),
                    _ => unreachable!(),
                }
                drop(legacy_lock);
                let error = worker
                    .join()
                    .expect("worker")
                    .expect_err("stale selection refused");
                assert!(
                    error.contains("changed while this command waited"),
                    "{transition}: {error}"
                );
            });
            assert_eq!(
                std::fs::read(&legacy).expect("legacy retained"),
                original,
                "{transition}"
            );
            if transition == "replace" {
                let replacement = load_link(&scoped_link_path(&database), &database)
                    .expect("load")
                    .expect("new link");
                assert_eq!(replacement.token, "new-secret");
                assert_eq!(replacement.machine_name, "replacement");
            }
        }
    }

    #[test]
    fn a_failed_link_replacement_does_not_publish_a_scoped_marker() {
        let folder = tempfile::tempdir().expect("folder");
        let database = HubPaths::new(&folder.path().join("history.sqlite")).expect("paths");
        let link: LinkState = serde_json::from_value(json!({
            "host": "localhost", "port": 4280, "authorities": [],
            "machineId": "m-1", "machineName": "nas", "token": "secret",
            "nameSalt": "salt"
        }))
        .expect("link fixture");
        let legacy = legacy_link_path(&database);
        link.save(&legacy).expect("original legacy link");
        let original = std::fs::read(&legacy).expect("original bytes");
        std::fs::create_dir(scoped_link_path(&database)).expect("block replacement");
        save_scoped(&link, &database).expect_err("cannot replace a directory");
        assert!(
            !folder
                .path()
                .join("history.sqlite.hub-link-managed")
                .exists()
        );
        assert_eq!(std::fs::read(legacy).expect("legacy retained"), original);
    }

    fn saved() -> SavedStatus {
        SavedStatus {
            machine_id: "m-1".to_string(),
            written_at_ms: 0,
            connected: true,
            revoked: false,
            last_success_ms: Some(0),
            last_error: None,
            minutes_behind: 0,
            history_error: None,
            minutes_left_out: 0,
            fast_seconds: 5,
            slow_seconds: 300,
        }
    }

    #[test]
    fn a_problem_with_the_history_is_named() {
        assert_eq!(describe(&saved()), "Connected, every 5 seconds.");
        let waits = SavedStatus {
            minutes_behind: 500,
            history_error: Some("the hub refuses this machine's history".to_string()),
            ..saved()
        };
        assert!(describe(&waits).contains("the hub refuses this machine's history"));
        assert!(!describe(&waits).contains("on their way"));
        let refused = SavedStatus {
            minutes_left_out: 2,
            ..saved()
        };
        assert!(describe(&refused).contains("does not have: 2."));
    }

    #[test]
    fn a_status_file_from_before_still_loads() {
        let mut old = serde_json::to_value(saved()).expect("JSON");
        let fields = old.as_object_mut().expect("an object");
        fields.remove("historyError");
        fields.remove("minutesLeftOut");
        let read: SavedStatus = serde_json::from_value(old).expect("still a status");
        assert_eq!(read, saved());
    }

    #[test]
    fn the_shortest_interval_is_the_protocols() {
        let parse = |seconds: &str| parse("set", &["--fastest".to_string(), seconds.to_string()]);
        let error = parse("1").expect_err("too fast").to_string();
        assert!(error.contains("must be 2 to 3600"), "{error}");
        assert_eq!(parse("2").expect("allowed").fastest, Some(2));
    }
}
