//! Native cross-platform background service management (`tinytop service ...`)
//! and health diagnostics (`tinytop status` / `tinytop doctor`).
//!
//! - **Linux / WSL:** `systemd --user` (`~/.config/systemd/user/tinytop.service`)
//! - **macOS:** `launchd` LaunchAgent (`~/Library/LaunchAgents/io.tinytop.agent.plist`, ADR 0043)
//! - **Windows:** Per-user Scheduled Task (`TinyTop`, zero-admin, ADR 0043)

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::PathBuf;
use std::{path::Path, process::Command, time::Duration};

use serde_json::Value as JsonValue;
use tinytop_store::{SqliteHistoryStore, database_path_from_url};

use crate::{help, writer};

#[cfg(any(target_os = "linux", windows, test))]
fn path_arg(cfg: &ServiceConfig) -> String {
    if cfg.base_path.is_empty() {
        String::new()
    } else {
        format!(" --base-path {}", cfg.base_path)
    }
}
#[derive(Debug, Clone)]
pub struct ServiceConfig {
    pub base_path: String,
    pub executable: String,
    pub host: String,
    pub port: u16,
    pub sqlite_path: String,
    pub start_now: bool,
    pub no_ctl: bool,
    pub headless: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn reject_newlines(label: &str, value: &str) -> Result<(), String> {
    if value.contains('\n') || value.contains('\r') {
        return Err(format!("{label} must not contain newline characters"));
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn systemd_escape(value: &str) -> Result<String, String> {
    reject_newlines("systemd unit value", value)?;
    Ok(value.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(any(target_os = "macos", test))]
fn xml_escape(value: &str) -> Result<String, String> {
    reject_newlines("launchd plist value", value)?;
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    Ok(out)
}

#[cfg(any(target_os = "linux", test))]
pub fn render_systemd_unit(cfg: &ServiceConfig) -> Result<String, String> {
    let exe = systemd_escape(&cfg.executable)?;
    let host = systemd_escape(&cfg.host)?;
    let db = systemd_escape(&cfg.sqlite_path)?;
    if cfg.headless {
        return Ok(format!(
            "[Unit]\n\
Description=TinyTop workstation monitor (headless collector)\n\
After=network-online.target\n\
Wants=network-online.target\n\
\n\
[Service]\n\
Type=simple\n\
Environment=\"TINYTOP_HEADLESS=1\"\n\
Environment=\"TINYTOP_HISTORY_DB={db}\"\n\
ExecStart={exe} serve --headless --sqlite \"{db}\"\n\
Restart=on-failure\n\
RestartSec=3\n\
\n\
[Install]\n\
WantedBy=default.target\n"
        ));
    }
    Ok(format!(
        "[Unit]\n\
Description=TinyTop workstation monitor and local dashboard\n\
After=network-online.target\n\
Wants=network-online.target\n\
\n\
[Service]\n\
Type=simple\n\
Environment=\"HOST={host}\"\n\
Environment=\"PORT={port}\"\n\
Environment=\"TINYTOP_HISTORY_DB={db}\"\n\
ExecStart={exe} serve --host {host} --port {port} --sqlite \"{db}\"{path}\n\
Restart=on-failure\n\
RestartSec=3\n\
\n\
[Install]\n\
WantedBy=default.target\n",
        port = cfg.port,
        path = path_arg(cfg),
    ))
}

#[cfg(any(target_os = "macos", test))]
pub fn render_launchd_plist(cfg: &ServiceConfig, log_dir: &Path) -> Result<String, String> {
    let path = if cfg.base_path.is_empty() {
        String::new()
    } else {
        format!(
            "    <string>--base-path</string><string>{}</string>\n",
            xml_escape(&cfg.base_path)?
        )
    };
    let exe = xml_escape(&cfg.executable)?;
    let host = xml_escape(&cfg.host)?;
    let port = xml_escape(&cfg.port.to_string())?;
    let db = xml_escape(&cfg.sqlite_path)?;
    let out_log = xml_escape(&log_dir.join("tinytop.out.log").display().to_string())?;
    let err_log = xml_escape(&log_dir.join("tinytop.err.log").display().to_string())?;

    let (program_args, env_vars) = if cfg.headless {
        (
            format!(
                "    <string>{exe}</string>\n\
    <string>serve</string>\n\
    <string>--headless</string>\n\
    <string>--sqlite</string>\n\
    <string>{db}</string>\n"
            ),
            format!(
                "    <key>TINYTOP_HEADLESS</key>\n\
    <string>1</string>\n\
    <key>TINYTOP_HISTORY_DB</key>\n\
    <string>{db}</string>\n"
            ),
        )
    } else {
        (
            format!(
                "    <string>{exe}</string>\n\
    <string>serve</string>\n\
    <string>--host</string>\n\
    <string>{host}</string>\n\
    <string>--port</string>\n\
    <string>{port}</string>\n\
    <string>--sqlite</string>\n\
    <string>{db}</string>\n{path}"
            ),
            format!(
                "    <key>HOST</key>\n\
    <string>{host}</string>\n\
    <key>PORT</key>\n\
    <string>{port}</string>\n\
    <key>TINYTOP_HISTORY_DB</key>\n\
    <string>{db}</string>\n"
            ),
        )
    };

    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>Label</key>\n\
  <string>io.tinytop.agent</string>\n\
  <key>ProgramArguments</key>\n\
  <array>\n\
{program_args}  </array>\n\
  <key>EnvironmentVariables</key>\n\
  <dict>\n\
{env_vars}  </dict>\n\
  <key>RunAtLoad</key>\n\
  <true/>\n\
  <key>KeepAlive</key>\n\
  <true/>\n\
  <key>StandardOutPath</key>\n\
  <string>{out_log}</string>\n\
  <key>StandardErrorPath</key>\n\
  <string>{err_log}</string>\n\
</dict>\n\
</plist>\n"
    ))
}

#[cfg(target_os = "linux")]
fn systemd_unit_path() -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Ok(dir) = std::env::var("TINYTOP_SYSTEMD_UNIT_DIR")
        && !dir.trim().is_empty()
    {
        return Ok(PathBuf::from(dir).join("tinytop.service"));
    }
    let home = std::env::var("HOME")
        .map_err(|_| "HOME is unset and TINYTOP_SYSTEMD_UNIT_DIR is not specified")?;
    Ok(PathBuf::from(home)
        .join(".config")
        .join("systemd")
        .join("user")
        .join("tinytop.service"))
}

#[cfg(target_os = "macos")]
fn launchd_plist_path() -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Ok(dir) = std::env::var("TINYTOP_LAUNCHD_DIR")
        && !dir.trim().is_empty()
    {
        return Ok(PathBuf::from(dir).join("io.tinytop.agent.plist"));
    }
    let home = std::env::var("HOME")
        .map_err(|_| "HOME is unset and TINYTOP_LAUNCHD_DIR is not specified")?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join("io.tinytop.agent.plist"))
}

#[cfg(target_os = "macos")]
fn launchd_log_dir() -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Ok(dir) = std::env::var("TINYTOP_LOG_DIR")
        && !dir.trim().is_empty()
    {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::var("HOME").map_err(|_| "HOME is unset")?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("Logs")
        .join("TinyTop"))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn run_checked(program: &str, args: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let status = Command::new(program).args(args).status()?;
    if !status.success() {
        return Err(format!("{program} {} failed with status {status}", args.join(" ")).into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn launchd_domain() -> String {
    let uid = Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "501".to_string());
    format!("gui/{uid}")
}

pub fn run_service(action: &str, cfg: &ServiceConfig) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    {
        run_linux_systemd(action, cfg)
    }
    #[cfg(target_os = "macos")]
    {
        run_macos_launchd(action, cfg)
    }
    #[cfg(target_os = "windows")]
    {
        run_windows_task(action, cfg)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (action, cfg);
        Err("service management is supported on Linux, macOS, and Windows".into())
    }
}

#[cfg(target_os = "linux")]
fn run_linux_systemd(action: &str, cfg: &ServiceConfig) -> Result<(), Box<dyn std::error::Error>> {
    let unit_path = systemd_unit_path()?;
    match action {
        "render" => {
            print!("{}", render_systemd_unit(cfg)?);
            Ok(())
        }
        "install" => {
            // Create history's new ancestors privately before a unit directory
            // can create an overlapping ancestor with the process umask.
            if let Some(db_parent) = Path::new(&cfg.sqlite_path).parent() {
                tinytop_store::private_files::create_private_dir_all(db_parent)?;
            }
            if let Some(parent) = unit_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let content = render_systemd_unit(cfg)?;
            std::fs::write(&unit_path, content)?;
            println!("Installed systemd user service: {}", unit_path.display());
            if !cfg.no_ctl {
                run_checked("systemctl", &["--user", "daemon-reload"])?;
                if cfg.start_now {
                    run_checked("systemctl", &["--user", "enable", "tinytop.service"])?;
                    run_checked("systemctl", &["--user", "restart", "tinytop.service"])?;
                    println!(
                        "Enabled and started tinytop.service (http://{}:{}{})",
                        cfg.host, cfg.port, cfg.base_path
                    );
                } else {
                    run_checked("systemctl", &["--user", "enable", "tinytop.service"])?;
                    println!("Enabled tinytop.service. Start with: tinytop service start");
                }
            }
            Ok(())
        }
        "uninstall" => {
            if !cfg.no_ctl {
                let _ = Command::new("systemctl")
                    .args(["--user", "disable", "--now", "tinytop.service"])
                    .status();
            }
            if unit_path.exists() {
                std::fs::remove_file(&unit_path)?;
            }
            if !cfg.no_ctl {
                let _ = Command::new("systemctl")
                    .args(["--user", "daemon-reload"])
                    .status();
            }
            println!("Removed systemd user service: {}", unit_path.display());
            Ok(())
        }
        "start" | "stop" | "restart" => run_checked("systemctl", &["--user", action, "tinytop.service"]),
        "status" => {
            let state = if unit_path.exists() {
                "installed"
            } else {
                "not installed"
            };
            println!("Unit: {} ({state})", unit_path.display());
            if !cfg.no_ctl && unit_path.exists() {
                let _ = Command::new("systemctl")
                    .args(["--user", "status", "--no-pager", "tinytop.service"])
                    .status();
            }
            Ok(())
        }
        "logs" => run_checked("journalctl", &["--user", "-u", "tinytop.service", "-f"]),
        other => Err(format!(
            "unknown service action: {other} (expected render|install|uninstall|start|stop|restart|status|logs)"
        )
        .into()),
    }
}

#[cfg(target_os = "macos")]
fn run_macos_launchd(action: &str, cfg: &ServiceConfig) -> Result<(), Box<dyn std::error::Error>> {
    let plist_path = launchd_plist_path()?;
    let log_dir = launchd_log_dir()?;
    match action {
        "render" => {
            print!("{}", render_launchd_plist(cfg, &log_dir)?);
            Ok(())
        }
        "install" => {
            // Plist/log locations may share a new ancestor with history. Create
            // that ancestor privately before either ordinary directory tree.
            if let Some(db_parent) = Path::new(&cfg.sqlite_path).parent() {
                tinytop_store::private_files::create_private_dir_all(db_parent)?;
            }
            if let Some(parent) = plist_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::create_dir_all(&log_dir)?;
            let content = render_launchd_plist(cfg, &log_dir)?;
            std::fs::write(&plist_path, content)?;
            println!("Installed macOS LaunchAgent: {}", plist_path.display());
            if cfg.start_now && !cfg.no_ctl {
                let domain = launchd_domain();
                let target = format!("{domain}/io.tinytop.agent");
                let _ = Command::new("launchctl").args(["bootout", &target]).status();
                let plist_str = plist_path.to_string_lossy().to_string();
                run_checked("launchctl", &["bootstrap", &domain, &plist_str])?;
                println!(
                    "Loaded and started io.tinytop.agent (http://{}:{}{})",
                    cfg.host, cfg.port, cfg.base_path
                );
            }
            Ok(())
        }
        "uninstall" => {
            if !cfg.no_ctl {
                let target = format!("{}/io.tinytop.agent", launchd_domain());
                let _ = Command::new("launchctl").args(["bootout", &target]).status();
            }
            if plist_path.exists() {
                std::fs::remove_file(&plist_path)?;
            }
            println!("Removed macOS LaunchAgent: {}", plist_path.display());
            Ok(())
        }
        "start" => {
            let domain = launchd_domain();
            let plist_str = plist_path.to_string_lossy().to_string();
            let target = format!("{domain}/io.tinytop.agent");
            let boot = Command::new("launchctl")
                .args(["bootstrap", &domain, &plist_str])
                .status()?;
            if !boot.success() {
                run_checked("launchctl", &["kickstart", "-k", &target])?;
            }
            println!("Started io.tinytop.agent.");
            Ok(())
        }
        "stop" => {
            let target = format!("{}/io.tinytop.agent", launchd_domain());
            let _ = Command::new("launchctl").args(["bootout", &target]).status();
            println!("Stopped io.tinytop.agent.");
            Ok(())
        }
        "restart" => {
            let domain = launchd_domain();
            let target = format!("{domain}/io.tinytop.agent");
            let plist_str = plist_path.to_string_lossy().to_string();
            let kick = Command::new("launchctl")
                .args(["kickstart", "-k", &target])
                .status()?;
            if !kick.success() {
                let _ = Command::new("launchctl").args(["bootout", &target]).status();
                run_checked("launchctl", &["bootstrap", &domain, &plist_str])?;
            }
            println!("Restarted io.tinytop.agent.");
            Ok(())
        }
        "status" => {
            let state = if plist_path.exists() {
                "installed"
            } else {
                "not installed"
            };
            println!("Plist: {} ({state})", plist_path.display());
            if !cfg.no_ctl && plist_path.exists() {
                let target = format!("{}/io.tinytop.agent", launchd_domain());
                let _ = Command::new("launchctl").args(["print", &target]).status();
            }
            Ok(())
        }
        "logs" => {
            let out_log = log_dir.join("tinytop.out.log");
            let err_log = log_dir.join("tinytop.err.log");
            if !out_log.exists() && !err_log.exists() {
                println!("No TinyTop launchd logs found in {}", log_dir.display());
                return Ok(());
            }
            let out_s = out_log.to_string_lossy().to_string();
            let err_s = err_log.to_string_lossy().to_string();
            run_checked("tail", &["-n", "80", "-f", &out_s, &err_s])
        }
        other => Err(format!(
            "unknown service action: {other} (expected render|install|uninstall|start|stop|restart|status|logs)"
        )
        .into()),
    }
}

#[cfg(target_os = "windows")]
fn run_powershell(script: &str) -> Result<(), Box<dyn std::error::Error>> {
    // Isolate PSModulePath so Windows PowerShell 5.1 always autoloads ScheduledTasks
    // even when tinytop is invoked from PowerShell 7 (pwsh).
    let status = Command::new("powershell.exe")
        .env_remove("PSModulePath")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .status()?;
    if !status.success() {
        return Err(format!("PowerShell ScheduledTask command failed with status {status}").into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn ps_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(target_os = "windows")]
fn run_windows_task(action: &str, cfg: &ServiceConfig) -> Result<(), Box<dyn std::error::Error>> {
    let args_str = if cfg.headless {
        format!("serve --headless --sqlite \"{}\"", cfg.sqlite_path)
    } else {
        format!(
            "serve --host {} --port {} --sqlite \"{}\"{}",
            cfg.host,
            cfg.port,
            cfg.sqlite_path,
            path_arg(cfg)
        )
    };
    match action {
        "render" => {
            println!("TaskName: TinyTop (per-user Scheduled Task, no Administrator elevation required)");
            println!("Execute:  {}", cfg.executable);
            println!("Args:     {args_str}");
            println!("Trigger:  AtLogOn (Interactive, RunLevel=Limited, Hidden, RestartCount=3)");
            Ok(())
        }
        "install" => {
            if let Some(db_parent) = Path::new(&cfg.sqlite_path).parent() {
                tinytop_store::private_files::create_private_dir_all(db_parent)?;
            }
            let exe_q = ps_single_quote(&cfg.executable);
            let args_q = ps_single_quote(&args_str);
            let start_stmt = if cfg.start_now && !cfg.no_ctl {
                "Start-ScheduledTask -TaskName 'TinyTop'"
            } else {
                ""
            };
            let script = format!(
                "$ErrorActionPreference = 'Stop'; \
$existing = Get-ScheduledTask -TaskName 'TinyTop' -ErrorAction SilentlyContinue; \
if ($existing) {{ Unregister-ScheduledTask -TaskName 'TinyTop' -Confirm:$false }}; \
$action = New-ScheduledTaskAction -Execute {exe_q} -Argument {args_q}; \
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME; \
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Limited; \
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Hidden -MultipleInstances IgnoreNew -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1); \
Register-ScheduledTask -TaskName 'TinyTop' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Description 'TinyTop workstation monitor and local dashboard (per-user startup task, ADR 0043)' | Out-Null; \
{start_stmt}"
            );
            run_powershell(&script)?;
            println!("Installed per-user Windows startup task 'TinyTop' (no Administrator elevation required).");
            if cfg.start_now {
                println!("Started TinyTop (http://{}:{}{})", cfg.host, cfg.port, cfg.base_path);
            } else {
                println!("Start with: tinytop service start");
            }
            Ok(())
        }
        "uninstall" => {
            let script = "$ErrorActionPreference = 'Stop'; \
$t = Get-ScheduledTask -TaskName 'TinyTop' -ErrorAction SilentlyContinue; \
if ($t) { if ($t.State -eq 'Running') { Stop-ScheduledTask -TaskName 'TinyTop' -ErrorAction SilentlyContinue }; Unregister-ScheduledTask -TaskName 'TinyTop' -Confirm:$false; Write-Host 'Removed TinyTop Windows startup task.' } else { Write-Host 'TinyTop Windows startup task is not installed.' }";
            run_powershell(script)
        }
        "start" => run_powershell("$ErrorActionPreference='Stop'; Start-ScheduledTask -TaskName 'TinyTop'; Write-Host 'Started TinyTop.'"),
        "stop" => run_powershell("$ErrorActionPreference='Stop'; Stop-ScheduledTask -TaskName 'TinyTop'; Write-Host 'Stopped TinyTop.'"),
        "restart" => run_powershell("$ErrorActionPreference='Stop'; Stop-ScheduledTask -TaskName 'TinyTop' -ErrorAction SilentlyContinue; Start-Sleep -Seconds 1; Start-ScheduledTask -TaskName 'TinyTop'; Write-Host 'Restarted TinyTop.'"),
        "status" => run_powershell("$t = Get-ScheduledTask -TaskName 'TinyTop' -ErrorAction SilentlyContinue; if ($t) { Write-Host \"Task: TinyTop ($($t.State))\" } else { Write-Host 'Task: TinyTop (not installed)' }"),
        "logs" => {
            println!("Foreground logs print to stdout/stderr when running `tinytop serve`.");
            Ok(())
        }
        other => Err(format!(
            "unknown service action: {other} (expected render|install|uninstall|start|stop|restart|status|logs)"
        )
        .into()),
    }
}

/// Restarts the installed user-level background service (if one is installed)
/// so runtime mode changes (`tinytop mode <mode>`) take effect immediately.
pub fn restart_if_installed() -> Result<Option<String>, Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    {
        let unit_path = systemd_unit_path()?;
        if !unit_path.exists() {
            return Ok(None);
        }
        run_checked("systemctl", &["--user", "restart", "tinytop.service"])?;
        Ok(Some("systemd user service restarted".to_string()))
    }
    #[cfg(target_os = "macos")]
    {
        let plist_path = launchd_plist_path()?;
        if !plist_path.exists() {
            return Ok(None);
        }
        let domain = launchd_domain();
        let target = format!("{domain}/io.tinytop.agent");
        let plist_str = plist_path.to_string_lossy().to_string();
        let kick = Command::new("launchctl")
            .args(["kickstart", "-k", &target])
            .status()?;
        if !kick.success() {
            let _ = Command::new("launchctl")
                .args(["bootout", &target])
                .status();
            run_checked("launchctl", &["bootstrap", &domain, &plist_str])?;
        }
        Ok(Some("launchd LaunchAgent restarted".to_string()))
    }
    #[cfg(target_os = "windows")]
    {
        let output = Command::new("powershell.exe")
            .env_remove("PSModulePath")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                "$t = Get-ScheduledTask -TaskName 'TinyTop' -ErrorAction SilentlyContinue; if ($t) { Stop-ScheduledTask -TaskName 'TinyTop' -ErrorAction SilentlyContinue; Start-Sleep -Seconds 1; Start-ScheduledTask -TaskName 'TinyTop'; Write-Output 'restarted' }",
            ])
            .output()?;
        if !output.status.success() {
            return Err(format!(
                "failed to restart TinyTop Windows startup task: status {}",
                output.status
            )
            .into());
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        if stdout.trim() == "restarted" {
            Ok(Some("Windows startup task restarted".to_string()))
        } else {
            Ok(None)
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Ok(None)
    }
}

#[cfg(target_os = "linux")]
fn sata_hint(sys: &Path) -> Option<&'static str> {
    if sys.join("module/drivetemp").is_dir() {
        return None;
    }
    // NVMe and virtual SCSI disks alone do not require drivetemp.
    std::fs::read_dir(sys.join("block")).ok()?.flatten().any(|entry|{
        entry.path().join("device").canonicalize().is_ok_and(|device| {
            device.ancestors().filter_map(|p|p.file_name()?.to_str()).any(|name|
                name.strip_prefix("ata").is_some_and(|n| !n.is_empty() && n.bytes().all(|b|b.is_ascii_digit())))
        })
    }).then_some("SATA disk detected. To expose temperatures, load the driver with sudo modprobe drivetemp. Reading temperatures can delay spin-down.")
}

/// Runs `tinytop status` / `tinytop doctor` directly from the Rust binary.
pub async fn run_status(
    host: &str,
    port: u16,
    base_path: &str,
    sqlite_url: &str,
    json_output: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let version = writer::product_version();
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "unknown".to_string());
    let base_url = format!("http://{host}:{port}{base_path}");
    let mcp_url = format!("{base_url}/mcp");

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()?;
    let daemon = match client.get(format!("{base_url}/api/version")).send().await {
        Ok(resp) if resp.status().is_success() => resp
            .bytes()
            .await
            .ok()
            .and_then(|b| serde_json::from_slice::<JsonValue>(&b).ok())
            .filter(|v| v.get("app").and_then(JsonValue::as_str) == Some("tinytop")),
        _ => None,
    };

    let port_state = if daemon.is_some() {
        "tinytop"
    } else {
        writer::resolve_bind_addr(host, port, true)
            .ok()
            .map(|addr| match std::net::TcpListener::bind(addr) {
                Ok(_) => "port available",
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    "port in use by another process"
                }
                Err(_) => "port status unknown",
            })
            .unwrap_or("port status unknown")
    };

    let (db_display, db_exists, db_bytes) = match database_path_from_url(sqlite_url) {
        Ok(path) => match std::fs::metadata(&path) {
            Ok(meta) => (path.display().to_string(), true, Some(meta.len())),
            Err(_) => (path.display().to_string(), false, None),
        },
        Err(_) => (sqlite_url.to_string(), false, None),
    };

    let persisted_settings = if db_exists {
        if let Ok(store) = SqliteHistoryStore::connect_for_inspection(sqlite_url).await {
            let settings = store.get_settings().await.ok();
            let _ = store.close().await;
            settings
        } else {
            None
        }
    } else {
        None
    };
    #[cfg(target_os = "linux")]
    let drive_hint = sata_hint(Path::new("/sys"));
    #[cfg(not(target_os = "linux"))]
    let drive_hint: Option<&str> = None;
    let persisted_mode = persisted_settings
        .as_ref()
        .map(|s| s.mode.as_str())
        .unwrap_or("full");

    #[cfg(target_os = "linux")]
    let service_info: Option<(&str, String, bool)> = systemd_unit_path()
        .ok()
        .map(|p| ("systemd user", p.display().to_string(), p.exists()));
    #[cfg(target_os = "macos")]
    let service_info: Option<(&str, String, bool)> = launchd_plist_path()
        .ok()
        .map(|p| ("launchd LaunchAgent", p.display().to_string(), p.exists()));
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let service_info: Option<(&str, String, bool)> = None;

    if json_output {
        let daemon_json = if let Some(ref info) = daemon {
            serde_json::json!({
                "running": true,
                "mode": persisted_mode,
                "version": info.get("version").and_then(JsonValue::as_str),
                "pid": info.pointer("/daemon/pid").and_then(JsonValue::as_u64),
                "executable": info.pointer("/daemon/install/executable").and_then(JsonValue::as_str),
                "lagMs": info.pointer("/sampler/lagMs").and_then(JsonValue::as_u64),
            })
        } else {
            serde_json::json!({
                "running": false,
                "mode": persisted_mode,
                "headless": persisted_mode == "headless",
                "portState": port_state,
            })
        };
        let service_json = service_info.as_ref().map(|(kind, path, installed)| {
            serde_json::json!({
                "manager": kind,
                "path": path,
                "installed": installed,
            })
        });
        let export_json = persisted_settings.as_ref().map(|s| {
            serde_json::json!({
                "enabled": s.export.enabled,
                "destination": s.export.destination,
                "format": s.export.format,
                "compression": s.export.compression,
                "intervalSec": s.export.interval_sec,
            })
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "name": "tinytop",
                "version": version,
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "binary": exe,
                "mode": persisted_mode,
                "dashboardUrl": base_url,
                "mcpUrl": mcp_url,
                "daemon": daemon_json,
                "sataTemperatureHint": drive_hint,
                "export": export_json,
                "sqlite": {
                    "path": db_display,
                    "exists": db_exists,
                    "bytes": db_bytes,
                },
                "service": service_json,
            }))?
        );
        return Ok(());
    }

    let color = help::Presentation::active().stdout_colored();
    println!(
        "{}",
        help::paint(
            &format!(
                "TinyTop {version} ({}/{})",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
            help::HEADER,
            color
        )
    );
    println!("{} {exe}", help::paint("Binary:       ", help::DIM, color));
    println!(
        "{} {}",
        help::paint("Mode:         ", help::DIM, color),
        help::paint(persisted_mode, help::COMMAND, color)
    );
    if let Some(hint) = drive_hint {
        println!("{hint}");
    }
    if persisted_mode != "headless" {
        println!(
            "{} {}",
            help::paint("Dashboard URL:", help::DIM, color),
            help::paint(&base_url, help::COMMAND, color)
        );
        println!(
            "{} {}",
            help::paint("MCP HTTP URL: ", help::DIM, color),
            help::paint(&mcp_url, help::COMMAND, color)
        );
    }

    if let Some(info) = daemon {
        let ver = info
            .get("version")
            .and_then(JsonValue::as_str)
            .unwrap_or("unknown");
        let pid = info
            .pointer("/daemon/pid")
            .and_then(JsonValue::as_u64)
            .map(|p| p.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let lag = info
            .pointer("/sampler/lagMs")
            .and_then(JsonValue::as_u64)
            .map(|v| format!("{v}ms"))
            .unwrap_or_else(|| "n/a".to_string());
        let state = help::paint(
            &format!("running (v{ver}, pid={pid}, lag={lag})"),
            help::GOOD,
            color,
        );
        println!(
            "{} {state}",
            help::paint("Daemon:       ", help::DIM, color)
        );
    } else if persisted_mode == "headless" {
        let state = help::paint(
            "headless mode (no HTTP port; inspect service status)",
            help::GOOD,
            color,
        );
        println!(
            "{} {state}",
            help::paint("Daemon:       ", help::DIM, color)
        );
    } else {
        let state = help::paint(&format!("not running ({port_state})"), help::WARN, color);
        println!(
            "{} {state}",
            help::paint("Daemon:       ", help::DIM, color)
        );
    }

    if let Some(ref s) = persisted_settings
        && s.export.enabled
    {
        println!(
            "{} enabled ({}, {}/{}, every {}s)",
            help::paint("Auto-export:  ", help::DIM, color),
            s.export.destination,
            s.export.format,
            s.export.compression,
            s.export.interval_sec
        );
    }

    let db_line = match db_bytes {
        Some(bytes) => {
            let mib = (bytes as f64) / (1024.0 * 1024.0);
            format!("{db_display} ({mib:.1} MiB)")
        }
        None if !db_exists => format!("{db_display} (not created yet)"),
        None => db_display,
    };
    println!(
        "{} {db_line}",
        help::paint("SQLite DB:    ", help::DIM, color)
    );

    if let Some((kind, path, installed)) = service_info {
        let state = if installed {
            help::paint("installed", help::GOOD, color)
        } else {
            help::paint("not installed", help::WARN, color)
        };
        println!(
            "{} {kind} ({state}: {path})",
            help::paint("Service:      ", help::DIM, color)
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn sata_doctor_only_recommends_missing_driver_on_ata_devices() {
        let sys = std::env::temp_dir().join(format!("tinytop-sata-doctor-{}", std::process::id()));
        std::fs::create_dir(&sys).unwrap();
        std::fs::create_dir_all(sys.join("block/vda/device")).unwrap();
        assert!(super::sata_hint(&sys).is_none());
        std::fs::create_dir_all(sys.join("block/sda")).unwrap();
        std::fs::create_dir_all(sys.join("ata5/host0")).unwrap();
        std::os::unix::fs::symlink(sys.join("ata5/host0"), sys.join("block/sda/device")).unwrap();
        assert!(
            super::sata_hint(&sys)
                .unwrap()
                .contains("modprobe drivetemp")
        );
        std::fs::create_dir_all(sys.join("module/drivetemp")).unwrap();
        assert!(super::sata_hint(&sys).is_none());
        std::fs::remove_dir_all(&sys).unwrap();
    }

    use super::*;

    #[test]
    fn renders_valid_systemd_unit_and_rejects_newlines() {
        let cfg = ServiceConfig {
            base_path: "/tools/mon".into(),
            executable: "/home/user/.local/bin/tinytop".to_string(),
            host: "127.0.0.1".to_string(),
            port: 4274,
            sqlite_path: "/home/user/.local/share/tinytop/history.sqlite".to_string(),
            start_now: false,
            no_ctl: true,
            headless: false,
        };
        let unit = render_systemd_unit(&cfg).expect("systemd unit");
        assert!(unit.contains("--base-path /tools/mon"));
        assert!(unit.contains(
            "ExecStart=/home/user/.local/bin/tinytop serve --host 127.0.0.1 --port 4274"
        ));
        assert!(unit.contains("TINYTOP_HISTORY_DB=/home/user/.local/share/tinytop/history.sqlite"));

        let headless_unit = render_systemd_unit(&ServiceConfig {
            headless: true,
            ..cfg.clone()
        })
        .expect("headless systemd unit");
        assert!(headless_unit.contains("TINYTOP_HEADLESS=1"));
        assert!(headless_unit.contains("serve --headless --sqlite"));

        let bad = ServiceConfig {
            sqlite_path: "/tmp/bad\nExecStartPre=/bin/true".to_string(),
            ..cfg
        };
        assert!(render_systemd_unit(&bad).is_err());
    }

    #[test]
    fn renders_xml_escaped_launchd_plist_and_rejects_newlines() {
        let cfg = ServiceConfig {
            base_path: "/tools/mon".into(),
            executable: "/Users/me/.local/bin/tinytop".to_string(),
            host: "127.0.0.1".to_string(),
            port: 4279,
            sqlite_path: "/Users/me/data & <db>/history.sqlite".to_string(),
            start_now: false,
            no_ctl: true,
            headless: false,
        };
        let plist = render_launchd_plist(&cfg, Path::new("/Users/me/Library/Logs/TinyTop"))
            .expect("launchd plist");
        assert!(plist.contains("<string>io.tinytop.agent</string>"));
        assert!(plist.contains("/Users/me/data &amp; &lt;db&gt;/history.sqlite"));
        assert_eq!(
            plist
                .matches("<string>--base-path</string><string>/tools/mon</string>")
                .count(),
            1
        );
        assert!(plist.contains("<string>4279</string>"));

        let headless_plist = render_launchd_plist(
            &ServiceConfig {
                headless: true,
                ..cfg.clone()
            },
            Path::new("/Users/me/Library/Logs/TinyTop"),
        )
        .expect("headless launchd plist");
        assert!(headless_plist.contains("<string>--headless</string>"));
        assert!(headless_plist.contains("<key>TINYTOP_HEADLESS</key>"));

        let bad = ServiceConfig {
            sqlite_path: "/tmp/bad\n</string>".to_string(),
            ..cfg
        };
        assert!(render_launchd_plist(&bad, Path::new("/tmp")).is_err());
    }
}
