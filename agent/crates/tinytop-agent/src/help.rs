//! Fleet-style CLI orientation, ANSI color policy, and structured help surfaces.
//!
//! - **Humans at a terminal:** ANSI Shadow `TINYTOP` gradient banner, gold section
//!   headers, bold cyan commands, dim descriptions.
//! - **Bots, agents, pipes, CI, `--machine`, `--no-color`, `NO_COLOR`, `TERM=dumb`, `--json`:**
//!   100% plain text with zero ANSI escape sequences (`\x1b`).
//! - **`--help --json`:** Single structured JSON command map generated from the exact
//!   same `SECTIONS` table as the human help output.

use std::{
    env,
    ffi::{OsStr, OsString},
    io::{self, IsTerminal},
    path::Path,
    sync::OnceLock,
};

use serde_json::{Value, json};

use crate::writer;

/// "TINYTOP" in the ANSI Shadow block font, one entry per banner row.
const BANNER_LINES: [&str; 6] = [
    "████████╗██╗███╗   ██╗██╗   ██╗████████╗ ██████╗ ██████╗",
    "╚══██╔══╝██║████╗  ██║╚██╗ ██╔╝╚══██╔══╝██╔═══██╗██╔══██╗",
    "   ██║   ██║██╔██╗ ██║ ╚████╔╝    ██║   ██║   ██║██████╔╝",
    "   ██║   ██║██║╚██╗██║  ╚██╔╝     ██║   ██║   ██║██╔═══╝",
    "   ██║   ██║██║ ╚████║   ██║      ██║   ╚██████╔╝██║",
    "   ╚═╝   ╚═╝╚═╝  ╚═══╝   ╚═╝      ╚═╝    ╚═════╝ ╚═╝",
];

/// 256-color cyan-to-mint gradient matching TinyTop's dashboard & favicon palette.
const BANNER_GRADIENT: [u8; 6] = [38, 44, 45, 50, 86, 121];
const BANNER_INDENT: &str = "    ";

pub(crate) const HEADER: &str = "\x1b[1;38;5;220m";
pub(crate) const COMMAND: &str = "\x1b[1;38;5;81m";
pub(crate) const DIM: &str = "\x1b[2m";
pub(crate) const GOOD: &str = "\x1b[32m";
pub(crate) const WARN: &str = "\x1b[33m";
pub(crate) const BAD: &str = "\x1b[31m";
pub(crate) const RESET: &str = "\x1b[0m";

const TAGLINE: &str =
    "Lightweight cross-platform system monitor, local dashboard, and MCP telemetry server.";
const AUTHOR: &str = "Michel Abboud";
const URL: &str = "https://github.com/michelabboud/tinytop";
const HELP_SCHEMA_VERSION: u8 = 1;

/// Environment variable overriding output mode (`plain`, `human`, or `auto`).
pub(crate) const OUTPUT_MODE_ENV: &str = "TINYTOP_OUTPUT";

/// Environment variables set by AI coding agents and CI systems.
/// When any of these is set to a truthy value in `auto` mode, output stays plain
/// even inside a PTY so bots and machines never parse ANSI escape sequences.
pub(crate) const AGENT_MARKERS: [&str; 5] =
    ["CLAUDECODE", "GEMINI_CLI", "CURSOR_AGENT", "CODEX_CI", "CI"];

/// Every spelling of the global "no color" flag (matching fleet convention).
pub(crate) const NO_COLOR_FLAGS: [&str; 3] = ["--no-color", "--no-colors", "--no-ansi-colors"];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ColorMode {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum OutputMode {
    #[default]
    Auto,
    Plain,
    Human,
}

impl OutputMode {
    pub(crate) fn parse(value: Option<&OsStr>) -> Self {
        match value.and_then(OsStr::to_str).map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("plain") => Self::Plain,
            Some(v) if v.eq_ignore_ascii_case("human") => Self::Human,
            _ => Self::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct RequestedPresentation {
    pub(crate) machine: bool,
    pub(crate) machine_format: bool,
    pub(crate) no_color: bool,
    pub(crate) color: ColorMode,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct TerminalFacts {
    pub(crate) stdout_tty: bool,
    pub(crate) stderr_tty: bool,
    pub(crate) no_color_env: bool,
    pub(crate) dumb_term: bool,
    pub(crate) mode: OutputMode,
    pub(crate) agent: bool,
}

impl TerminalFacts {
    pub(crate) fn from_process() -> Self {
        Self {
            stdout_tty: io::stdout().is_terminal(),
            stderr_tty: io::stderr().is_terminal(),
            no_color_env: env::var_os("NO_COLOR").is_some(),
            dumb_term: env::var_os("TERM").as_deref() == Some(OsStr::new("dumb")),
            mode: OutputMode::parse(env::var_os(OUTPUT_MODE_ENV).as_deref()),
            agent: agent_marker(|name| env::var_os(name)).is_some(),
        }
    }
}

pub(crate) fn agent_marker(lookup: impl Fn(&str) -> Option<OsString>) -> Option<&'static str> {
    AGENT_MARKERS.into_iter().find(|name| {
        lookup(name).is_some_and(|value| {
            let value = value.to_string_lossy();
            let value = value.trim();
            !(value.is_empty() || value == "0" || value.eq_ignore_ascii_case("false"))
        })
    })
}

/// Process-wide resolved presentation policy (stdout and stderr independently).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Presentation {
    stdout_colored: bool,
    stderr_colored: bool,
}

static ACTIVE_PRESENTATION: OnceLock<Presentation> = OnceLock::new();

impl Presentation {
    /// Scan global presentation flags from `raw_args`, install the active policy,
    /// and return the remaining arguments with global presentation flags removed
    /// (preserving `--json` for commands that inspect it).
    pub(crate) fn initialize_and_filter(
        raw_args: &[String],
    ) -> Result<(Self, Vec<String>), String> {
        let (requested, filtered) = parse_global_flags(raw_args)?;
        let resolved = Self::resolve(requested, TerminalFacts::from_process());
        let _ = ACTIVE_PRESENTATION.set(resolved);
        Ok((resolved, filtered))
    }

    pub(crate) fn active() -> Self {
        ACTIVE_PRESENTATION.get().copied().unwrap_or_else(|| {
            Self::resolve(
                RequestedPresentation::default(),
                TerminalFacts::from_process(),
            )
        })
    }

    pub(crate) fn resolve(requested: RequestedPresentation, facts: TerminalFacts) -> Self {
        let hard_plain = requested.machine
            || requested.machine_format
            || requested.no_color
            || requested.color == ColorMode::Never
            || facts.no_color_env
            || facts.dumb_term
            || facts.mode == OutputMode::Plain;

        let auto_human_allowed = match facts.mode {
            OutputMode::Plain => false,
            OutputMode::Human => true,
            OutputMode::Auto => !facts.agent,
        };

        let color_for = |is_tty: bool| {
            !hard_plain
                && match requested.color {
                    ColorMode::Always => true,
                    ColorMode::Never => false,
                    ColorMode::Auto => is_tty && auto_human_allowed,
                }
        };

        Self {
            stdout_colored: color_for(facts.stdout_tty),
            stderr_colored: color_for(facts.stderr_tty),
        }
    }

    pub(crate) fn stdout_colored(self) -> bool {
        self.stdout_colored
    }

    pub(crate) fn stderr_colored(self) -> bool {
        self.stderr_colored
    }
}

fn parse_color_mode(value: &str) -> Option<ColorMode> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(ColorMode::Auto),
        "always" => Some(ColorMode::Always),
        "never" => Some(ColorMode::Never),
        _ => None,
    }
}

/// Extract global presentation flags (`--machine`, `--no-color`, `--no-colors`,
/// `--no-ansi-colors`, `--color <mode>`, `--color=<mode>`) anywhere before `--`.
/// `--json` is noted for plain presentation AND preserved in `filtered` so commands
/// can switch to JSON serialization.
pub(crate) fn parse_global_flags(
    raw_args: &[String],
) -> Result<(RequestedPresentation, Vec<String>), String> {
    let mut requested = RequestedPresentation::default();
    let mut filtered = Vec::with_capacity(raw_args.len());
    let mut index = 0;
    let mut after_double_dash = false;

    while index < raw_args.len() {
        let arg = &raw_args[index];
        if after_double_dash {
            filtered.push(arg.clone());
            index += 1;
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            filtered.push(arg.clone());
            index += 1;
            continue;
        }
        if arg == "--machine" {
            requested.machine = true;
            index += 1;
        } else if NO_COLOR_FLAGS.contains(&arg.as_str()) {
            requested.no_color = true;
            index += 1;
        } else if arg == "--color" {
            let Some(val) = raw_args.get(index + 1) else {
                return Err("--color requires a value: auto, always, or never".to_string());
            };
            let Some(mode) = parse_color_mode(val) else {
                return Err(format!(
                    "invalid --color value {val:?} (expected auto, always, or never)"
                ));
            };
            requested.color = mode;
            index += 2;
        } else if let Some(val) = arg.strip_prefix("--color=") {
            let Some(mode) = parse_color_mode(val) else {
                return Err(format!(
                    "invalid --color value {val:?} (expected auto, always, or never)"
                ));
            };
            requested.color = mode;
            index += 1;
        } else {
            if arg == "--json" {
                requested.machine_format = true;
            }
            filtered.push(arg.clone());
            index += 1;
        }
    }

    Ok((requested, filtered))
}

pub(crate) fn paint(text: &str, style: &str, color: bool) -> String {
    if color && !style.is_empty() {
        format!("{style}{text}{RESET}")
    } else {
        text.to_owned()
    }
}

pub(crate) struct Row {
    pub(crate) usage: &'static str,
    pub(crate) description: &'static str,
}

pub(crate) struct Section {
    pub(crate) title: &'static str,
    pub(crate) rows: &'static [Row],
}

struct Note {
    lines: &'static [&'static str],
    hang: usize,
}

const QUICK_START: Section = Section {
    title: "QUICK START",
    rows: &[
        Row {
            usage: "tinytop --help",
            description: "Full command reference (add --json for machine schema).",
        },
        Row {
            usage: "tinytop --llm-guide",
            description: "Embedded agent guide with live daemon state (add --full for API docs).",
        },
        Row {
            usage: "tinytop status",
            description: "Check daemon health, active port, SQLite DB, and service status.",
        },
        Row {
            usage: "tinytop serve",
            description: "Start the local monitor & embedded dashboard on http://127.0.0.1:4274.",
        },
        Row {
            usage: "tinytop service install --now",
            description: "Install and start the background user service (systemd / launchd / Task Scheduler).",
        },
        Row {
            usage: "tinytop collect --json",
            description: "Capture one live telemetry snapshot as JSON without starting a daemon.",
        },
    ],
};

const SECTIONS: &[Section] = &[
    Section {
        title: "IF YOU ARE AN LLM",
        rows: &[
            Row {
                usage: "tinytop --llm-guide [--full] [--json]",
                description: "Embedded agent manual + live daemon/DB state; works offline without a running daemon.",
            },
            Row {
                usage: "tinytop --help --json",
                description: "This entire command map as one structured JSON object (zero ANSI).",
            },
        ],
    },
    Section {
        title: "DAEMON & DASHBOARD",
        rows: &[
            Row {
                usage: "tinytop serve [--host HOST] [--base-path PATH] [--port PORT] [--auto-port] [--headless] [--sqlite PATH] [--poll-ms MS] [--public-dir DIR] [--no-dashboard] [--no-mcp] [--no-api] [--allowed-host NAME] [--allow-remote]",
                description: "Run the telemetry daemon, embedded web dashboard, REST API, and Streamable HTTP /mcp endpoint (alias: start; --headless binds zero TCP ports).",
            },
            Row {
                usage: "tinytop mode [full|dashboard-only|api-only|headless] [--no-restart] [--sqlite PATH] [--json]",
                description: "Show or switch the persisted TinyTop runtime mode in SQLite and restart the installed background service.",
            },
            Row {
                usage: "tinytop token [--header] [--sqlite PATH] [--json]",
                description: "Print the token that the dashboard and API need to change settings (created when the daemon first starts); --header prints the header line for `curl -H @-`.",
            },
            Row {
                usage: "tinytop serve-writer [--host HOST] [--base-path PATH] [--port PORT] [--sqlite PATH] [--poll-ms MS]",
                description: "Run the history-writer API without serving dashboard HTML (default port 4276).",
            },
        ],
    },
    Section {
        title: "TELEMETRY & DIAGNOSTICS",
        rows: &[
            Row {
                usage: "tinytop status [--host HOST] [--base-path PATH] [--port PORT] [--sqlite PATH] [--json]",
                description: "Inspect running daemon health, executable path, SQLite DB size, and service status (alias: doctor).",
            },
            Row {
                usage: "tinytop collect [--json] [--sqlite PATH]",
                description: "Capture a single live host snapshot (CPU, memory, disk/net I/O, GPU, top processes) as JSON.",
            },
            Row {
                usage: "tinytop export [--format jsonl|json|toml|csv] [--compress none|gzip] [--window 1h] [--latest] [--out FILE|-] [--push] [--sqlite PATH] [--json]",
                description: "Export history or latest telemetry to stdout, a file, or a configured Local/S3/Azure/SCP destination.",
            },
            Row {
                usage: "tinytop port check [--host HOST] [--port PORT] [--pick-free] [--print-port] [--json]",
                description: "Probe whether a port is available, already serving TinyTop, or in use by another process.",
            },
        ],
    },
    Section {
        title: "HUB",
        rows: &[
            Row {
                usage: "tinytop hub join <JOIN LINE>|- [--processes on|off] [--mounts show|hide] [--replace] [--sqlite PATH] [--json]",
                description: "Send this machine's telemetry to a hub. The line comes from the hub and works once; - reads it from standard input. A running daemon follows within seconds.",
            },
            Row {
                usage: "tinytop hub adopt [--sqlite PATH] [--json]",
                description: "Assign a legacy shared hub link explicitly to one database; preserve the original file.",
            },
            Row {
                usage: "tinytop hub status [--sqlite PATH] [--json]",
                description: "Show which hub this machine reports to, how often, what is sent, and the last problem.",
            },
            Row {
                usage: "tinytop hub set [--processes on|off] [--mounts show|hide] [--fastest SECONDS] [--sqlite PATH] [--json]",
                description: "Choose whether program names and mount paths are sent, and the fastest interval this machine accepts.",
            },
            Row {
                usage: "tinytop hub leave [--sqlite PATH] [--json]",
                description: "Stop sending and forget the hub.",
            },
        ],
    },
    Section {
        title: "AI & MCP",
        rows: &[
            Row {
                usage: "tinytop mcp [--url DAEMON_URL] [--sqlite PATH] [--standalone]",
                description: "Run the MCP 2026-07-28 stdio server (proxies live daemon or falls back to native collector + SQLite).",
            },
            Row {
                usage: "tinytop skill status [--outdated-only] [--json]",
                description: "Show installed TinyTop agent skills across detected AI harnesses (alias: integration).",
            },
            Row {
                usage: "tinytop skill install <TARGET|all> [--dir PATH] [--dry-run] [--json]",
                description: "Install or update TinyTop's embedded SKILL.md (18 harnesses: agents, claude, codex, antigravity, cursor, grok, opencode, copilot, windsurf, roo, cline, amp, goose, droid, qwen, kimi, kilo, pi, or all).",
            },
            Row {
                usage: "tinytop skill uninstall <TARGET|all> [--dir PATH] [--dry-run] [--json]",
                description: "Remove TinyTop's installed SKILL.md from one harness, all installed harnesses, or a custom --dir.",
            },
            Row {
                usage: "tinytop skill print",
                description: "Print the embedded TinyTop SKILL.md to stdout (shortcut: tinytop --skill).",
            },
        ],
    },
    Section {
        title: "BACKGROUND SERVICE",
        rows: &[
            Row {
                usage: "tinytop service install [--now] [--no-start] [--headless] [--host HOST] [--base-path PATH] [--port PORT] [--sqlite PATH]",
                description: "Install a user-level background service (Linux systemd --user, macOS launchd, Windows per-user Scheduled Task).",
            },
            Row {
                usage: "tinytop service render|status|start|stop|restart|logs|uninstall [OPTIONS]",
                description: "Manage or inspect the native background service (aliases: systemd, launchd, task).",
            },
        ],
    },
    Section {
        title: "DATABASE & CONFIG",
        rows: &[
            Row {
                usage: "tinytop db stats [--json] [--sqlite PATH]",
                description: "Print schema version, retention tier coverage, disk footprint, and OTLP export state.",
            },
            Row {
                usage: "tinytop db check|vacuum [--sqlite PATH]",
                description: "Run SQLite PRAGMA integrity_check or reclaim space with VACUUM.",
            },
            Row {
                usage: "tinytop db backup <FILE> [--sqlite PATH] [--json]",
                description: "Create an online WAL-safe backup via VACUUM INTO; never overwrites an existing file.",
            },
            Row {
                usage: "tinytop db pre-image status|remove [--yes] [--sqlite PATH]",
                description: "Inspect or delete the pre-migration SQLite backup created before schema upgrades.",
            },
            Row {
                usage: "tinytop db archive status|export-now [--sqlite PATH]",
                description: "Inspect cold monthly SQLite archives or trigger an immediate archive export.",
            },
            Row {
                usage: "tinytop config show [--format json|toml] [--sqlite PATH]",
                description: "Print all persisted SQLite settings in JSON or TOML.",
            },
            Row {
                usage: "tinytop config get <key.path> [--sqlite PATH] [--json]",
                description: "Read a single persisted setting from SQLite by dot path (e.g. mode, defaultTheme, export.enabled).",
            },
            Row {
                usage: "tinytop config set <key.path> <value> [--sqlite PATH] [--json]",
                description: "Validate and update a single persisted setting directly in SQLite.",
            },
            Row {
                usage: "tinytop config export [--out FILE] [--format json|toml] [--sqlite PATH]",
                description: "Export normalized TinyTop settings as JSON or TOML (stdout or non-clobbering file).",
            },
            Row {
                usage: "tinytop config import <FILE> [--dry-run] [--sqlite PATH]",
                description: "Validate or apply a settings JSON document to the history database.",
            },
        ],
    },
    Section {
        title: "GLOBAL OPTIONS",
        rows: &[
            Row {
                usage: "--color <auto|always|never>",
                description: "ANSI color policy; plain/machine/NO_COLOR/TERM=dumb constraints always win.",
            },
            Row {
                usage: "--no-ansi-colors",
                description: "Disable ANSI escape codes everywhere (aliases: --no-color, --no-colors).",
            },
            Row {
                usage: "--machine",
                description: "Force ANSI-free stdout and stderr for bots, agents, and scripts.",
            },
            Row {
                usage: "--help, -h [--json]",
                description: "Show this command map, or emit it as structured JSON with --json.",
            },
            Row {
                usage: "--version, -V [--json]",
                description: "Print the installed TinyTop version (or JSON metadata with --json).",
            },
        ],
    },
    Section {
        title: "PACKWATCH",
        rows: &[
            Row {
                usage: "tinytop packwatch status [--sqlite PATH] [--json]",
                description: "Show effective checks, peers, incidents and deliveries. All commands accept --sqlite and print JSON.",
            },
            Row {
                usage: "tinytop packwatch hub preview --share ID[,ID...]",
                description: "Preview the enrolled Hub recipient and selected local labels. Sends nothing.",
            },
            Row {
                usage: "tinytop packwatch hub on --share ID[,ID...] --confirm CONFIRMATION",
                description: "Enable selected local reports using the preview confirmation. Repeat after enrollment or revision changes.",
            },
            Row {
                usage: "tinytop packwatch hub status|off",
                description: "Inspect reporting and last delivery, or disable health uploads independently of telemetry.",
            },
            Row {
                usage: "tinytop packwatch recovery preview|observe --service ID --ready ID",
                description: "Show the required unit marker or observe an opted-in Linux user service and its loopback check.",
            },
            Row {
                usage: "tinytop packwatch recovery arm --confirm POLICY_ID",
                description: "Allow bounded starts after sustained local failure. Review the policy from observe first.",
            },
            Row {
                usage: "tinytop packwatch recovery status|off",
                description: "Inspect local decisions or cancel future starts. An issued start cannot be recalled.",
            },
            Row {
                usage: "tinytop packwatch recovery reconcile --unit NAME.service --confirm NAME.service",
                description: "After manual inspection, clear an unresolved attempt with recovery off and the runner stopped.",
            },
            Row {
                usage: "tinytop packwatch profile set monitor|watchdog-only|combined",
                description: "Choose the startup profile. Restart the service after changing profiles. Monitor is the default.",
            },
            Row {
                usage: "tinytop packwatch check add agent --id ID",
                description: "Check the local scheduler. All checks accept --interval, --timeout, --failures, --recoveries and --privacy local-only|explicit-grant.",
            },
            Row {
                usage: "tinytop packwatch check add process|service --id ID --name TARGET",
                description: "Check an exact process name, pid:NUMBER or native service identifier.",
            },
            Row {
                usage: "tinytop packwatch check add http --id ID --url URL [--expected STATUS] [--token-env NAME]",
                description: "Probe a fixed URL without redirects. Token variables start with TINYTOP_PACKWATCH_PROBE_.",
            },
            Row {
                usage: "tinytop packwatch check enable|disable|remove ID",
                description: "Enable, disable or remove an unshared check. Preserve its event history.",
            },
            Row {
                usage: "tinytop packwatch policy set [--interval SEC] [--timeout SEC] [--failures N] [--recoveries N] [--freshness-intervals N]",
                description: "Defaults are 5 seconds, 2 seconds, 3 failures and 2 successes.",
            },
            Row {
                usage: "tinytop packwatch zone set local|PEER_ID LABEL",
                description: "Name a physical failure zone locally. Use one label for observers on the same machine.",
            },
            Row {
                usage: "tinytop packwatch alerts on|off|test",
                description: "Use TINYTOP_PACKWATCH_WEBHOOK and optional TINYTOP_PACKWATCH_HEADERS. Test sends a real event.",
            },
            Row {
                usage: "tinytop packwatch enable --listen IP:PORT",
                description: "Enable the separate mutual TLS listener on a private or loopback address.",
            },
            Row {
                usage: "tinytop packwatch pairing create [--share ID,ID] [--expires 10m]",
                description: "Exchange offers using a trusted channel. No shared checks means heartbeat only.",
            },
            Row {
                usage: "tinytop packwatch peer pair --offer LOCAL_ID --fingerprint REMOTE_SHA256 --input -",
                description: "Read the other offer from standard input. Confirm independently on both machines.",
            },
            Row {
                usage: "tinytop packwatch peer revoke PEER_ID",
                description: "Withdraw a peer grant and invalidate its results.",
            },
            Row {
                usage: "tinytop packwatch mesh off",
                description: "Stop peer exchange and keep local checks.",
            },
            Row {
                usage: "tinytop packwatch config export",
                description: "Write local check definitions including private targets. Protect the output.",
            },
            Row {
                usage: "tinytop packwatch config import --input -",
                description: "Read validated versioned policy and checks. Listener, alerts and profile must match.",
            },
            Row {
                usage: "tinytop packwatch disable",
                description: "Stop checks and mesh, retain history and pairing. Restart to resume normal collection.",
            },
        ],
    },
    Section {
        title: "UPDATES",
        rows: &[Row {
            usage: "tinytop update check [--json]",
            description: "Ask GitHub once for a stable TinyTop release for this platform. No download or installation.",
        }],
    },
];

const NOTES: &[Note] = &[
    Note {
        lines: &[
            "DEFAULTS: Loopback only (127.0.0.1:4274 on Linux/macOS, 127.0.0.1:4275 on Windows).",
            "Non-loopback binds require --allow-remote (or TINYTOP_ALLOW_REMOTE=1).",
            "Behind a reverse proxy, list the name people open with --allowed-host",
            "(or TINYTOP_ALLOWED_HOSTS=name1,name2).",
        ],
        hang: 12,
    },
    Note {
        lines: &[
            "ANSI POLICY: Colors render only on an interactive human TTY. Pipes, redirects, CI,",
            "agent shells (CLAUDECODE, GEMINI_CLI, CURSOR_AGENT, CODEX_CI), NO_COLOR, TERM=dumb,",
            "--machine, --no-ansi-colors, and --json always emit plain text with zero escape codes.",
            "Override with TINYTOP_OUTPUT=plain|human|auto or --color=auto|always|never.",
        ],
        hang: 15,
    },
    Note {
        lines: &[
            "SUBCOMMAND HELP: Run `tinytop <command> --help` for focused usage on any command.",
        ],
        hang: 19,
    },
];

pub(crate) fn banner(color: bool) -> String {
    let mut out = String::from("\n");
    for (line, step) in BANNER_LINES.iter().zip(BANNER_GRADIENT) {
        let style = format!("\x1b[1;38;5;{step}m");
        out.push_str(BANNER_INDENT);
        out.push_str(&paint(line, &style, color));
        out.push('\n');
    }
    out
}

fn identity(color: bool) -> String {
    let mut out = banner(color);
    out.push_str(&format!(
        "\n  {}\n  {TAGLINE}\n  {}\n",
        paint(
            &format!("tinytop v{} — TinyTop", writer::product_version()),
            HEADER,
            color
        ),
        paint(&format!("Author: {AUTHOR}"), DIM, color),
    ));
    out
}

fn render_section(out: &mut String, section: &Section, color: bool) {
    out.push_str(&format!(
        "\n  {}\n",
        paint(&format!("{}:", section.title), HEADER, color)
    ));
    for row in section.rows {
        out.push_str(&format!(
            "    {}\n      {}\n",
            paint(row.usage, COMMAND, color),
            paint(row.description, DIM, color)
        ));
    }
}

pub(crate) fn render_long(color: bool) -> String {
    let mut out = identity(color);
    for section in SECTIONS {
        render_section(&mut out, section, color);
    }
    out.push('\n');
    for note in NOTES {
        for (index, line) in note.lines.iter().enumerate() {
            let margin = if index == 0 {
                "  ".to_owned()
            } else {
                " ".repeat(note.hang)
            };
            out.push_str(&format!("{margin}{}\n", paint(line, DIM, color)));
        }
    }
    out.push_str(&format!("\n  {URL}\n\n"));
    out
}

/// Bare invocation (`tinytop` with no subcommand): banner, passive DB presence,
/// default dashboard URL, and quick start. Never opens SQLite or blocks on network.
pub(crate) fn render_short(color: bool, default_url: &str, db_path: Option<&Path>) -> String {
    let mut out = identity(color);
    out.push('\n');
    out.push_str(&format!(
        "  {} {}\n",
        paint("Dashboard:", DIM, color),
        paint(default_url, COMMAND, color),
    ));
    match db_path {
        Some(path) => {
            let state = match std::fs::symlink_metadata(path) {
                Ok(meta) => {
                    let mib = (meta.len() as f64) / (1024.0 * 1024.0);
                    paint(&format!("present, {mib:.1} MiB"), GOOD, color)
                }
                Err(_) => paint("not created yet", DIM, color),
            };
            out.push_str(&format!(
                "  {} {} ({state})\n",
                paint("History DB:", DIM, color),
                path.display(),
            ));
        }
        None => {
            out.push_str(&format!(
                "  {} {}\n",
                paint("History DB:", DIM, color),
                paint("path unavailable — run tinytop status", WARN, color),
            ));
        }
    }
    render_section(&mut out, &QUICK_START, color);
    out.push_str(&format!(
        "\n  {}\n  {}\n\n  {URL}\n\n",
        paint(
            "Run `tinytop --help` for the full command reference.",
            DIM,
            color
        ),
        paint(
            "Run `tinytop <command> --help` for focused usage of any command.",
            DIM,
            color
        ),
    ));
    out
}

pub(crate) fn render_json() -> Value {
    let sections: Vec<Value> = SECTIONS
        .iter()
        .map(|section| {
            let commands: Vec<Value> = section
                .rows
                .iter()
                .map(|row| json!({ "usage": row.usage, "description": row.description }))
                .collect();
            json!({ "title": section.title, "commands": commands })
        })
        .collect();
    let notes: Vec<String> = NOTES.iter().map(|n| n.lines.join(" ")).collect();
    json!({
        "schema_version": HELP_SCHEMA_VERSION,
        "name": "tinytop",
        "version": writer::product_version(),
        "tagline": TAGLINE,
        "author": AUTHOR,
        "sections": sections,
        "notes": notes,
        "url": URL,
    })
}

pub(crate) fn subcommand_section(command: &str) -> Option<&'static Section> {
    match command {
        "serve" | "start" | "serve-writer" | "mode" | "token" => Some(&SECTIONS[1]),
        "status" | "doctor" | "collect" | "export" | "port" => Some(&SECTIONS[2]),
        "hub" => Some(&SECTIONS[3]),
        "packwatch" => Some(&SECTIONS[8]),
        "update" => Some(&SECTIONS[9]),
        "mcp" | "skill" | "integration" => Some(&SECTIONS[4]),
        "service" | "systemd" | "launchd" | "task" => Some(&SECTIONS[5]),
        "db" | "config" => Some(&SECTIONS[6]),
        _ => None,
    }
}

pub(crate) fn render_subcommand(command: &str, color: bool) -> Option<String> {
    let section = subcommand_section(command)?;
    let mut out = identity(color);
    render_section(&mut out, section, color);
    render_section(&mut out, &SECTIONS[7], color);
    out.push_str(&format!("\n  {URL}\n\n"));
    Some(out)
}

pub(crate) fn render_subcommand_json(command: &str) -> Option<Value> {
    let section = subcommand_section(command)?;
    let commands: Vec<Value> = section
        .rows
        .iter()
        .map(|row| json!({ "usage": row.usage, "description": row.description }))
        .collect();
    Some(json!({
        "schema_version": HELP_SCHEMA_VERSION,
        "name": "tinytop",
        "command": command,
        "version": writer::product_version(),
        "sections": [{ "title": section.title, "commands": commands }],
        "url": URL,
    }))
}

pub(crate) fn render_unknown_command_stderr(
    color: bool,
    default_url: &str,
    db_path: Option<&Path>,
) -> String {
    let mut out = render_short(color, default_url, db_path);
    out.push_str(&format!(
        "  {} Unrecognized command or option.\n  Run {} to see the available commands.\n\n",
        paint("Error:", BAD, color),
        paint("tinytop --help", COMMAND, color),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_policy_respects_tty_bots_and_explicit_opt_outs() {
        let tty_human = TerminalFacts {
            stdout_tty: true,
            stderr_tty: true,
            no_color_env: false,
            dumb_term: false,
            mode: OutputMode::Auto,
            agent: false,
        };
        assert!(
            Presentation::resolve(RequestedPresentation::default(), tty_human).stdout_colored()
        );

        // Piped stdout gets no ANSI even without flags.
        let piped = TerminalFacts {
            stdout_tty: false,
            ..tty_human
        };
        assert!(!Presentation::resolve(RequestedPresentation::default(), piped).stdout_colored());
        assert!(Presentation::resolve(RequestedPresentation::default(), piped).stderr_colored());

        // Coding agent / CI environment markers turn off color in auto mode even on a PTY.
        let agent_tty = TerminalFacts {
            agent: true,
            ..tty_human
        };
        assert!(
            !Presentation::resolve(RequestedPresentation::default(), agent_tty).stdout_colored()
        );

        // Explicit TINYTOP_OUTPUT=human overrides agent marker on a TTY.
        let forced_human = TerminalFacts {
            mode: OutputMode::Human,
            ..agent_tty
        };
        assert!(
            Presentation::resolve(RequestedPresentation::default(), forced_human).stdout_colored()
        );

        // Hard plain constraints ALWAYS beat --color=always.
        let always = RequestedPresentation {
            color: ColorMode::Always,
            ..RequestedPresentation::default()
        };
        assert!(Presentation::resolve(always, piped).stdout_colored());
        assert!(
            !Presentation::resolve(
                RequestedPresentation {
                    machine: true,
                    ..always
                },
                tty_human
            )
            .stdout_colored()
        );
        assert!(
            !Presentation::resolve(
                RequestedPresentation {
                    machine_format: true,
                    ..always
                },
                tty_human
            )
            .stdout_colored()
        );
        assert!(
            !Presentation::resolve(
                RequestedPresentation {
                    no_color: true,
                    ..always
                },
                tty_human
            )
            .stdout_colored()
        );
        assert!(
            !Presentation::resolve(
                always,
                TerminalFacts {
                    no_color_env: true,
                    ..tty_human
                }
            )
            .stdout_colored()
        );
        assert!(
            !Presentation::resolve(
                always,
                TerminalFacts {
                    dumb_term: true,
                    ..tty_human
                }
            )
            .stdout_colored()
        );
    }

    #[test]
    fn plain_help_has_zero_ansi_and_colored_help_has_gradient_and_sections() {
        let plain = render_long(false);
        assert!(
            !plain.contains('\u{1b}'),
            "plain help must never contain ESC"
        );
        assert!(plain.contains("IF YOU ARE AN LLM:"));
        assert!(plain.contains("tinytop serve"));
        assert!(plain.contains("--no-ansi-colors"));

        let colored = render_long(true);
        assert!(colored.contains("\x1b[1;38;5;38m"));
        for step in BANNER_GRADIENT {
            assert!(colored.contains(&format!("\x1b[1;38;5;{step}m")));
        }
        assert!(colored.contains(&format!("{HEADER}IF YOU ARE AN LLM:{RESET}")));
        assert!(colored.contains(&format!("{COMMAND}tinytop --llm-guide")));
    }

    #[test]
    fn parse_global_flags_filters_presentation_flags_and_stops_at_double_dash() {
        let input: Vec<String> = [
            "--no-ansi-colors",
            "--machine",
            "--color",
            "always",
            "status",
            "--json",
            "--",
            "--no-color",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let (req, rest) = parse_global_flags(&input).expect("valid flags");
        assert!(req.no_color);
        assert!(req.machine);
        assert!(req.machine_format);
        assert_eq!(req.color, ColorMode::Always);
        assert_eq!(rest, vec!["status", "--json", "--", "--no-color"]);
    }

    #[test]
    fn json_help_matches_all_plain_section_titles() {
        let json_help = render_json();
        let plain = render_long(false);
        let sections = json_help["sections"].as_array().expect("sections array");
        assert!(sections.len() >= 6);
        for sec in sections {
            let title = sec["title"].as_str().expect("title");
            assert!(
                plain.contains(&format!("\n  {title}:\n")),
                "missing {title}"
            );
        }
    }
}
