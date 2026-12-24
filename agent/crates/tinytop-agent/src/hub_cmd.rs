//! `tinytop hub join|status|set|leave`.

use std::path::Path;

use serde_json::{Value, json};
use tinytop_link::{JoinLine, client, limits::MAX_FAST_SECONDS, state::LinkState};
use tinytop_store::database_path_from_url;

use crate::{
    create_sqlite_parent, default_sqlite_url,
    hub_link::{SavedStatus, link_path, status_path},
    normalize_sqlite_url, require_value,
};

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
                    .filter(|seconds| (1..=MAX_FAST_SECONDS).contains(seconds))
                    .ok_or_else(|| {
                        format!("--fastest must be 1 to {MAX_FAST_SECONDS} seconds (got {value:?})")
                    })?;
                options.fastest = Some(seconds);
                2
            }
            "--replace" if command == "join" => {
                options.replace = true;
                1
            }
            line if command == "join" && options.line.is_none() && !line.starts_with('-') => {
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
    let usage = "usage: tinytop hub join|status|set|leave (see tinytop hub --help)";
    let Some((command, rest)) = args.split_first() else {
        return Err(usage.into());
    };
    if !matches!(command.as_str(), "join" | "status" | "set" | "leave") {
        return Err(usage.into());
    }
    let options = parse(command, rest)?;
    let database = database_path_from_url(&options.database_url()?)?;
    match command.as_str() {
        "join" => join(&options, &link_path(&database)).await,
        "set" => set(&options, &link_path(&database)),
        "leave" => leave(&options, &link_path(&database), &status_path(&database)),
        _ => status(&options, &link_path(&database), &status_path(&database)),
    }
}

fn load(path: &Path) -> Outcome<LinkState> {
    LinkState::load(path)?.ok_or_else(|| {
        "this machine has not joined a hub: run `tinytop hub join` with a line from the hub".into()
    })
}

async fn join(options: &Options, path: &Path) -> Outcome<()> {
    let line: JoinLine = options
        .line
        .as_deref()
        .ok_or("tinytop hub join needs the line that the hub made")?
        .parse()?;
    // Before the code is used up, which works only once.
    if let Some(old) = LinkState::load(path)?
        && !options.replace
    {
        return Err(format!(
            "this machine already reports to the hub at {} as {}: leave it first, or use --replace",
            old.host, old.machine_name
        )
        .into());
    }
    create_sqlite_parent(&options.database_url()?)?;
    let hostname = own_hostname();
    let mut link = client::join(&line, &hostname, env!("CARGO_PKG_VERSION")).await?;
    options.apply(&mut link);
    link.save(path)?;
    let document = json!({
        "status": "ok",
        "hub": format!("{}:{}", link.host, link.port),
        "machineName": link.machine_name,
        "sendsProcesses": link.send_processes,
        "hidesMounts": link.hide_mounts,
    });
    let text = format!(
        "Joined the hub at {} as {}. A running TinyTop starts sending within a few seconds.\n\
         {}\nSee `tinytop hub status` for how it goes.",
        link.host,
        link.machine_name,
        what_is_sent(&link)
    );
    options.print(&document, &text)
}

/// The name this computer calls itself. The hub uses its own name for it.
fn own_hostname() -> String {
    ["HOSTNAME", "COMPUTERNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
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

fn set(options: &Options, path: &Path) -> Outcome<()> {
    let mut link = load(path)?;
    options.apply(&mut link);
    link.save(path)?;
    let document = json!({
        "status": "ok",
        "sendsProcesses": link.send_processes,
        "hidesMounts": link.hide_mounts,
        "fastestSeconds": link.floor.fast_seconds,
    });
    let text = format!(
        "{}\nThis machine never reports more often than every {} seconds.",
        what_is_sent(&link),
        link.floor.fast_seconds
    );
    options.print(&document, &text)
}

fn leave(options: &Options, path: &Path, status: &Path) -> Outcome<()> {
    let link = load(path)?;
    std::fs::remove_file(path)?;
    match std::fs::remove_file(status) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let text = format!(
        "Left the hub at {}. Nothing is sent any more. To remove this machine there as well, run \
         `tinytop-hub revoke {}` on the hub.",
        link.host, link.machine_name
    );
    options.print(
        &json!({ "status": "ok", "machineName": link.machine_name }),
        &text,
    )
}

fn status(options: &Options, path: &Path, status: &Path) -> Outcome<()> {
    let Some(link) = LinkState::load(path)? else {
        return options.print(
            &json!({ "joined": false }),
            "This machine does not report to a hub.",
        );
    };
    // Missing, unreadable or about an earlier link all mean: not known yet.
    let saved: Option<SavedStatus> = std::fs::read(status)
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
    });
    let state = match &saved {
        None => {
            "The daemon has not picked it up yet. Is it running? See `tinytop status`.".to_string()
        }
        Some(saved) if saved.revoked => {
            "The hub removed this machine. Join again with a new line, or run `tinytop hub leave`."
                .to_string()
        }
        Some(saved) => match &saved.last_error {
            Some(error) => format!("Problem: {error}. It keeps trying."),
            None if saved.minutes_behind > 1 => format!(
                "Connected, every {} seconds. {} minutes of history are still on their way.",
                saved.fast_seconds, saved.minutes_behind
            ),
            None => format!("Connected, every {} seconds.", saved.fast_seconds),
        },
    };
    let text = format!(
        "Hub: {}:{} (this machine is called {} there)\n{state}\n{}",
        link.host,
        link.port,
        link.machine_name,
        what_is_sent(&link)
    );
    options.print(&document, &text)
}
