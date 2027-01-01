use std::{
    io::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use tinytop_collectors::{Collector, NativeCollector};
use tinytop_store::{
    DashboardSettings, HistoryArchiveCoverage, HistoryColdArchiveCoverage, HistoryDiskCoverage,
    HistoryQuery, HistoryQueryableArchiveCoverage, HistorySample, HistoryTierCoverage,
    SqliteHistoryStore, StoreStats,
    archive::{
        ArchiveManifestRow, ArchiveSchemaState, MAX_COLD_MONTHS_PER_PASS, archive_months_present,
        archive_paths, archive_schema_state, export_cold_months, exportable_months,
        months_ready_to_export, read_archive_manifest,
    },
    database_path_from_url,
    export_settings::{EXPORT_COMPRESSIONS, EXPORT_FORMATS, RUNTIME_MODES},
    inspect_database_path, pre_image_path,
    settings_transfer::{apply_import, export_document, import_marker, plan_import},
};

mod alert_readings;
mod alerts;
mod exporter;
mod help;
mod host_guard;
mod hub_cmd;
mod hub_link;
mod llm_guide;
mod mcp;
mod otel;
mod packwatch;
mod redact;
mod service;
mod settings_token;
mod skill;
mod update;
mod writer;

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_DASHBOARD_PORT: u16 = 4274;
const DEFAULT_WINDOWS_DASHBOARD_PORT: u16 = 4275;
const DEFAULT_WRITER_PORT: u16 = 4276;
const DEFAULT_POLL_MS: u64 = 1500;

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        if let Some(refusal) = error.downcast_ref::<Refused>() {
            let mut response = serde_json::json!({
                "status": "refused",
                "reason": refusal.reason,
            });
            if let Some(details) = &refusal.details {
                response["details"] = details.clone();
            }
            println!("{response}");
        } else if error.downcast_ref::<OutputAlreadyReported>().is_some() {
            // The command already emitted its structured failure response.
        } else {
            eprintln!("{error}");
        }
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let raw_args = std::env::args().skip(1).collect::<Vec<_>>();
    let (presentation, args) = help::Presentation::initialize_and_filter(&raw_args)?;

    let default_url = || {
        default_service_url(
            DEFAULT_HOST,
            default_dashboard_port(),
            std::env::var("TINYTOP_BASE_PATH").unwrap_or_default(),
        )
    };
    let default_db_path = default_sqlite_url()
        .ok()
        .and_then(|u| database_path_from_url(&u).ok());

    let Some(command) = args.first().map(String::as_str) else {
        print!(
            "{}",
            help::render_short(
                presentation.stdout_colored(),
                &default_url()?,
                default_db_path.as_deref()
            )
        );
        return Ok(());
    };

    let rest = args.get(1..).unwrap_or(&[]);
    let wants_help = rest
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"));
    let wants_json = rest
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--json");

    if wants_help && !matches!(command, "help" | "--help" | "-h") {
        if wants_json {
            if let Some(doc) = help::render_subcommand_json(command) {
                println!("{}", serde_json::to_string_pretty(&doc)?);
                return Ok(());
            }
        } else if let Some(text) = help::render_subcommand(command, presentation.stdout_colored()) {
            print!("{text}");
            return Ok(());
        }
    }

    match command {
        "collect" => collect(rest).await,
        "db" => db(rest).await,
        "config" => config(rest).await,
        "mode" => run_mode_cmd(rest).await,
        "export" => run_export_cmd(rest).await,
        "token" => run_token_cmd(rest),
        "update" => update::cli(rest).await,
        "hub" => hub_cmd::run(rest).await,
        "packwatch" => packwatch::cli(rest).await.map_err(Into::into),
        "mcp" => run_mcp(rest).await,
        "skill" | "integration" => skill::run_skill_cmd(rest),
        "--skill" => {
            print!("{}", skill::EMBEDDED_SKILL);
            Ok(())
        }
        "port" => run_port(rest).await,
        "service" | "systemd" | "launchd" | "task" => run_service_cmd(rest).await,
        "status" | "doctor" => run_status_cmd(rest).await,
        "version" | "--version" | "-V" => {
            if wants_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "name": "tinytop",
                        "version": writer::product_version(),
                        "os": std::env::consts::OS,
                        "arch": std::env::consts::ARCH,
                    }))?
                );
            } else {
                println!("{}", writer::product_version());
            }
            Ok(())
        }
        "--llm-guide" | "llm-guide" => run_llm_guide(rest).await,
        "serve" | "start" => serve(rest, ServeDefaults::dashboard()).await,
        "serve-writer" => serve(rest, ServeDefaults::writer()).await,
        "help" | "--help" | "-h" => {
            if wants_json {
                println!("{}", serde_json::to_string_pretty(&help::render_json())?);
            } else {
                print!("{}", help::render_long(presentation.stdout_colored()));
            }
            Ok(())
        }
        _ => {
            eprint!(
                "{}",
                help::render_unknown_command_stderr(
                    presentation.stderr_colored(),
                    &default_url()?,
                    default_db_path.as_deref()
                )
            );
            Err(OutputAlreadyReported.into())
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DbStatus<T: Serialize> {
    status: &'static str,
    value: T,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DbStatsOutput {
    #[serde(flatten)]
    stats: StoreStats,
    user_version: i64,
    tiers: Vec<HistoryTierCoverage>,
    archive: HistoryArchiveCoverage,
    disk: HistoryDiskCoverage,
    otel: OtelStatsOutput,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct OtelStatsOutput {
    enabled: bool,
    endpoint: String,
    interval_sec: i64,
    headers_env_var: String,
    headers_env_var_set: bool,
    service_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct IntegrityResult {
    result: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct VacuumResult {
    action: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupResult {
    action: &'static str,
    path: String,
    bytes: u64,
    integrity_check: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreImageStatus {
    path: String,
    exists: bool,
    bytes: Option<u64>,
    database_exists: bool,
    user_version: Option<i64>,
    integrity_check: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreImageRemoveResult {
    action: &'static str,
    path: String,
    bytes: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveStatusOutput {
    queryable: HistoryQueryableArchiveCoverage,
    cold: ArchiveColdStatus,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveColdStatus {
    #[serde(flatten)]
    coverage: HistoryColdArchiveCoverage,
    manifest: Vec<ArchiveManifestRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_exportable_months: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveExportOutput {
    action: &'static str,
    written: Vec<ArchiveManifestRow>,
}

#[derive(Debug, Serialize)]
struct Refused {
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<serde_json::Value>,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.reason)
    }
}

impl std::error::Error for Refused {}

#[derive(Debug)]
struct OutputAlreadyReported;

impl std::fmt::Display for OutputAlreadyReported {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("structured command failure already reported")
    }
}

impl std::error::Error for OutputAlreadyReported {}

#[derive(Debug, Clone)]
struct ServeDefaults {
    host_env: &'static str,
    port_env: &'static str,
    default_port: u16,
    include_dashboard: bool,
}

impl ServeDefaults {
    fn dashboard() -> Self {
        Self {
            host_env: "HOST",
            port_env: "PORT",
            default_port: default_dashboard_port(),
            include_dashboard: true,
        }
    }

    fn writer() -> Self {
        Self {
            host_env: "HISTORY_WRITER_HOST",
            port_env: "HISTORY_WRITER_PORT",
            default_port: DEFAULT_WRITER_PORT,
            include_dashboard: false,
        }
    }
}

async fn collect(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut stdout = std::io::stdout().lock();
    collect_to(args, &mut stdout).await
}

async fn collect_to<W: Write>(
    args: &[String],
    output: &mut W,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut sqlite_url = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--sqlite" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("--sqlite requires a database URL".into());
                };
                sqlite_url = Some(value.clone());
                index += 2;
            }
            "--json" => {
                index += 1;
            }
            other => return Err(format!("unknown collect option: {other}").into()),
        }
    }

    let mut collector = NativeCollector::default();
    let store = if let Some(database_url) = sqlite_url.as_deref() {
        let store = SqliteHistoryStore::connect(database_url).await?;
        let settings = store.get_settings().await?;
        collector.configure(writer::collector_config_from(&settings));
        Some(store)
    } else {
        None
    };
    let snapshot = collector.collect()?;

    if let Some(store) = store {
        // Stamp immediately after collection so captured_at_ms describes when the snapshot was captured.
        let captured_at_ms = now_ms()?;
        let insert_result = store.insert_snapshot(captured_at_ms, &snapshot).await;
        let close_result = store.close().await;
        insert_result?;
        close_result?;
    }

    writeln!(output, "{}", serde_json::to_string_pretty(&snapshot)?)?;
    Ok(())
}

async fn db(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let Some(subcommand) = args.first().map(String::as_str) else {
        return Err(
            "db requires a subcommand: stats, check, vacuum, backup, pre-image, or archive".into(),
        );
    };

    let (pre_image_action, archive_action, mut backup_output, mut index) = match subcommand {
        "pre-image" => {
            let action = args
                .get(1)
                .map(String::as_str)
                .ok_or("db pre-image requires an action: status or remove")?;
            (Some(action), None, None, 2)
        }
        "archive" => {
            let action = args
                .get(1)
                .map(String::as_str)
                .ok_or("db archive requires an action: status or export-now")?;
            (None, Some(action), None, 2)
        }
        "backup" => match args.get(1) {
            Some(value) if !value.starts_with('-') => (None, None, Some(PathBuf::from(value)), 2),
            _ => (None, None, None, 1),
        },
        _ => (None, None, None, 1),
    };

    let mut sqlite_url: Option<String> = None;
    let mut yes = false;
    while index < args.len() {
        match args[index].as_str() {
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            "--out" if subcommand == "backup" => {
                backup_output = Some(PathBuf::from(require_value(args, index, "--out")?));
                index += 2;
            }
            "--json" if matches!(subcommand, "stats" | "backup") => {
                index += 1;
            }
            "--yes" if subcommand == "pre-image" && pre_image_action == Some("remove") => {
                yes = true;
                index += 1;
            }
            other => return Err(format!("unknown db option: {other}").into()),
        }
    }
    let sqlite_url = match sqlite_url {
        Some(url) => url,
        None => default_sqlite_url()?,
    };

    match subcommand {
        "stats" => {
            let store = connect_for_db_diagnostic(&sqlite_url).await?;
            let operation: Result<String, Box<dyn std::error::Error>> = async {
                let user_version = store.user_version().await?;
                if user_version < 1 {
                    return Err(Refused {
                        reason: format!(
                            "user_version check observed {user_version}; the schema v1 migration has not run — stop every TinyTop writer and start the daemon once (it takes the pre-image first; see INSTALL.md)"
                        ),
                        details: None,
                    }
                    .into());
                }
                let settings = store.get_settings().await?;
                let otel = OtelStatsOutput {
                    enabled: settings.otel.enabled,
                    endpoint: settings.otel.endpoint.clone(),
                    interval_sec: settings.otel.interval_sec,
                    headers_env_var: settings.otel.headers_env_var.clone(),
                    headers_env_var_set: std::env::var_os(&settings.otel.headers_env_var).is_some(),
                    service_name: settings.otel.service_name.clone(),
                };
                let stats = store.stats().await?;
                let coverage = store.history_coverage(&settings).await?;
                Ok(serde_json::to_string_pretty(&DbStatus {
                    status: "ok",
                    value: DbStatsOutput {
                        stats,
                        user_version,
                        tiers: coverage.tiers,
                        archive: coverage.archive,
                        disk: coverage.disk,
                        otel,
                    },
                })?)
            }
            .await;
            let close_result = store.close().await;
            let output = operation?;
            close_result?;
            println!("{output}");
        }
        "check" => {
            let store = connect_for_db_diagnostic(&sqlite_url).await?;
            let operation: Result<String, Box<dyn std::error::Error>> = async {
                Ok(serde_json::to_string_pretty(&DbStatus {
                    status: "ok",
                    value: IntegrityResult {
                        result: store.integrity_check().await?,
                    },
                })?)
            }
            .await;
            let close_result = store.close().await;
            let output = operation?;
            close_result?;
            println!("{output}");
        }
        "vacuum" => {
            let store = connect_for_db_diagnostic(&sqlite_url).await?;
            let operation: Result<String, Box<dyn std::error::Error>> = async {
                store.vacuum().await?;
                Ok(serde_json::to_string_pretty(&DbStatus {
                    status: "ok",
                    value: VacuumResult { action: "vacuum" },
                })?)
            }
            .await;
            let close_result = store.close().await;
            let output = operation?;
            close_result?;
            println!("{output}");
        }
        "backup" => {
            let destination = backup_output
                .ok_or("db backup requires an output file path (<file> or --out <file>)")?;
            if std::fs::symlink_metadata(&destination).is_ok() {
                return Err(Refused {
                    reason: format!(
                        "{} exists; remove it or choose another name — db backup never overwrites",
                        destination.display()
                    ),
                    details: None,
                }
                .into());
            }
            let store = connect_for_db_diagnostic(&sqlite_url).await?;
            let operation: Result<String, Box<dyn std::error::Error>> = async {
                let bytes = store.backup_to(&destination).await?;
                let display_path = destination
                    .canonicalize()
                    .unwrap_or_else(|_| destination.clone());
                Ok(serde_json::to_string_pretty(&DbStatus {
                    status: "ok",
                    value: BackupResult {
                        action: "backup",
                        path: display_path.display().to_string(),
                        bytes,
                        integrity_check: "ok",
                    },
                })?)
            }
            .await;
            let close_result = store.close().await;
            let output = operation?;
            close_result?;
            println!("{output}");
        }
        "pre-image" => {
            let Some(action) = pre_image_action else {
                return Err("db pre-image requires an action: status or remove".into());
            };
            db_pre_image(action, &sqlite_url, yes).await?;
        }
        "archive" => {
            let Some(action) = archive_action else {
                return Err("db archive requires an action: status or export-now".into());
            };
            db_archive(action, &sqlite_url).await?;
        }
        unknown => return Err(format!("unknown db command: {unknown}").into()),
    }

    Ok(())
}

async fn config(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let Some(subcommand) = args.first().map(String::as_str) else {
        return Err("config requires a subcommand: show, get, set, export, or import".into());
    };

    let mut sqlite_url: Option<String> = None;
    let mut output_path: Option<PathBuf> = None;
    let mut format = "json".to_string();
    let mut dry_run = false;
    let mut json_output = false;
    let (input_path, key_path, raw_value, mut index) = match subcommand {
        "show" => (None, None, None, 1),
        "get" => {
            let key = args
                .get(1)
                .filter(|value| !value.starts_with('-'))
                .ok_or("config get requires <key.path> as its first argument")?;
            (None, Some(key.clone()), None, 2)
        }
        "set" => {
            let key = args
                .get(1)
                .filter(|value| !value.starts_with('-'))
                .ok_or("config set requires <key.path> <value>")?;
            let value = args
                .get(2)
                .ok_or("config set requires <key.path> <value>")?;
            (None, Some(key.clone()), Some(value.clone()), 3)
        }
        "export" => (None, None, None, 1),
        "import" => {
            let path = args
                .get(1)
                .filter(|value| !value.starts_with('-'))
                .ok_or("config import requires FILE as its first argument")?;
            (Some(PathBuf::from(path)), None, None, 2)
        }
        unknown => return Err(format!("unknown config command: {unknown}").into()),
    };

    while index < args.len() {
        match args[index].as_str() {
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            "--out" if subcommand == "export" => {
                output_path = Some(PathBuf::from(require_value(args, index, "--out")?));
                index += 2;
            }
            "--format" if matches!(subcommand, "show" | "export") => {
                let raw = require_value(args, index, "--format")?;
                let normalized = raw.trim().to_ascii_lowercase();
                if !matches!(normalized.as_str(), "json" | "toml") {
                    return Err(format!("--format must be 'json' or 'toml' (got {raw:?})").into());
                }
                format = normalized;
                index += 2;
            }
            "--json" if matches!(subcommand, "show" | "get" | "set") => {
                json_output = true;
                index += 1;
            }
            "--dry-run" if subcommand == "import" => {
                dry_run = true;
                index += 1;
            }
            other => return Err(format!("unknown config option: {other}").into()),
        }
    }

    let sqlite_url = match sqlite_url {
        Some(url) => url,
        None => default_sqlite_url()?,
    };
    let store = connect_for_db_diagnostic(&sqlite_url).await?;
    let operation: Result<ConfigCommandOutput, Box<dyn std::error::Error>> = async {
        let user_version = store.user_version().await?;
        if user_version < 1 {
            return Err(Refused {
                reason: format!(
                    "user_version check observed {user_version}; the schema v1 migration has not run — stop every TinyTop writer and start the daemon once (it takes the pre-image first; see INSTALL.md)"
                ),
                details: None,
            }
            .into());
        }

        match subcommand {
            "show" => {
                let settings = store.get_settings().await?;
                let doc = serde_json::to_value(&settings)?;
                let contents = if format == "toml" && !json_output {
                    exporter::json_to_toml(&doc)?
                } else {
                    let mut text = serde_json::to_string_pretty(&doc)?;
                    text.push('\n');
                    text
                };
                Ok(ConfigCommandOutput::Success(contents))
            }
            "get" => {
                let key = key_path
                    .as_deref()
                    .ok_or("config get requires <key.path>")?;
                let settings = store.get_settings().await?;
                let doc = serde_json::to_value(&settings)?;
                let value = json_get_dot_path(&doc, key).ok_or_else(|| {
                    format!("unknown settings key {key:?} (run `tinytop config show` to list keys)")
                })?;
                if json_output {
                    Ok(ConfigCommandOutput::Success(serde_json::to_string_pretty(
                        &serde_json::json!({
                            "key": key,
                            "value": value,
                        }),
                    )?))
                } else {
                    let rendered = match value {
                        serde_json::Value::String(s) => s.clone(),
                        other => serde_json::to_string_pretty(other)?,
                    };
                    Ok(ConfigCommandOutput::Success(rendered))
                }
            }
            "set" => {
                let key = key_path
                    .as_deref()
                    .ok_or("config set requires <key.path> <value>")?;
                let raw = raw_value
                    .as_deref()
                    .ok_or("config set requires <key.path> <value>")?;
                let previous = store.get_settings().await?;
                let updated = if key == "mode" {
                    let mut candidate = previous.clone();
                    candidate.apply_mode(raw)?;
                    candidate
                } else {
                    let mut doc = serde_json::to_value(&previous)?;
                    json_set_dot_path(&mut doc, key, raw)?;
                    let candidate: DashboardSettings = serde_json::from_value(doc).map_err(|e| {
                        format!("invalid settings value for {key:?}: {e}")
                    })?;
                    candidate
                };
                updated.validate()?;
                let saved = store.put_settings(&updated).await?;
                let changed_keys = DashboardSettings::changed_keys(&previous, &saved);
                if !changed_keys.is_empty() {
                    let label = format!("CLI updated {}", changed_keys.join(", "));
                    store
                        .record_event(
                            now_ms()?,
                            tinytop_store::HistoryMarkerType::SettingsChange,
                            &label,
                            serde_json::json!({
                                "source": "cli-config-set",
                                "changedKeys": changed_keys,
                            }),
                        )
                        .await?;
                }
                let saved_doc = serde_json::to_value(&saved)?;
                let new_val = json_get_dot_path(&saved_doc, key)
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                if json_output {
                    Ok(ConfigCommandOutput::Success(serde_json::to_string_pretty(
                        &serde_json::json!({
                            "status": "ok",
                            "action": "set",
                            "key": key,
                            "value": new_val,
                            "changedKeys": changed_keys,
                        }),
                    )?))
                } else {
                    Ok(ConfigCommandOutput::Success(format!(
                        "{key} = {}",
                        match &new_val {
                            serde_json::Value::String(s) => s.clone(),
                            other => other.to_string(),
                        }
                    )))
                }
            }
            "export" => {
                let settings = store.get_settings().await?;
                let document =
                    export_document(&settings, now_ms()?, env!("CARGO_PKG_VERSION"));
                let contents = if format == "toml" {
                    let doc_value = serde_json::to_value(&document)?;
                    exporter::json_to_toml(&doc_value)?
                } else {
                    let mut text = serde_json::to_string_pretty(&document)?;
                    text.push('\n');
                    text
                };

                if let Some(path) = output_path {
                    refuse_existing_export_path(&path)?;
                    let temporary = suffixed_path(&path, ".tmp");
                    write_settings_export_temp(&temporary, &contents)?;
                    publish_settings_export_no_clobber(&temporary, &path)?;
                    let absolute_path = path.canonicalize().map_err(|error| {
                        format!(
                            "could not resolve exported settings path {}: {error}",
                            path.display()
                        )
                    })?;
                    Ok(ConfigCommandOutput::Success(serde_json::to_string_pretty(
                        &serde_json::json!({
                            "status": "ok",
                            "action": "export",
                            "format": format,
                            "path": absolute_path.display().to_string(),
                            "bytes": contents.len(),
                        }),
                    )?))
                } else {
                    Ok(ConfigCommandOutput::Success(contents))
                }
            }
            "import" => {
                let input_path = input_path
                    .as_ref()
                    .ok_or("config import requires FILE as its first argument")?;
                let contents = std::fs::read_to_string(input_path).map_err(|error| {
                    format!(
                        "could not read settings document {}: {error}",
                        input_path.display()
                    )
                })?;
                let document: serde_json::Value =
                    serde_json::from_str(&contents).map_err(|error| {
                        format!(
                            "could not parse settings document {} as JSON: {error}",
                            input_path.display()
                        )
                    })?;
                let plan = plan_import(&store, &document, now_ms()?).await?;
                if dry_run {
                    let output = serde_json::to_string_pretty(&plan)?;
                    return Ok(if plan.valid {
                        ConfigCommandOutput::Success(output)
                    } else {
                        ConfigCommandOutput::Failure(output)
                    });
                }
                if !plan.valid {
                    return Err(Refused {
                        reason: format!(
                            "settings document invalid: {}",
                            plan.errors.join("; ")
                        ),
                        details: Some(serde_json::to_value(&plan)?),
                    }
                    .into());
                }

                let outcome = apply_import(&store, &document, now_ms()?).await?;
                let (label, details) = import_marker(&outcome.changed_keys);
                store
                    .record_event(
                        now_ms()?,
                        tinytop_store::HistoryMarkerType::SettingsChange,
                        label,
                        details,
                    )
                    .await?;
                Ok(ConfigCommandOutput::Success(serde_json::to_string_pretty(
                    &serde_json::json!({
                        "status": "ok",
                        "action": "import",
                        "changedKeys": outcome.changed_keys,
                        "wouldDelete": outcome.would_delete,
                        "maintenance": "deferred to the daemon's next tick",
                    }),
                )?))
            }
            _ => unreachable!("config subcommand was validated before opening the store"),
        }
    }
    .await;
    let close_result = store.close().await;
    let output = operation?;
    close_result?;
    match output {
        ConfigCommandOutput::Success(output) => {
            print_config_output(&output);
            Ok(())
        }
        ConfigCommandOutput::Failure(output) => {
            print_config_output(&output);
            Err(OutputAlreadyReported.into())
        }
    }
}

enum ConfigCommandOutput {
    Success(String),
    Failure(String),
}

fn print_config_output(output: &str) {
    print!("{output}");
    if !output.ends_with('\n') {
        println!();
    }
}

fn json_get_dot_path<'a>(root: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut current = root;
    for segment in path.split('.') {
        if segment.is_empty() {
            return None;
        }
        current = current.as_object()?.get(segment)?;
    }
    Some(current)
}

fn json_set_dot_path(
    root: &mut serde_json::Value,
    path: &str,
    raw_value: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let segments: Vec<&str> = path.split('.').collect();
    if segments.is_empty() || segments.iter().any(|s| s.is_empty()) {
        return Err(format!("invalid settings key path {path:?}").into());
    }
    let mut current = root;
    for (idx, segment) in segments.iter().enumerate() {
        let is_last = idx + 1 == segments.len();
        let Some(map) = current.as_object_mut() else {
            return Err(format!(
                "settings key {path:?} cannot traverse non-object segment {segment:?}"
            )
            .into());
        };
        let Some(slot) = map.get_mut(*segment) else {
            return Err(format!(
                "unknown settings key {path:?} (run `tinytop config show` to list valid keys)"
            )
            .into());
        };
        if is_last {
            *slot = coerce_json_scalar(path, slot, raw_value)?;
            return Ok(());
        }
        current = slot;
    }
    Err(format!("unknown settings key {path:?}").into())
}

fn coerce_json_scalar(
    path: &str,
    existing: &serde_json::Value,
    raw: &str,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    match existing {
        serde_json::Value::Bool(_) => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(serde_json::Value::Bool(true)),
            "false" | "0" | "no" | "off" => Ok(serde_json::Value::Bool(false)),
            _ => Err(format!(
                "invalid boolean value {raw:?} for {path:?} (expected true or false)"
            )
            .into()),
        },
        serde_json::Value::Number(num) => {
            if num.is_i64() || num.is_u64() {
                let parsed = raw
                    .trim()
                    .parse::<i64>()
                    .map_err(|_| format!("invalid integer value {raw:?} for {path:?}"))?;
                Ok(serde_json::Value::from(parsed))
            } else {
                let parsed = raw
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| format!("invalid number value {raw:?} for {path:?}"))?;
                if !parsed.is_finite() {
                    return Err(format!("non-finite number {raw:?} for {path:?}").into());
                }
                Ok(serde_json::Value::from(parsed))
            }
        }
        serde_json::Value::String(_) => Ok(serde_json::Value::String(raw.to_string())),
        serde_json::Value::Array(_) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(serde_json::Value::Array(Vec::new()))
            } else if trimmed.starts_with('[') {
                let parsed: serde_json::Value = serde_json::from_str(trimmed)
                    .map_err(|e| format!("invalid JSON array value for {path:?}: {e}"))?;
                if !parsed.is_array() {
                    return Err(format!("expected an array for {path:?}").into());
                }
                Ok(parsed)
            } else {
                let items = trimmed
                    .split(',')
                    .map(|part| part.trim())
                    .filter(|part| !part.is_empty())
                    .map(|part| serde_json::Value::String(part.to_string()))
                    .collect();
                Ok(serde_json::Value::Array(items))
            }
        }
        serde_json::Value::Null => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
                Ok(serde_json::Value::Null)
            } else if let Ok(v) = trimmed.parse::<i64>() {
                Ok(serde_json::Value::from(v))
            } else if let Ok(v) = trimmed.parse::<f64>()
                && v.is_finite()
            {
                Ok(serde_json::Value::from(v))
            } else if trimmed.eq_ignore_ascii_case("true") {
                Ok(serde_json::Value::Bool(true))
            } else if trimmed.eq_ignore_ascii_case("false") {
                Ok(serde_json::Value::Bool(false))
            } else {
                Ok(serde_json::Value::String(raw.to_string()))
            }
        }
        serde_json::Value::Object(_) => Err(format!(
            "cannot assign scalar to object key {path:?}; set a child key such as {path}.<field>"
        )
        .into()),
    }
}

fn mode_capabilities(mode: &str) -> (bool, bool, bool, bool) {
    match mode {
        "dashboard-only" => (true, false, false, false),
        "api-only" => (false, true, true, false),
        "headless" => (false, false, false, true),
        _ => (true, true, true, false),
    }
}

async fn run_mode_cmd(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut target_mode: Option<String> = None;
    let mut sqlite_url: Option<String> = None;
    let mut no_restart = false;
    let mut json_output = false;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            "--no-restart" => {
                no_restart = true;
                index += 1;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            other if !other.starts_with('-') && target_mode.is_none() => {
                target_mode = Some(other.trim().to_ascii_lowercase());
                index += 1;
            }
            other => return Err(format!("unknown mode option or argument: {other}").into()),
        }
    }

    let sqlite_url = match sqlite_url {
        Some(url) => url,
        None => default_sqlite_url()?,
    };

    if let Some(new_mode) = target_mode {
        if !RUNTIME_MODES.contains(&new_mode.as_str()) {
            return Err(format!(
                "invalid mode {new_mode:?} (expected one of: {})",
                RUNTIME_MODES.join(", ")
            )
            .into());
        }
        let store = SqliteHistoryStore::connect(&sqlite_url).await?;
        let operation: Result<
            (String, DashboardSettings, Vec<&'static str>),
            Box<dyn std::error::Error>,
        > = async {
            let previous = store.get_settings().await?;
            let previous_mode = previous.mode.clone();
            let mut updated = previous.clone();
            updated.apply_mode(&new_mode)?;
            updated.validate()?;
            let saved = store.put_settings(&updated).await?;
            let changed_keys = DashboardSettings::changed_keys(&previous, &saved);
            if !changed_keys.is_empty() {
                let label = format!("Mode changed: {previous_mode} -> {}", saved.mode);
                store
                    .record_event(
                        now_ms()?,
                        tinytop_store::HistoryMarkerType::SettingsChange,
                        &label,
                        serde_json::json!({
                            "source": "cli-mode",
                            "from": previous_mode,
                            "to": saved.mode,
                            "changedKeys": changed_keys,
                        }),
                    )
                    .await?;
            }
            Ok((previous_mode, saved, changed_keys))
        }
        .await;
        let close_result = store.close().await;
        let (previous_mode, saved, changed_keys) = operation?;
        close_result?;

        let service_action = if no_restart {
            Some("skipped (--no-restart)".to_string())
        } else {
            match service::restart_if_installed() {
                Ok(Some(msg)) => Some(msg),
                Ok(None) => None,
                Err(err) => {
                    eprintln!("warning: mode saved to SQLite, but service restart failed: {err}");
                    Some(format!("restart failed: {err}"))
                }
            }
        };

        let (dashboard, external_api, mcp, headless) = mode_capabilities(&saved.mode);
        if json_output {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": "ok",
                    "previousMode": previous_mode,
                    "mode": saved.mode,
                    "dashboard": dashboard,
                    "externalApi": external_api,
                    "mcp": mcp,
                    "headless": headless,
                    "changedKeys": changed_keys,
                    "service": service_action,
                }))?
            );
        } else {
            println!("Mode: {} -> {}", previous_mode, saved.mode);
            println!(
                "  dashboard={}, externalApi={}, mcp={}, headless={}",
                dashboard, external_api, mcp, headless
            );
            if let Some(note) = service_action {
                println!("  service: {note}");
            } else {
                println!(
                    "  note: no background service detected; restart `tinytop serve` for listener changes to take effect."
                );
            }
        }
        return Ok(());
    }

    // Read-only mode inspection
    let (mode, db_exists) = if inspect_database_path(&sqlite_url)?.is_some() {
        let store = SqliteHistoryStore::connect_for_inspection(&sqlite_url).await?;
        let settings = store.get_settings().await;
        let close_result = store.close().await;
        let settings = settings?;
        close_result?;
        (settings.mode, true)
    } else {
        ("full".to_string(), false)
    };
    let (dashboard, external_api, mcp, headless) = mode_capabilities(&mode);
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "mode": mode,
                "dashboard": dashboard,
                "externalApi": external_api,
                "mcp": mcp,
                "headless": headless,
                "databaseExists": db_exists,
                "availableModes": RUNTIME_MODES,
            }))?
        );
    } else {
        println!("Mode: {mode}");
        println!(
            "  dashboard={dashboard}, externalApi={external_api}, mcp={mcp}, headless={headless}"
        );
        if !db_exists {
            println!("  note: history database not created yet (showing default mode).");
        }
        println!("  switch with: tinytop mode <full|dashboard-only|api-only|headless>");
    }
    Ok(())
}

fn parse_window_seconds(raw: &str) -> Result<i64, Box<dyn std::error::Error>> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err("--window requires a positive duration (e.g. 15m, 1h, 24h, 7d, 300s)".into());
    }
    let (num_part, multiplier) = if let Some(v) = trimmed.strip_suffix('s') {
        (v, 1i64)
    } else if let Some(v) = trimmed.strip_suffix('m') {
        (v, 60i64)
    } else if let Some(v) = trimmed.strip_suffix('h') {
        (v, 3_600i64)
    } else if let Some(v) = trimmed.strip_suffix('d') {
        (v, 86_400i64)
    } else {
        (trimmed.as_str(), 1i64)
    };
    let value = num_part.parse::<i64>().map_err(|_| {
        format!("invalid --window duration {raw:?} (expected e.g. 300s, 15m, 1h, 24h, 7d)")
    })?;
    if value <= 0 {
        return Err(format!("--window must be positive (got {raw:?})").into());
    }
    value
        .checked_mul(multiplier)
        .ok_or_else(|| format!("--window duration overflow: {raw:?}").into())
}

/// Prints the token that a request needs to change settings (ADR 0046).
/// `--header` prints the whole header line for `curl -H @-`, because a token in
/// an argument can be read by every account on the machine.
fn run_token_cmd(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut sqlite_url = None;
    let mut json_output = false;
    let mut header_output = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            "--header" => {
                header_output = true;
                index += 1;
            }
            other => return Err(format!("unknown token option: {other}").into()),
        }
    }
    if json_output && header_output {
        return Err("use either --header or --json, not both".into());
    }
    let sqlite_url = match sqlite_url {
        Some(url) => url,
        None => default_sqlite_url()?,
    };
    let token = settings_token::SettingsToken::load(&sqlite_url).map_err(|reason| Refused {
        reason,
        details: None,
    })?;
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "status": "ok",
                "token": token.value(),
                "path": token.path.display().to_string(),
            }))?
        );
    } else if header_output {
        println!(
            "{}: {}",
            settings_token::SETTINGS_TOKEN_HEADER,
            token.value()
        );
    } else {
        println!("{}", token.value());
    }
    Ok(())
}

async fn run_export_cmd(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut format_override: Option<String> = None;
    let mut compress_override: Option<String> = None;
    let mut window_sec: Option<i64> = None;
    let mut latest_only = false;
    let mut out_path: Option<String> = None;
    let mut push_remote = false;
    let mut sqlite_url: Option<String> = None;
    let mut json_output = false;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--format" => {
                let raw = require_value(args, index, "--format")?;
                let normalized = raw.trim().to_ascii_lowercase();
                if !EXPORT_FORMATS.contains(&normalized.as_str()) {
                    return Err(format!(
                        "invalid --format {raw:?} (expected one of: {})",
                        EXPORT_FORMATS.join(", ")
                    )
                    .into());
                }
                format_override = Some(normalized);
                index += 2;
            }
            "--compress" => {
                let raw = require_value(args, index, "--compress")?;
                let normalized = raw.trim().to_ascii_lowercase();
                if !EXPORT_COMPRESSIONS.contains(&normalized.as_str()) {
                    return Err(format!(
                        "invalid --compress {raw:?} (expected one of: {})",
                        EXPORT_COMPRESSIONS.join(", ")
                    )
                    .into());
                }
                compress_override = Some(normalized);
                index += 2;
            }
            "--window" => {
                let raw = require_value(args, index, "--window")?;
                window_sec = Some(parse_window_seconds(&raw)?);
                index += 2;
            }
            "--latest" => {
                latest_only = true;
                index += 1;
            }
            "--out" => {
                out_path = Some(require_value(args, index, "--out")?);
                index += 2;
            }
            "--push" => {
                push_remote = true;
                index += 1;
            }
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            other => return Err(format!("unknown export option: {other}").into()),
        }
    }

    let sqlite_url = match sqlite_url {
        Some(url) => url,
        None => default_sqlite_url()?,
    };
    let now = now_ms()?;

    let (settings, mut samples) = if inspect_database_path(&sqlite_url)?.is_some() {
        let store = SqliteHistoryStore::connect_for_inspection(&sqlite_url).await?;
        let operation: Result<(DashboardSettings, Vec<HistorySample>), Box<dyn std::error::Error>> =
            async {
                let settings = store.get_settings().await?;
                let query = if latest_only {
                    HistoryQuery {
                        since_ms: None,
                        until_ms: None,
                        limit: Some(1),
                    }
                } else {
                    let win = window_sec.unwrap_or(settings.export.window_sec.max(60));
                    HistoryQuery {
                        since_ms: Some(now.saturating_sub(win.saturating_mul(1_000))),
                        until_ms: Some(now),
                        limit: Some(10_000),
                    }
                };
                let rows = store.read_history(query).await?;
                Ok((settings, rows))
            }
            .await;
        let close_result = store.close().await;
        let result = operation?;
        close_result?;
        result
    } else if latest_only && !push_remote {
        (DashboardSettings::default(), Vec::new())
    } else {
        let database_path = database_path_from_url(&sqlite_url)?;
        return Err(Refused {
            reason: format!(
                "database {} does not exist; pass --latest for a live one-shot snapshot or start the daemon first",
                database_path.display()
            ),
            details: None,
        }
        .into());
    };

    if samples.is_empty() && latest_only {
        let mut collector = NativeCollector::default();
        let snapshot = collector.collect()?;
        samples.push(HistorySample {
            process_cpu_unreliable: false,
            captured_at_ms: now,
            snapshot,
        });
    }
    if settings.redaction_default {
        redact::redact_samples(&mut samples);
    }

    let format = format_override.unwrap_or_else(|| {
        if push_remote {
            settings.export.format.clone()
        } else {
            "jsonl".to_string()
        }
    });
    let compression = compress_override.unwrap_or_else(|| {
        if let Some(ref path) = out_path
            && path.ends_with(".gz")
        {
            "gzip".to_string()
        } else if push_remote {
            settings.export.compression.clone()
        } else {
            "none".to_string()
        }
    });

    let payload = exporter::encode_samples(&samples, &format, &compression, now)?;

    if push_remote {
        let mut effective_export = settings.export.clone();
        effective_export.enabled = true;
        effective_export.format = format.clone();
        effective_export.compression = compression.clone();
        effective_export.validate()?;
        let hostname = samples
            .last()
            .map(|s| s.snapshot.identity.hostname.clone())
            .unwrap_or_else(|| "host".to_string());
        let receipt = exporter::push_export(&effective_export, &payload, &hostname, now).await?;
        if json_output {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": "ok",
                    "action": "export-push",
                    "destination": receipt.destination,
                    "location": receipt.location,
                    "format": format,
                    "compression": compression,
                    "samples": receipt.sample_count,
                    "bytes": receipt.bytes_written,
                }))?
            );
        } else {
            println!(
                "Exported {} sample(s) ({} bytes, {}/{}) -> [{}] {}",
                receipt.sample_count,
                receipt.bytes_written,
                format,
                compression,
                receipt.destination,
                receipt.location
            );
        }
        return Ok(());
    }

    match out_path.as_deref() {
        None | Some("-") => {
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(&payload.bytes)?;
            stdout.flush()?;
        }
        Some(path_str) => {
            let target = PathBuf::from(path_str);
            exporter::write_local_export(&target, &payload.bytes)?;
            let display_path = target.canonicalize().unwrap_or(target);
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "status": "ok",
                        "action": "export",
                        "path": display_path.display().to_string(),
                        "format": format,
                        "compression": compression,
                        "samples": payload.sample_count,
                        "bytes": payload.bytes.len(),
                    }))?
                );
            } else {
                println!(
                    "Exported {} sample(s) ({} bytes, {}/{}) -> {}",
                    payload.sample_count,
                    payload.bytes.len(),
                    format,
                    compression,
                    display_path.display()
                );
            }
        }
    }

    Ok(())
}

fn refuse_existing_export_path(path: &std::path::Path) -> Result<(), Refused> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Err(existing_export_refusal(path)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Refused {
            reason: format!(
                "could not check whether settings export path {} exists: {error}",
                path.display()
            ),
            details: None,
        }),
    }
}

fn existing_export_refusal(path: &std::path::Path) -> Refused {
    Refused {
        reason: format!(
            "{} exists; remove it or choose another name — config export never overwrites",
            path.display()
        ),
        details: None,
    }
}

fn write_settings_export_temp(
    temporary: &std::path::Path,
    contents: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temporary)
        .map_err(|error| {
            format!(
                "could not create temporary settings export {}: {error}",
                temporary.display()
            )
        })?;
    if let Err(error) = file.write_all(contents.as_bytes()) {
        let error = format!(
            "could not write temporary settings export {}: {error}",
            temporary.display()
        )
        .into();
        drop(file);
        return Err(remove_temp_after_failure(temporary, error));
    }
    if let Err(error) = file.sync_all() {
        let error = format!(
            "could not sync temporary settings export {}: {error}",
            temporary.display()
        )
        .into();
        drop(file);
        return Err(remove_temp_after_failure(temporary, error));
    }
    Ok(())
}

fn remove_temp_after_failure(
    temporary: &std::path::Path,
    error: Box<dyn std::error::Error>,
) -> Box<dyn std::error::Error> {
    match std::fs::remove_file(temporary) {
        Ok(()) => error,
        Err(cleanup_error) => format!(
            "{error}; temporary file {} could not be removed: {cleanup_error}",
            temporary.display()
        )
        .into(),
    }
}

fn publish_settings_export_no_clobber(
    temporary: &std::path::Path,
    target: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    // `rename` is atomic but may replace a target created after a preflight check.
    // A same-directory hard link atomically publishes the synced inode only when
    // the final name is still absent; unlinking the temp then leaves one name.
    match std::fs::hard_link(temporary, target) {
        Ok(()) => {
            std::fs::remove_file(temporary).map_err(|error| {
                format!(
                    "settings export was published at {}, but temporary link {} could not be removed: {error}",
                    target.display(),
                    temporary.display()
                )
            })?;
            sync_settings_export_directory(target)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if let Err(cleanup_error) = std::fs::remove_file(temporary) {
                eprintln!(
                    "settings export refusal cleanup could not remove temporary link {}: {cleanup_error}",
                    temporary.display()
                );
            }
            Err(existing_export_refusal(target).into())
        }
        Err(error) if hard_link_error_supports_rename_fallback(&error) => {
            publish_by_rename_no_clobber(temporary, target)?;
            sync_settings_export_directory(target)
        }
        Err(error) => {
            if let Err(cleanup_error) = std::fs::remove_file(temporary) {
                eprintln!(
                    "settings export publication cleanup could not remove temporary link {}: {cleanup_error}",
                    temporary.display()
                );
            }
            Err(format!(
                "could not publish temporary settings export {} at {} without overwriting: {error}",
                temporary.display(),
                target.display()
            )
            .into())
        }
    }
}

fn hard_link_error_supports_rename_fallback(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::Unsupported {
        return true;
    }
    if !matches!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Other
    ) {
        return false;
    }
    hard_link_raw_os_error_is_unsupported(error.raw_os_error())
}

#[cfg(unix)]
fn hard_link_raw_os_error_is_unsupported(raw_os_error: Option<i32>) -> bool {
    // EPERM is 1 on Unix. ENOTSUP/EOPNOTSUPP are 95 on Linux, 45 or 102
    // across the BSD/Darwin family; no dependency is needed just for errno names.
    matches!(raw_os_error, Some(1 | 45 | 95 | 102))
}

#[cfg(not(unix))]
fn hard_link_raw_os_error_is_unsupported(_raw_os_error: Option<i32>) -> bool {
    false
}

fn publish_by_rename_no_clobber(
    temporary: &std::path::Path,
    target: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    match std::fs::symlink_metadata(target) {
        Ok(_) => {
            if let Err(cleanup_error) = std::fs::remove_file(temporary) {
                eprintln!(
                    "settings export refusal cleanup could not remove temporary file {}: {cleanup_error}",
                    temporary.display()
                );
            }
            return Err(existing_export_refusal(target).into());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            if let Err(cleanup_error) = std::fs::remove_file(temporary) {
                eprintln!(
                    "settings export fallback cleanup could not remove temporary file {}: {cleanup_error}",
                    temporary.display()
                );
            }
            return Err(format!(
                "could not re-check settings export path {} before rename fallback: {error}",
                target.display()
            )
            .into());
        }
    }

    if let Err(error) = std::fs::rename(temporary, target) {
        if let Err(cleanup_error) = std::fs::remove_file(temporary) {
            eprintln!(
                "settings export fallback cleanup could not remove temporary file {}: {cleanup_error}",
                temporary.display()
            );
        }
        return Err(format!(
            "could not publish temporary settings export {} at {} by rename fallback: {error}",
            temporary.display(),
            target.display()
        )
        .into());
    }
    Ok(())
}

#[cfg(unix)]
fn sync_settings_export_directory(
    target: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    std::fs::File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|error| {
            format!(
                "settings export was published at {} but its directory could not be synced: {}: {error}",
                target.display(),
                directory.display()
            )
            .into()
        })
}

#[cfg(not(unix))]
fn sync_settings_export_directory(
    _target: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    Ok(())
}

fn suffixed_path(path: &std::path::Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

async fn db_archive(action: &str, sqlite_url: &str) -> Result<(), Box<dyn std::error::Error>> {
    let store = connect_for_db_diagnostic(sqlite_url).await?;
    let operation: Result<String, Box<dyn std::error::Error>> = async {
        let user_version = store.user_version().await?;
        if user_version < 1 {
            return Err(Refused {
                reason: format!(
                    "user_version check observed {user_version}; the schema v1 migration has not run — stop every TinyTop writer and start the daemon once (it takes the pre-image first; see INSTALL.md)"
                ),
                details: None,
            }
            .into());
        }
        let settings = store.get_settings().await?;
        let paths = archive_paths(store.database_path(), &settings.retention_ladder.archive);
        match action {
            "status" => {
                let schema_state = archive_schema_state(&paths).await?;
                let coverage = store.history_coverage(&settings).await?;
                let manifest = read_archive_manifest(&paths).await?;
                let (next_exportable_months, reason) = if let ArchiveSchemaState::Incomplete {
                    user_version,
                    required_objects,
                } = schema_state
                {
                    (
                        None,
                        Some(format!(
                            "history-archive.sqlite at {} has user_version {user_version} but {required_objects} of 3 required objects; the next L4 move completes the schema; cold export refuses until then",
                            paths.db.display()
                        )),
                    )
                } else if !settings.retention_ladder.l4.enabled {
                    (
                        None,
                        Some(
                            "retentionLadder.l4.enabled is false; no L4 hours expire into the queryable archive — enable L4 with a finite retentionLadder.l4.keepDays"
                                .to_string(),
                        ),
                    )
                } else if settings.retention_ladder.l4.keep_days == 0 {
                    (
                        None,
                        Some(
                            "retentionLadder.l4.keepDays is 0 (forever); no L4 hours expire into the queryable archive — set a finite retentionLadder.l4.keepDays"
                                .to_string(),
                        ),
                    )
                } else {
                    let months_present = archive_months_present(&paths).await?;
                    let candidates = exportable_months(
                        &months_present,
                        &settings.retention_ladder,
                        coverage.archive.cold.exported_until_month.as_deref(),
                        now_ms()?,
                    );
                    let candidate_count = candidates.len().min(MAX_COLD_MONTHS_PER_PASS);
                    (
                        Some(
                            months_ready_to_export(&store, &candidates[..candidate_count]).await?,
                        ),
                        None,
                    )
                };
                Ok(serde_json::to_string_pretty(&DbStatus {
                    status: "ok",
                    value: ArchiveStatusOutput {
                        queryable: coverage.archive.queryable,
                        cold: ArchiveColdStatus {
                            coverage: coverage.archive.cold,
                            manifest,
                            next_exportable_months,
                            reason,
                        },
                    },
                })?)
            }
            "export-now" => {
                if !settings.retention_ladder.archive.cold {
                    return Err(Refused {
                        reason: "retentionLadder.archive.cold must be true for db archive export-now; observed false — enable retentionLadder.archive.cold and retry"
                            .to_string(),
                        details: None,
                    }
                    .into());
                }
                if !settings.retention_ladder.archive.queryable {
                    return Err(Refused {
                        reason: "retentionLadder.archive.queryable must be true for db archive export-now; observed false — enable retentionLadder.archive.queryable and retry"
                            .to_string(),
                        details: None,
                    }
                    .into());
                }
                let written = export_cold_months(
                    &store,
                    &paths,
                    &settings.retention_ladder,
                    now_ms()?,
                )
                .await?;
                Ok(serde_json::to_string_pretty(&DbStatus {
                    status: "ok",
                    value: ArchiveExportOutput {
                        action: "export-now",
                        written,
                    },
                })?)
            }
            unknown => Err(format!("unknown db archive action: {unknown}").into()),
        }
    }
    .await;
    let close_result = store.close().await;
    let output = operation?;
    close_result?;
    println!("{output}");
    Ok(())
}

async fn db_pre_image(
    action: &str,
    sqlite_url: &str,
    yes: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let inspected_database_path = inspect_database_path(sqlite_url)?;
    let raw_database_path = database_path_from_url(sqlite_url)?;
    let database_exists = inspected_database_path.is_some();
    let database_path = inspected_database_path.unwrap_or(raw_database_path);
    let path = pre_image_path(&database_path);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => Some(metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let database_checks = if database_exists {
        let store = SqliteHistoryStore::connect_for_inspection(sqlite_url).await?;
        let operation = async {
            Ok::<_, tinytop_store::StoreError>((
                store.user_version().await?,
                store.integrity_check().await?,
            ))
        }
        .await;
        let close_result = store.close().await;
        let checks = operation?;
        close_result?;
        Some(checks)
    } else {
        None
    };

    match action {
        "status" => println!(
            "{}",
            serde_json::to_string_pretty(&DbStatus {
                status: "ok",
                value: PreImageStatus {
                    path: path.display().to_string(),
                    exists: metadata.is_some(),
                    bytes: metadata.as_ref().map(std::fs::Metadata::len),
                    database_exists,
                    user_version: database_checks.as_ref().map(|(version, _)| *version),
                    integrity_check: database_checks
                        .as_ref()
                        .map(|(_, integrity)| integrity.clone()),
                },
            })?
        ),
        "remove" => {
            let observed_database_checks = database_checks
                .as_ref()
                .map(|(version, integrity)| (*version, integrity.as_str()));
            if let Err(reason) = pre_image_remove_allowed(
                observed_database_checks,
                metadata.is_some(),
                yes,
                &database_path,
            ) {
                return Err(Refused {
                    reason: format!("{reason}; path is {}", path.display()),
                    details: None,
                }
                .into());
            }
            let Some(metadata) = metadata else {
                return Err("pre-image metadata disappeared after removal checks".into());
            };
            let bytes = metadata.len();
            std::fs::remove_file(&path)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&DbStatus {
                    status: "ok",
                    value: PreImageRemoveResult {
                        action: "remove",
                        path: path.display().to_string(),
                        bytes,
                    },
                })?
            );
        }
        unknown => return Err(format!("unknown db pre-image action: {unknown}").into()),
    }

    Ok(())
}

fn pre_image_remove_allowed(
    database_checks: Option<(i64, &str)>,
    pre_image_exists: bool,
    yes: bool,
    database_path: &std::path::Path,
) -> Result<(), String> {
    if !yes {
        return Err(
            "pre-image remove --yes confirmation check observed false; pass --yes to confirm removal"
                .to_string(),
        );
    }
    if !pre_image_exists {
        return Err("pre-image exists check observed false; nothing can be removed".to_string());
    }
    let Some((user_version, integrity)) = database_checks else {
        return Err(format!(
            "database exists check observed false: database {} does not exist; the pre-image may be the only copy — restore or recreate the database before removing it",
            database_path.display()
        ));
    };
    if user_version < 1 {
        return Err(format!(
            "user_version check observed {user_version}; expected at least 1 because the schema v1 migration must run before removal"
        ));
    }
    if integrity != "ok" {
        return Err(format!(
            "integrity_check is {integrity:?}; expected \"ok\" before removing the pre-image"
        ));
    }
    Ok(())
}

async fn serve(args: &[String], defaults: ServeDefaults) -> Result<(), Box<dyn std::error::Error>> {
    let options = parse_serve_options(args, defaults)?;
    packwatch::serve(options).await?;
    Ok(())
}

fn parse_serve_options(
    args: &[String],
    defaults: ServeDefaults,
) -> Result<writer::ServeOptions, Box<dyn std::error::Error>> {
    parse_serve_options_from_env(
        args,
        defaults,
        |key| std::env::var(key).ok(),
        std::env::consts::OS,
    )
}

fn parse_serve_options_from_env<F>(
    args: &[String],
    defaults: ServeDefaults,
    lookup: F,
    os: &str,
) -> Result<writer::ServeOptions, Box<dyn std::error::Error>>
where
    F: Fn(&str) -> Option<String>,
{
    let mut host = lookup(defaults.host_env)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HOST.to_string());
    let mut base_path = lookup("TINYTOP_BASE_PATH").unwrap_or_default();
    let mut port = match lookup(defaults.port_env) {
        Some(raw) => parse_nonzero_port(defaults.port_env, &raw)?,
        None => defaults.default_port,
    };
    let mut sqlite_url: Option<String> = None;
    let mut poll_ms = match lookup("HISTORY_POLL_MS") {
        Some(raw) => parse_nonzero_poll_ms("HISTORY_POLL_MS", &raw)?,
        None => DEFAULT_POLL_MS,
    };
    let mut dashboard_assets = if defaults.include_dashboard
        && !env_flag_truthy(lookup("TINYTOP_DISABLE_DASHBOARD").as_deref())
    {
        dashboard_assets_from_lookup(&lookup)
    } else {
        writer::DashboardAssets::Disabled
    };
    let mut allow_remote = env_flag_truthy(lookup("TINYTOP_ALLOW_REMOTE").as_deref());
    let mut allowed_hosts = match lookup("TINYTOP_ALLOWED_HOSTS") {
        Some(raw) => host_guard::parse_allowed_hosts("TINYTOP_ALLOWED_HOSTS", &raw)?,
        None => Vec::new(),
    };
    let mut auto_port = env_flag_truthy(lookup("TINYTOP_AUTO_PORT").as_deref());
    let mut disable_mcp = env_flag_truthy(lookup("TINYTOP_DISABLE_MCP").as_deref());
    let mut disable_api = env_flag_truthy(lookup("TINYTOP_DISABLE_API").as_deref());
    let mut headless = env_flag_truthy(lookup("TINYTOP_HEADLESS").as_deref());

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--base-path" => {
                base_path = require_value(args, index, "--base-path")?;
                if base_path.is_empty() {
                    return Err("--base-path requires a path".into());
                }
                index += 2;
            }
            "--host" => {
                host = require_value(args, index, "--host")?;
                index += 2;
            }
            "--port" => {
                let raw = require_value(args, index, "--port")?;
                port = parse_nonzero_port("--port", &raw)?;
                index += 2;
            }
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            "--poll-ms" => {
                let raw = require_value(args, index, "--poll-ms")?;
                poll_ms = parse_nonzero_poll_ms("--poll-ms", &raw)?;
                index += 2;
            }
            "--public-dir" => {
                dashboard_assets = writer::DashboardAssets::Directory(PathBuf::from(
                    require_value(args, index, "--public-dir")?,
                ));
                index += 2;
            }
            "--no-dashboard" => {
                dashboard_assets = writer::DashboardAssets::Disabled;
                index += 1;
            }
            "--no-mcp" => {
                disable_mcp = true;
                index += 1;
            }
            "--no-api" => {
                disable_api = true;
                index += 1;
            }
            "--allow-remote" => {
                allow_remote = true;
                index += 1;
            }
            "--allowed-host" => {
                let raw = require_value(args, index, "--allowed-host")?;
                allowed_hosts.extend(host_guard::parse_allowed_hosts("--allowed-host", &raw)?);
                index += 2;
            }
            "--auto-port" => {
                auto_port = true;
                index += 1;
            }
            "--headless" => {
                headless = true;
                index += 1;
            }
            other => return Err(format!("unknown serve option: {other}").into()),
        }
    }
    let sqlite_url = match sqlite_url {
        Some(url) => url,
        None => default_sqlite_url_from_env(&lookup, os)?,
    };

    // Validate host/loopback policy up front so invalid or unintended non-loopback
    // binds fail immediately before opening the database (not needed in headless mode).
    if !headless {
        writer::resolve_bind_addr(&host, port, allow_remote)?;
    }

    Ok(writer::ServeOptions {
        base_path: validate_base_path(base_path)?,
        host,
        port,
        sqlite_url,
        poll_ms,
        dashboard_assets,
        embed_frame_ancestors: lookup("TINYTOP_EMBED_FRAME_ANCESTORS")
            .unwrap_or_else(|| "'self'".to_string()),
        allow_remote,
        allowed_hosts,
        auto_port,
        disable_mcp,
        disable_api,
        headless,
    })
}

fn env_flag_truthy(value: Option<&str>) -> bool {
    matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes")
    )
}

fn parse_nonzero_port(source: &str, raw: &str) -> Result<u16, Box<dyn std::error::Error>> {
    let trimmed = raw.trim();
    let parsed = trimmed
        .parse::<u16>()
        .map_err(|_| format!("{source} must be an integer between 1 and 65535 (got {raw:?})"))?;
    if parsed == 0 {
        return Err(
            format!("{source} must be an integer between 1 and 65535 (got {raw:?})").into(),
        );
    }
    Ok(parsed)
}

fn parse_nonzero_poll_ms(source: &str, raw: &str) -> Result<u64, Box<dyn std::error::Error>> {
    let trimmed = raw.trim();
    let parsed = trimmed.parse::<u64>().map_err(|_| {
        format!("{source} must be a positive integer in milliseconds (got {raw:?})")
    })?;
    if parsed == 0 {
        return Err(
            format!("{source} must be a positive integer in milliseconds (got {raw:?})").into(),
        );
    }
    Ok(parsed)
}

fn require_value(
    args: &[String],
    index: usize,
    option: &'static str,
) -> Result<String, Box<dyn std::error::Error>> {
    args.get(index + 1)
        .cloned()
        .ok_or_else(|| format!("{option} requires a value").into())
}

fn default_sqlite_url() -> Result<String, Box<dyn std::error::Error>> {
    default_sqlite_url_from_env(|key| std::env::var(key).ok(), std::env::consts::OS)
}

fn default_dashboard_port() -> u16 {
    default_dashboard_port_for_os(std::env::consts::OS)
}

fn default_dashboard_port_for_os(os: &str) -> u16 {
    if os == "windows" {
        DEFAULT_WINDOWS_DASHBOARD_PORT
    } else {
        DEFAULT_DASHBOARD_PORT
    }
}

fn default_sqlite_url_from_env<F>(lookup: F, os: &str) -> Result<String, Box<dyn std::error::Error>>
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(value) = lookup("TINYTOP_HISTORY_DB").filter(|value| !value.trim().is_empty()) {
        return normalize_sqlite_url(&value);
    }

    let path = if os == "windows" {
        if let Some(local_app_data) =
            lookup("LOCALAPPDATA").filter(|value| !value.trim().is_empty())
        {
            PathBuf::from(local_app_data)
                .join("TinyTop")
                .join("state")
                .join("history.sqlite")
        } else if let Some(user_profile) =
            lookup("USERPROFILE").filter(|value| !value.trim().is_empty())
        {
            PathBuf::from(user_profile)
                .join("AppData")
                .join("Local")
                .join("TinyTop")
                .join("state")
                .join("history.sqlite")
        } else {
            return Err(
                "TINYTOP_HISTORY_DB is unset and neither LOCALAPPDATA nor USERPROFILE is available"
                    .into(),
            );
        }
    } else if let Some(xdg_data_home) =
        lookup("XDG_DATA_HOME").filter(|value| !value.trim().is_empty())
    {
        PathBuf::from(xdg_data_home)
            .join("tinytop")
            .join("history.sqlite")
    } else {
        let home = lookup("HOME")
            .filter(|value| !value.trim().is_empty())
            .ok_or("TINYTOP_HISTORY_DB is unset and neither XDG_DATA_HOME nor HOME is available")?;
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("tinytop")
            .join("history.sqlite")
    };

    normalize_sqlite_url(&path.to_string_lossy())
}

fn normalize_sqlite_url(value: &str) -> Result<String, Box<dyn std::error::Error>> {
    if value.starts_with("sqlite:") {
        return Ok(value.to_string());
    }

    let expanded = expand_home(value)?;
    Ok(format!("sqlite://{}", expanded.display()))
}

async fn connect_for_db_diagnostic(
    sqlite_url: &str,
) -> Result<SqliteHistoryStore, Box<dyn std::error::Error>> {
    if inspect_database_path(sqlite_url)?.is_some() {
        return Ok(SqliteHistoryStore::connect_for_inspection(sqlite_url).await?);
    }
    let database_path = database_path_from_url(sqlite_url)?;
    Err(Refused {
        reason: format!(
            "database {} does not exist; nothing was created — check the path or start the daemon once",
            database_path.display()
        ),
        details: None,
    }
    .into())
}

fn expand_home(value: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if value == "~" {
        return Ok(PathBuf::from(std::env::var("HOME")?));
    }

    if let Some(rest) = value.strip_prefix("~/") {
        return Ok(PathBuf::from(std::env::var("HOME")?).join(rest));
    }

    Ok(PathBuf::from(value))
}

fn dashboard_assets_from_lookup<F>(lookup: &F) -> writer::DashboardAssets
where
    F: Fn(&str) -> Option<String>,
{
    lookup("TINYTOP_PUBLIC_DIR")
        .filter(|value| !value.trim().is_empty())
        .map(|path| writer::DashboardAssets::Directory(PathBuf::from(path)))
        .unwrap_or(writer::DashboardAssets::Embedded)
}

fn now_ms() -> Result<i64, Box<dyn std::error::Error>> {
    let duration = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(i64::try_from(duration.as_millis())?)
}

async fn run_mcp(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let default_port = default_dashboard_port();
    let mut daemon_url = std::env::var("TINYTOP_URL")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let mut sqlite_url: Option<String> = None;
    let mut standalone = false;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--url" => {
                daemon_url = Some(require_value(args, index, "--url")?);
                index += 2;
            }
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            "--standalone" => {
                standalone = true;
                index += 1;
            }
            other => return Err(format!("unknown mcp option: {other}").into()),
        }
    }

    if sqlite_url.is_none() {
        sqlite_url = default_sqlite_url().ok();
    }

    if !standalone && daemon_url.is_none() {
        daemon_url = Some(default_service_url(
            DEFAULT_HOST,
            default_port,
            std::env::var("TINYTOP_BASE_PATH").unwrap_or_default(),
        )?);
    }
    mcp::run_stdio(mcp::StdioOptions {
        daemon_url,
        sqlite_url,
        standalone,
    })
    .await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PortCheckOutput {
    host: String,
    requested_port: u16,
    status: &'static str,
    selected_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tinytop_version: Option<String>,
}

async fn run_port(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let sub = args.first().map(String::as_str).unwrap_or("check");
    if sub != "check" {
        return Err(format!("unknown port subcommand: {sub} (expected 'check')").into());
    }

    let mut host = std::env::var("HOST")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HOST.to_string());
    let mut port = std::env::var("PORT")
        .ok()
        .and_then(|raw| parse_nonzero_port("PORT", &raw).ok())
        .unwrap_or_else(default_dashboard_port);
    let mut pick_free = false;
    let mut print_port = false;
    let mut json_output = false;

    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--host" => {
                host = require_value(args, index, "--host")?;
                index += 2;
            }
            "--port" => {
                let raw = require_value(args, index, "--port")?;
                port = parse_nonzero_port("--port", &raw)?;
                index += 2;
            }
            "--pick-free" => {
                pick_free = true;
                index += 1;
            }
            "--print-port" => {
                print_port = true;
                index += 1;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            other => return Err(format!("unknown port check option: {other}").into()),
        }
    }

    let addr = writer::resolve_bind_addr(&host, port, true)?;
    let (status, selected_port, tinytop_version) = match std::net::TcpListener::bind(addr) {
        Ok(_listener) => ("available", Some(port), None),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            if let Some(version) = probe_tinytop_version(&host, port).await {
                ("tinytop", Some(port), Some(version))
            } else if pick_free {
                ("in_use", writer::find_free_port(addr.ip()), None)
            } else {
                ("in_use", None, None)
            }
        }
        Err(error) => {
            return Err(format!("failed to probe {host}:{port}: {error}").into());
        }
    };

    if print_port {
        if let Some(p) = selected_port {
            println!("{p}");
            return Ok(());
        }
        return Err(
            format!("port {port} on {host} is already in use and no free port was found").into(),
        );
    }

    let output = PortCheckOutput {
        host: host.clone(),
        requested_port: port,
        status,
        selected_port,
        tinytop_version,
    };

    if json_output {
        println!("{}", serde_json::to_string_pretty(&output)?);
    } else {
        match status {
            "available" => println!("Port {port} on {host} is available."),
            "tinytop" => println!(
                "Port {port} on {host} is already serving TinyTop v{}.",
                output.tinytop_version.as_deref().unwrap_or("unknown")
            ),
            _ => {
                if let Some(alt) = selected_port {
                    println!(
                        "Port {port} on {host} is in use by another process; suggested free port: {alt}."
                    );
                } else {
                    println!("Port {port} on {host} is in use by another process.");
                }
            }
        }
    }

    if status == "in_use" && selected_port.is_none() {
        return Err(OutputAlreadyReported.into());
    }
    Ok(())
}

async fn probe_tinytop_version(host: &str, port: u16) -> Option<String> {
    let connect_host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let url = format!("http://{connect_host}:{port}/api/version");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(800))
        .build()
        .ok()?;
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    let body = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    if body.get("app").and_then(serde_json::Value::as_str) == Some("tinytop") {
        Some(
            body.get("version")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
        )
    } else {
        None
    }
}

async fn run_service_cmd(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let action = args.first().map(String::as_str).unwrap_or("status");
    let mut host = std::env::var("HOST")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HOST.to_string());
    let mut base_path = std::env::var("TINYTOP_BASE_PATH").ok().unwrap_or_default();
    let mut port = std::env::var("PORT")
        .ok()
        .and_then(|raw| parse_nonzero_port("PORT", &raw).ok())
        .unwrap_or_else(default_dashboard_port);
    let mut sqlite_url: Option<String> = None;
    let mut start_now = false;
    let mut no_ctl = false;
    let mut headless = false;

    let mut index = if args.is_empty() { 0 } else { 1 };
    while index < args.len() {
        match args[index].as_str() {
            "--now" => {
                start_now = true;
                index += 1;
            }
            "--no-start" | "--no-ctl" => {
                no_ctl = true;
                index += 1;
            }
            "--headless" => {
                headless = true;
                index += 1;
            }
            "--rust" => {
                index += 1;
            }
            "--base-path" => {
                base_path = require_value(args, index, "--base-path")?;
                if base_path.is_empty() {
                    return Err("--base-path requires a path".into());
                }
                index += 2;
            }
            "--host" => {
                host = require_value(args, index, "--host")?;
                index += 2;
            }
            "--port" => {
                let raw = require_value(args, index, "--port")?;
                port = parse_nonzero_port("--port", &raw)?;
                index += 2;
            }
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            other => return Err(format!("unknown service option: {other}").into()),
        }
    }

    let sqlite_url = match sqlite_url {
        Some(url) => url,
        None => default_sqlite_url()?,
    };
    let sqlite_path = database_path_from_url(&sqlite_url)?.display().to_string();
    let executable = std::env::current_exe()?.display().to_string();

    service::run_service(
        action,
        &service::ServiceConfig {
            base_path: validate_base_path(base_path)?,
            executable,
            host,
            port,
            sqlite_path,
            start_now,
            no_ctl,
            headless,
        },
    )
}

async fn run_status_cmd(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut host = std::env::var("HOST")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HOST.to_string());
    let mut base_path = std::env::var("TINYTOP_BASE_PATH").ok().unwrap_or_default();
    let mut port = std::env::var("PORT")
        .ok()
        .and_then(|raw| parse_nonzero_port("PORT", &raw).ok())
        .unwrap_or_else(default_dashboard_port);
    let mut sqlite_url: Option<String> = None;
    let mut json_output = false;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--base-path" => {
                base_path = require_value(args, index, "--base-path")?;
                if base_path.is_empty() {
                    return Err("--base-path requires a path".into());
                }
                index += 2;
            }
            "--host" => {
                host = require_value(args, index, "--host")?;
                index += 2;
            }
            "--port" => {
                let raw = require_value(args, index, "--port")?;
                port = parse_nonzero_port("--port", &raw)?;
                index += 2;
            }
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            other => return Err(format!("unknown status option: {other}").into()),
        }
    }

    let sqlite_url = match sqlite_url {
        Some(url) => url,
        None => default_sqlite_url().unwrap_or_else(|_| "unavailable".to_string()),
    };
    service::run_status(
        &host,
        port,
        &validate_base_path(base_path)?,
        &sqlite_url,
        json_output,
    )
    .await
}

async fn run_llm_guide(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut full = false;
    let mut json_output = false;
    let mut host = std::env::var("HOST")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HOST.to_string());
    let mut port = std::env::var("PORT")
        .ok()
        .and_then(|raw| parse_nonzero_port("PORT", &raw).ok())
        .unwrap_or_else(default_dashboard_port);
    let mut daemon_url = std::env::var("TINYTOP_URL")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let mut sqlite_url: Option<String> = None;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--full" => {
                full = true;
                index += 1;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            "--url" => {
                daemon_url = Some(require_value(args, index, "--url")?);
                index += 2;
            }
            "--host" => {
                host = require_value(args, index, "--host")?;
                index += 2;
            }
            "--port" => {
                let raw = require_value(args, index, "--port")?;
                port = parse_nonzero_port("--port", &raw)?;
                index += 2;
            }
            "--sqlite" => {
                sqlite_url = Some(normalize_sqlite_url(&require_value(
                    args, index, "--sqlite",
                )?)?);
                index += 2;
            }
            other => return Err(format!("unknown --llm-guide option: {other}").into()),
        }
    }

    let daemon_url = match daemon_url {
        Some(url) => url,
        None => default_service_url(
            &host,
            port,
            std::env::var("TINYTOP_BASE_PATH").unwrap_or_default(),
        )?,
    };
    let sqlite_url = match sqlite_url {
        Some(url) => url,
        None => default_sqlite_url().unwrap_or_else(|_| "unavailable".to_string()),
    };

    let guide = llm_guide::render(&llm_guide::LlmGuideOptions {
        full,
        host,
        port,
        daemon_url,
        sqlite_url,
    })
    .await;
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "schema_version": 1,
                "name": "tinytop",
                "version": writer::product_version(),
                "full": full,
                "guide": guide,
            }))?
        );
    } else {
        print!("{guide}");
    }
    Ok(())
}

fn default_service_url(host: &str, port: u16, path: String) -> Result<String, String> {
    Ok(format!("http://{host}:{port}{}", validate_base_path(path)?))
}

fn validate_base_path(path: String) -> Result<String, String> {
    if path.is_empty()
        || (!matches!(path.as_str(), "/health" | "/api/version")
            && path.starts_with('/')
            && path[1..].split('/').all(|part| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            }))
    {
        Ok(path)
    } else {
        Err(
            "--base-path must be a path like /tools/mon with plain segments and no trailing slash. /health and /api/version are reserved"
                .into(),
        )
    }
}
#[test]
fn base_path_segments() {
    assert_eq!(
        default_service_url("localhost", 4274, "/tools/mon".into()).unwrap(),
        "http://localhost:4274/tools/mon"
    );
    assert!(default_service_url("localhost", 4274, "/bad//path".into()).is_err());
    for path in ["", "/tools/mon", "/a.b/-_1"] {
        assert!(validate_base_path(path.into()).is_ok());
    }
    for path in [
        "mon",
        "/health",
        "/api/version",
        "/",
        "/a/",
        "//a",
        "/a/..",
        "/.",
        "/%2f",
        "/a?b",
        "/a#b",
        "/a b",
        r"/a\b",
        "/x\n",
    ] {
        assert!(validate_base_path(path.into()).is_err(), "{path}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::path::Path;
    use std::sync::{Mutex, MutexGuard};

    static TINYTOP_HISTORY_DB_ENV_LOCK: Mutex<()> = Mutex::new(());

    struct ScopedHistoryDbEnv {
        previous: Option<OsString>,
        _lock: MutexGuard<'static, ()>,
    }

    impl ScopedHistoryDbEnv {
        fn point_to(path: &Path) -> Self {
            let lock = TINYTOP_HISTORY_DB_ENV_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let previous = std::env::var_os("TINYTOP_HISTORY_DB");
            // SAFETY: this guard serializes the only test that reads
            // TINYTOP_HISTORY_DB from the process environment and restores it on drop.
            unsafe { std::env::set_var("TINYTOP_HISTORY_DB", path) };
            Self {
                previous,
                _lock: lock,
            }
        }
    }

    impl Drop for ScopedHistoryDbEnv {
        fn drop(&mut self) {
            // SAFETY: the mutex remains held while the original value is restored.
            unsafe {
                match self.previous.take() {
                    Some(value) => std::env::set_var("TINYTOP_HISTORY_DB", value),
                    None => std::env::remove_var("TINYTOP_HISTORY_DB"),
                }
            }
        }
    }

    struct CollectFixture {
        directory: PathBuf,
    }

    impl CollectFixture {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time should be after the Unix epoch")
                .as_nanos();
            let directory = std::env::temp_dir().join(format!(
                "tinytop-collect-{label}-{}-{stamp}",
                std::process::id()
            ));
            std::fs::create_dir_all(&directory)
                .expect("collect fixture directory should be created");
            Self { directory }
        }

        fn database(&self, name: &str) -> (PathBuf, String) {
            let path = self.directory.join(name);
            let url = format!("sqlite://{}", path.display());
            (path, url)
        }
    }

    impl Drop for CollectFixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.directory).ok();
        }
    }

    fn env_lookup(values: HashMap<&'static str, &'static str>) -> impl Fn(&str) -> Option<String> {
        move |key| values.get(key).map(|value| value.to_string())
    }

    #[tokio::test]
    async fn collect_with_sqlite_honours_persisted_top_process_count() {
        // Break caught: ignoring each target DB's settings makes the 1- and 2-process collections equal.
        let fixture = CollectFixture::new("persisted-top-process-count");
        let mut default_stdout = Vec::new();
        collect_to(&["--json".to_string()], &mut default_stdout)
            .await
            .expect("hermetic default collection should succeed");
        let default_snapshot: serde_json::Value = serde_json::from_slice(&default_stdout)
            .expect("default collection stdout should be snapshot JSON");
        let default_process_count = default_snapshot["processes"]
            .as_array()
            .expect("snapshot processes should be an array")
            .len();
        assert!(
            default_process_count >= 2,
            "host exposes only {default_process_count} process(es); this test requires at least 2 to distinguish topProcessCount=1 from topProcessCount=2"
        );

        let (_one_process_database_path, one_process_database_url) =
            fixture.database("one-process.sqlite");
        let store = SqliteHistoryStore::connect(&one_process_database_url)
            .await
            .expect("one-process fixture database should open");
        let mut settings = store
            .get_settings()
            .await
            .expect("default settings should load");
        settings.top_process_count = 1;
        store
            .put_settings(&settings)
            .await
            .expect("topProcessCount=1 should persist");
        store.close().await.expect("fixture store should close");

        let mut one_process_stdout = Vec::new();
        collect_to(
            &[
                "--json".to_string(),
                "--sqlite".to_string(),
                one_process_database_url.clone(),
            ],
            &mut one_process_stdout,
        )
        .await
        .expect("collect with topProcessCount=1 should succeed");

        let store = SqliteHistoryStore::connect_for_inspection(&one_process_database_url)
            .await
            .expect("one-process database should reopen for inspection");
        let history = store
            .read_history(tinytop_store::HistoryQuery::default())
            .await
            .expect("inserted snapshot should be readable");
        assert_eq!(history.len(), 1);
        let one_process_count = history[0].snapshot.processes.len();
        assert_eq!(
            crate::writer::tests::assert_two_process_lists(crate::writer::tests::process_ranks(
                &history[0].snapshot
            )),
            1,
            "the assembled snapshot carries both lists"
        );
        let stored = store
            .read_history_processes(tinytop_store::HistoryQuery::default())
            .await
            .expect("inserted process rows should be readable");
        assert_eq!(stored.captures.len(), 1);
        assert_eq!(
            crate::writer::tests::assert_stored_process_rows(&stored.captures[0].processes, 1),
            one_process_count,
            "the assembled snapshot and the process rows must agree"
        );
        store.close().await.expect("inspection store should close");
        let one_cpu_list = printed_cpu_list(&one_process_stdout);
        assert_eq!(
            printed_process_count(&one_process_stdout),
            one_process_count,
            "every collected process row must be inserted"
        );

        let (_two_process_database_path, two_process_database_url) =
            fixture.database("two-process.sqlite");
        let store = SqliteHistoryStore::connect(&two_process_database_url)
            .await
            .expect("two-process fixture database should open");
        let mut settings = store
            .get_settings()
            .await
            .expect("default settings should load");
        settings.top_process_count = 2;
        store
            .put_settings(&settings)
            .await
            .expect("topProcessCount=2 should persist");
        store.close().await.expect("fixture store should close");

        let mut two_process_stdout = Vec::new();
        collect_to(
            &[
                "--json".to_string(),
                "--sqlite".to_string(),
                two_process_database_url.clone(),
            ],
            &mut two_process_stdout,
        )
        .await
        .expect("collect with topProcessCount=2 should succeed");

        let store = SqliteHistoryStore::connect_for_inspection(&two_process_database_url)
            .await
            .expect("two-process database should reopen for inspection");
        let history = store
            .read_history(tinytop_store::HistoryQuery::default())
            .await
            .expect("inserted snapshot should be readable");
        assert_eq!(history.len(), 1);
        let two_process_count = history[0].snapshot.processes.len();
        assert_eq!(
            crate::writer::tests::assert_two_process_lists(crate::writer::tests::process_ranks(
                &history[0].snapshot
            )),
            2,
            "the assembled snapshot carries both lists"
        );
        let stored = store
            .read_history_processes(tinytop_store::HistoryQuery::default())
            .await
            .expect("inserted process rows should be readable");
        assert_eq!(stored.captures.len(), 1);
        assert_eq!(
            crate::writer::tests::assert_stored_process_rows(&stored.captures[0].processes, 2),
            two_process_count,
            "the assembled snapshot and the process rows must agree"
        );
        store.close().await.expect("inspection store should close");
        let two_cpu_list = printed_cpu_list(&two_process_stdout);
        assert_eq!(
            printed_process_count(&two_process_stdout),
            two_process_count,
            "every collected process row must be inserted"
        );

        // The count is the length of each list (CPU and memory); a sample is
        // their union, so the row counts 1..=2 and 2..=4 can overlap and only
        // the list lengths are strictly ordered.
        assert!(
            one_cpu_list < two_cpu_list,
            "topProcessCount=1 collected a CPU list of {one_cpu_list} and topProcessCount=2 one of {two_cpu_list}; database-specific settings must produce strict ordering"
        );
        assert_eq!(
            one_cpu_list, 1,
            "persisted topProcessCount=1 must collect exactly one process per list"
        );
        assert_eq!(
            two_cpu_list, 2,
            "persisted topProcessCount=2 must collect exactly two processes per list"
        );
        assert!(
            (1..=2).contains(&one_process_count),
            "topProcessCount=1 inserted {one_process_count} rows"
        );
        assert!(
            (2..=4).contains(&two_process_count),
            "topProcessCount=2 inserted {two_process_count} rows"
        );
        eprintln!(
            "process rows: bare default={default_process_count}, topProcessCount=1={one_process_count}, topProcessCount=2={two_process_count}"
        );
    }

    fn printed_processes(stdout: &[u8]) -> Vec<serde_json::Value> {
        let snapshot: serde_json::Value =
            serde_json::from_slice(stdout).expect("collection stdout should be snapshot JSON");
        snapshot["processes"]
            .as_array()
            .expect("snapshot processes should be an array")
            .clone()
    }

    fn printed_process_count(stdout: &[u8]) -> usize {
        printed_processes(stdout).len()
    }

    /// The length of the CPU list in a printed snapshot, after checking that
    /// its process rows are a well-formed pair of lists.
    fn printed_cpu_list(stdout: &[u8]) -> usize {
        crate::writer::tests::assert_two_process_lists(printed_processes(stdout).iter().map(
            |process| {
                let rank = |key: &str| {
                    process[key]
                        .as_u64()
                        .map(|rank| u32::try_from(rank).expect("rank fits u32"))
                };
                (rank("cpuRank"), rank("memoryRank"))
            },
        ))
    }

    #[tokio::test]
    async fn collect_without_sqlite_opens_no_database() {
        // Break caught: bare debug collection resolves and creates the live/default SQLite path.
        let fixture = CollectFixture::new("no-sqlite");
        let database_path = fixture.directory.join("default-history.sqlite");
        let _history_db_env = ScopedHistoryDbEnv::point_to(&database_path);
        let mut stdout = Vec::new();

        collect_to(&["--json".to_string()], &mut stdout)
            .await
            .expect("collect without SQLite should succeed");

        let snapshot: serde_json::Value =
            serde_json::from_slice(&stdout).expect("stdout should remain snapshot JSON");
        assert!(
            snapshot.get("timestamp").is_some(),
            "snapshot JSON should carry a timestamp"
        );
        assert!(
            snapshot
                .get("processes")
                .and_then(serde_json::Value::as_array)
                .is_some(),
            "snapshot JSON should carry a processes array"
        );
        assert!(
            !database_path.exists(),
            "collect without --sqlite must not create the default database"
        );
    }

    #[tokio::test]
    async fn collect_with_sqlite_fails_loudly_when_the_store_cannot_be_opened() {
        // Break caught: an unusable store silently falls back to a successful default collection.
        let fixture = CollectFixture::new("unopenable-store");
        let regular_file = fixture.directory.join("not-a-directory");
        std::fs::write(&regular_file, b"fixture")
            .expect("regular-file parent fixture should be written");
        let database_path = regular_file.join("history.sqlite");
        let database_url = format!("sqlite://{}", database_path.display());
        let mut stdout = Vec::new();

        let result = collect_to(
            &["--json".to_string(), "--sqlite".to_string(), database_url],
            &mut stdout,
        )
        .await;

        assert!(result.is_err(), "an unopenable store must abort collect");
        assert!(
            stdout.is_empty(),
            "a failed collect must not print success JSON to stdout"
        );
        assert!(!database_path.exists());
    }

    #[test]
    fn windows_dashboard_default_port_avoids_wsl_dashboard_default() {
        assert_eq!(default_dashboard_port_for_os("windows"), 4275);
        assert_eq!(default_dashboard_port_for_os("linux"), 4274);
        assert_eq!(default_dashboard_port_for_os("macos"), 4274);
    }

    #[test]
    fn windows_default_sqlite_url_uses_localappdata_state_path() {
        let fixture = tempfile::tempdir().unwrap();
        let local_app_data = fixture.path().join("Local AppData");
        let user_profile = fixture.path().join("User Profile");
        let lookup = |key: &str| match key {
            "LOCALAPPDATA" => Some(local_app_data.to_string_lossy().into_owned()),
            "USERPROFILE" => Some(user_profile.to_string_lossy().into_owned()),
            _ => None,
        };

        let url = default_sqlite_url_from_env(lookup, "windows").unwrap();

        let expected = local_app_data
            .join("TinyTop")
            .join("state")
            .join("history.sqlite");
        assert_eq!(url, format!("sqlite://{}", expected.display()));
        assert!(fixture.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn windows_default_sqlite_url_falls_back_to_userprofile() {
        let fixture = tempfile::tempdir().unwrap();
        let user_profile = fixture.path().join("User Profile");
        let expected = user_profile
            .join("AppData")
            .join("Local")
            .join("TinyTop")
            .join("state")
            .join("history.sqlite");

        for local_app_data in [None, Some(" ")] {
            let lookup = |key: &str| match key {
                "LOCALAPPDATA" => local_app_data.map(str::to_owned),
                "USERPROFILE" => Some(user_profile.to_string_lossy().into_owned()),
                _ => None,
            };
            let url = default_sqlite_url_from_env(lookup, "windows").unwrap();
            assert_eq!(url, format!("sqlite://{}", expected.display()));
        }
        assert!(fixture.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn settings_export_directory_sync_succeeds_for_a_temp_directory() {
        // Break caught: a successful settings export is reported before its directory entry is durable.
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time should be after the Unix epoch")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "tinytop-config-directory-sync-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory should be created");
        let target = directory.join("settings.json");

        sync_settings_export_directory(&target)
            .expect("the settings export directory should be syncable");

        std::fs::remove_dir_all(&directory).expect("fixture directory should be removable");
    }

    #[test]
    fn settings_export_failure_cleanup_removes_the_temporary_file() {
        // Break caught: a failed temporary-file write strands the create-new path for the next export.
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time should be after the Unix epoch")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "tinytop-config-temp-cleanup-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory should be created");
        let temporary = directory.join("settings.json.tmp");
        std::fs::write(&temporary, b"partial").expect("temporary export should be written");

        let error = remove_temp_after_failure(&temporary, "original write failure".into());

        assert_eq!(error.to_string(), "original write failure");
        assert!(!temporary.exists());
        std::fs::remove_dir_all(&directory).expect("fixture directory should be removable");
    }

    #[test]
    fn settings_export_failure_cleanup_reports_a_stranded_path() {
        // Break caught: cleanup failure hides either the original error or the stranded path.
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time should be after the Unix epoch")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "tinytop-config-temp-stranded-{}-{stamp}",
            std::process::id()
        ));
        let temporary = directory.join("settings.json.tmp");
        std::fs::create_dir_all(&temporary).expect("temporary directory fixture should be created");
        std::fs::write(temporary.join("child"), b"not empty")
            .expect("temporary directory should be non-empty");

        let error = remove_temp_after_failure(&temporary, "original sync failure".into());
        let message = error.to_string();

        assert!(message.contains("original sync failure"));
        assert!(message.contains(&format!(
            "temporary file {} could not be removed",
            temporary.display()
        )));
        assert!(temporary.exists());
        std::fs::remove_dir_all(&directory).expect("fixture directory should be removable");
    }

    #[test]
    fn settings_export_publication_refuses_a_destination_created_after_temp_write() {
        // Break caught: a destination created after the preflight check is overwritten by rename.
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time should be after the Unix epoch")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "tinytop-config-publish-race-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory should be created");
        let target = directory.join("settings.json");
        let temporary = suffixed_path(&target, ".tmp");
        std::fs::write(&temporary, b"candidate").expect("temporary export should be written");
        std::fs::write(&target, b"competitor").expect("competing destination should be written");

        let error = publish_settings_export_no_clobber(&temporary, &target)
            .expect_err("publication must refuse a destination that appeared after temp creation");
        let refusal = error
            .downcast_ref::<Refused>()
            .expect("publication race should retain the structured refusal");

        assert_eq!(
            refusal.reason,
            format!(
                "{} exists; remove it or choose another name — config export never overwrites",
                target.display()
            )
        );
        assert_eq!(
            std::fs::read(&target).expect("competing destination should remain readable"),
            b"competitor"
        );
        assert!(!temporary.exists());
        std::fs::remove_dir_all(&directory).expect("fixture directory should be removable");
    }

    #[test]
    fn settings_export_rename_fallback_publishes_an_absent_destination() {
        // Break caught: filesystems without hard-link support cannot publish an export at all.
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time should be after the Unix epoch")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "tinytop-config-rename-publish-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory should be created");
        let target = directory.join("settings.json");
        let temporary = suffixed_path(&target, ".tmp");
        std::fs::write(&temporary, b"candidate").expect("temporary export should be written");

        publish_by_rename_no_clobber(&temporary, &target)
            .expect("rename fallback should publish an absent destination");

        assert_eq!(
            std::fs::read(&target).expect("published destination should be readable"),
            b"candidate"
        );
        assert!(!temporary.exists());
        std::fs::remove_dir_all(&directory).expect("fixture directory should be removable");
    }

    #[test]
    fn settings_export_rename_fallback_refuses_an_existing_destination() {
        // Break caught: the fallback replaces a destination found by its final pre-rename check.
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time should be after the Unix epoch")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "tinytop-config-rename-refuse-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory should be created");
        let target = directory.join("settings.json");
        let temporary = suffixed_path(&target, ".tmp");
        std::fs::write(&temporary, b"candidate").expect("temporary export should be written");
        std::fs::write(&target, b"competitor").expect("competing destination should be written");

        let error = publish_by_rename_no_clobber(&temporary, &target)
            .expect_err("rename fallback must refuse an existing destination");
        let refusal = error
            .downcast_ref::<Refused>()
            .expect("rename fallback should retain the structured refusal");

        assert!(refusal.reason.contains("never overwrites"));
        assert_eq!(
            std::fs::read(&target).expect("competing destination should remain readable"),
            b"competitor"
        );
        assert!(!temporary.exists());
        std::fs::remove_dir_all(&directory).expect("fixture directory should be removable");
    }

    #[test]
    fn pre_image_remove_predicate_refuses_without_yes() {
        let reason = pre_image_remove_allowed(
            Some((1, "ok")),
            true,
            false,
            std::path::Path::new("h.sqlite"),
        )
        .expect_err("removal without --yes must be refused");

        assert!(reason.contains("--yes"));
        assert!(reason.contains("false"));
    }

    #[test]
    fn pre_image_remove_predicate_refuses_when_absent() {
        let reason = pre_image_remove_allowed(
            Some((1, "ok")),
            false,
            true,
            std::path::Path::new("h.sqlite"),
        )
        .expect_err("an absent pre-image must be refused");

        assert!(reason.contains("exists"));
        assert!(reason.contains("false"));
    }

    #[test]
    fn pre_image_remove_predicate_refuses_when_database_is_missing() {
        let reason = pre_image_remove_allowed(None, true, true, std::path::Path::new("h.sqlite"))
            .expect_err("a missing database must be refused");

        assert!(reason.contains("database exists"));
        assert!(reason.contains("false"));
        assert!(reason.contains("h.sqlite"));
    }

    #[test]
    fn pre_image_remove_predicate_refuses_before_schema_v1() {
        let reason = pre_image_remove_allowed(
            Some((0, "ok")),
            true,
            true,
            std::path::Path::new("h.sqlite"),
        )
        .expect_err("removal before schema v1 must be refused");

        assert!(reason.contains("user_version"));
        assert!(reason.contains('0'));
    }

    #[test]
    fn pre_image_remove_predicate_refuses_failed_integrity_check() {
        let reason = pre_image_remove_allowed(
            Some((1, "database disk image is malformed")),
            true,
            true,
            std::path::Path::new("h.sqlite"),
        )
        .expect_err("removal after a failed integrity check must be refused");

        assert!(reason.contains("integrity_check"));
        assert!(reason.contains("database disk image is malformed"));
    }

    #[test]
    fn unix_default_sqlite_url_prefers_tinytop_history_db_then_xdg_data_home_then_home() {
        let mut values = HashMap::new();
        values.insert("HOME", "/home/michel");
        values.insert("XDG_DATA_HOME", "/srv/xdg-data");
        values.insert("TINYTOP_HISTORY_DB", "/srv/custom/history.sqlite");
        assert_eq!(
            default_sqlite_url_from_env(env_lookup(values), "linux").unwrap(),
            "sqlite:///srv/custom/history.sqlite"
        );

        let mut xdg_only = HashMap::new();
        xdg_only.insert("HOME", "/home/michel");
        xdg_only.insert("XDG_DATA_HOME", "/srv/xdg-data");
        xdg_only.insert("TINYTOP_HISTORY_DB", "");
        assert_eq!(
            default_sqlite_url_from_env(env_lookup(xdg_only), "linux").unwrap(),
            format!(
                "sqlite://{}",
                std::path::Path::new("/srv/xdg-data")
                    .join("tinytop")
                    .join("history.sqlite")
                    .display()
            )
        );

        let mut home_only = HashMap::new();
        home_only.insert("HOME", "/home/michel");
        home_only.insert("XDG_DATA_HOME", "");
        assert_eq!(
            default_sqlite_url_from_env(env_lookup(home_only), "linux").unwrap(),
            format!(
                "sqlite://{}",
                std::path::Path::new("/home/michel")
                    .join(".local")
                    .join("share")
                    .join("tinytop")
                    .join("history.sqlite")
                    .display()
            )
        );
    }

    #[test]
    fn parse_serve_options_rejects_invalid_port_and_poll_env_values() {
        let mut bad_port = HashMap::new();
        bad_port.insert("HOME", "/home/michel");
        bad_port.insert("PORT", "not-a-port");
        let err = parse_serve_options_from_env(
            &[],
            ServeDefaults::dashboard(),
            env_lookup(bad_port),
            "linux",
        )
        .expect_err("invalid PORT env must fail loudly");
        assert!(err.to_string().contains("PORT"));

        let mut zero_port = HashMap::new();
        zero_port.insert("HOME", "/home/michel");
        zero_port.insert("HISTORY_WRITER_PORT", "0");
        let err = parse_serve_options_from_env(
            &[],
            ServeDefaults::writer(),
            env_lookup(zero_port),
            "linux",
        )
        .expect_err("zero HISTORY_WRITER_PORT must fail loudly");
        assert!(err.to_string().contains("HISTORY_WRITER_PORT"));

        let mut bad_poll = HashMap::new();
        bad_poll.insert("HOME", "/home/michel");
        bad_poll.insert("HISTORY_POLL_MS", "0");
        let err = parse_serve_options_from_env(
            &[],
            ServeDefaults::dashboard(),
            env_lookup(bad_poll),
            "linux",
        )
        .expect_err("zero HISTORY_POLL_MS must fail loudly");
        assert!(err.to_string().contains("HISTORY_POLL_MS"));

        let mut valid_env = HashMap::new();
        valid_env.insert("HOME", "/home/michel");
        valid_env.insert("PORT", "4310");
        valid_env.insert("HISTORY_POLL_MS", "2000");
        let opts = parse_serve_options_from_env(
            &[],
            ServeDefaults::dashboard(),
            env_lookup(valid_env),
            "linux",
        )
        .expect("valid PORT and HISTORY_POLL_MS should parse");
        assert_eq!(opts.port, 4310);
        assert_eq!(opts.poll_ms, 2000);
    }

    #[test]
    fn parse_serve_options_enforces_loopback_unless_allow_remote_is_set() {
        let mut base = HashMap::new();
        base.insert("HOME", "/home/michel");

        let err = parse_serve_options_from_env(
            &["--host".to_string(), "0.0.0.0".to_string()],
            ServeDefaults::dashboard(),
            env_lookup(base.clone()),
            "linux",
        )
        .expect_err("0.0.0.0 must be refused without --allow-remote");
        assert!(err.to_string().contains("--allow-remote"));

        let opts = parse_serve_options_from_env(
            &[
                "--host".to_string(),
                "0.0.0.0".to_string(),
                "--allow-remote".to_string(),
            ],
            ServeDefaults::dashboard(),
            env_lookup(base.clone()),
            "linux",
        )
        .expect("--allow-remote must permit 0.0.0.0");
        assert!(opts.allow_remote);
        assert_eq!(opts.host, "0.0.0.0");

        let mut env_remote = base.clone();
        env_remote.insert("HOST", "::");
        env_remote.insert("TINYTOP_ALLOW_REMOTE", "1");
        let opts = parse_serve_options_from_env(
            &[],
            ServeDefaults::dashboard(),
            env_lookup(env_remote),
            "linux",
        )
        .expect("TINYTOP_ALLOW_REMOTE=1 must permit ::");
        assert!(opts.allow_remote);

        let opts = parse_serve_options_from_env(
            &["--host".to_string(), "localhost".to_string()],
            ServeDefaults::dashboard(),
            env_lookup(base),
            "linux",
        )
        .expect("localhost must be accepted without --allow-remote");
        assert_eq!(opts.host, "localhost");
        assert!(!opts.allow_remote);
        assert!(opts.allowed_hosts.is_empty());
    }

    #[test]
    fn parse_serve_options_collects_allowed_hosts_from_env_and_flags() {
        let env = HashMap::from([
            ("HOME", "/home/michel"),
            ("TINYTOP_ALLOWED_HOSTS", "mon.example, box.example"),
        ]);
        let opts = parse_serve_options_from_env(
            &["--allowed-host".to_string(), "nas.example".to_string()],
            ServeDefaults::dashboard(),
            env_lookup(env.clone()),
            "linux",
        )
        .expect("host names should parse");
        assert_eq!(
            opts.allowed_hosts,
            ["mon.example", "box.example", "nas.example"]
        );

        let error = parse_serve_options_from_env(
            &[
                "--allowed-host".to_string(),
                "https://nas.example".to_string(),
            ],
            ServeDefaults::dashboard(),
            env_lookup(env),
            "linux",
        )
        .expect_err("a URL is not a host name");
        assert!(error.to_string().starts_with("--allowed-host"));
    }

    #[test]
    fn pre_image_remove_predicate_allows_every_check_to_pass() {
        pre_image_remove_allowed(
            Some((1, "ok")),
            true,
            true,
            std::path::Path::new("h.sqlite"),
        )
        .expect("removal should be allowed after every check passes");
    }
}
