Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$TinyTopFallbackVersion = "0.27.0"
$TinyTopVersionPath = Join-Path $PSScriptRoot "VERSION"
$TinyTopVersion = if (Test-Path -LiteralPath $TinyTopVersionPath) {
  (Get-Content -LiteralPath $TinyTopVersionPath -Raw).Trim()
} else {
  $TinyTopFallbackVersion
}
$TaskName = "TinyTop"
$ServiceName = $TaskName
$DefaultHost = if ($env:HOST) { $env:HOST } else { "127.0.0.1" }
$DefaultPort = if ($env:PORT) { [int]$env:PORT } else { 4275 }
$WslDashboardPort = 4274
$RootDir = Split-Path -Parent $MyInvocation.MyCommand.Path

function Get-TinyTopBaseDir {
  if ($env:LOCALAPPDATA) {
    return Join-Path $env:LOCALAPPDATA "TinyTop"
  }

  return Join-Path $HOME "AppData\Local\TinyTop"
}

function Get-TinyTopBinDir {
  return Join-Path (Get-TinyTopBaseDir) "bin"
}

function Get-TinyTopStateDir {
  return Join-Path (Get-TinyTopBaseDir) "state"
}

function Get-TinyTopLogDir {
  return Join-Path (Get-TinyTopBaseDir) "logs"
}

function Get-TinyTopAgentPath {
  return Join-Path (Get-TinyTopBinDir) "tinytop-agent.exe"
}

function Get-TinyTopPidPath {
  return Join-Path (Get-TinyTopStateDir) "tinytop.pid"
}

function Get-TinyTopLogPath {
  return Join-Path (Get-TinyTopLogDir) "tinytop.log"
}

function Get-TinyTopErrorLogPath {
  return Join-Path (Get-TinyTopLogDir) "tinytop.err.log"
}

function Get-TinyTopSqlitePath {
  if ($env:TINYTOP_HISTORY_DB) {
    return $env:TINYTOP_HISTORY_DB
  }

  return Join-Path (Get-TinyTopStateDir) "history.sqlite"
}

function New-TinyTopDirectories {
  New-Item -ItemType Directory -Force -Path (Get-TinyTopBinDir), (Get-TinyTopStateDir), (Get-TinyTopLogDir) | Out-Null
}

function Get-TinyTopReleaseArch {
  if ([Environment]::Is64BitOperatingSystem) {
    return "x86_64"
  }

  return "x86"
}

function Get-TinyTopReleaseAssetName {
  return "tinytop-agent-windows-$(Get-TinyTopReleaseArch).exe"
}

function Get-TinyTopReleaseUrl {
  return "https://github.com/michelabboud/tinytop/releases/download/v$TinyTopVersion/$(Get-TinyTopReleaseAssetName)"
}

function Write-TinyTopHelp {
  @"
TinyTop $TinyTopVersion
Native Windows command center for the Rust collector/dashboard daemon.

Usage:
  .\tinytop.ps1 help
  .\tinytop.ps1 version
  .\tinytop.ps1 --llm-guide [--full]
  .\tinytop.ps1 doctor
  .\tinytop.ps1 rust install-binary
  .\tinytop.ps1 rust build
  .\tinytop.ps1 start
  .\tinytop.ps1 stop
  .\tinytop.ps1 restart
  .\tinytop.ps1 status
  .\tinytop.ps1 logs
  .\tinytop.ps1 service install        # Register per-user Windows Scheduled Task (no admin needed)
  .\tinytop.ps1 service uninstall
  .\tinytop.ps1 service start|stop|restart|status
  .\tinytop.ps1 task install|uninstall|start|stop|restart|status
  .\tinytop.cmd help

Dashboard:
  http://$DefaultHost`:$DefaultPort

If PowerShell scripts are disabled for this session:
  Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
  .\tinytop.ps1 help

Or use the policy-safe cmd wrapper:
  .\tinytop.cmd help

Windows paths:
  Binary:  $(Get-TinyTopAgentPath)
  State:   $(Get-TinyTopStateDir)
  Logs:    $(Get-TinyTopLogPath)
  Errors:  $(Get-TinyTopErrorLogPath)
  SQLite:  $(Get-TinyTopSqlitePath)
"@
}

function Test-TinyTopCommand {
  param([Parameter(Mandatory = $true)][string]$Name)
  return $null -ne (Get-Command $Name -ErrorAction SilentlyContinue)
}

function Test-TinyTopAdmin {
  $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
  $principal = [Security.Principal.WindowsPrincipal]::new($identity)
  return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Confirm-TinyTopServiceElevation {
  param([Parameter(Mandatory = $true)][string]$Action)

  if (Test-TinyTopAdmin) {
    return
  }

  $message = "TinyTop service '$Action' usually requires an elevated PowerShell session."
  if (-not [Environment]::UserInteractive) {
    throw "$message Run PowerShell as Administrator, or rerun interactively to confirm before continuing."
  }

  Write-Warning "$message Run PowerShell as Administrator for the safest path."
  [string]$answer = Read-Host "PowerShell is not elevated. Continue with service $Action anyway? [y/N]"
  if ($answer.Trim() -notmatch "(?i)^(y|yes)$") {
    throw "Cancelled TinyTop service $Action. Run PowerShell as Administrator and retry."
  }
}

function Get-TinyTopRunnableAgent {
  $localAgent = Get-TinyTopAgentPath
  if (Test-Path $localAgent) {
    return $localAgent
  }

  $targetAgent = Join-Path $RootDir "agent\target\release\tinytop-agent.exe"
  if (Test-Path $targetAgent) {
    return $targetAgent
  }

  return $localAgent
}

function Get-TinyTopFileSha256 {
  param([Parameter(Mandatory = $true)][string]$Path)
  $sha = [System.Security.Cryptography.SHA256]::Create()
  $stream = [System.IO.File]::OpenRead($Path)
  try {
    $hashBytes = $sha.ComputeHash($stream)
    return ([System.BitConverter]::ToString($hashBytes) -replace "-", "").ToLowerInvariant()
  } finally {
    $stream.Dispose()
    $sha.Dispose()
  }
}

function Install-TinyTopRustBinary {
  param([string]$Url = "")

  New-TinyTopDirectories
  $url = if ($Url) { $Url } else { Get-TinyTopReleaseUrl }
  $checksumUrl = "$url.sha256"
  $destination = Get-TinyTopAgentPath
  $tempPath = "$destination.tmp"
  $checksumPath = "$destination.sha256"
  Write-Host "Downloading TinyTop Rust collector binary:"
  Write-Host "  $url"
  try {
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $tempPath
    Write-Host "Downloading and verifying SHA-256 checksum:"
    Write-Host "  $checksumUrl"
    Invoke-WebRequest -UseBasicParsing -Uri $checksumUrl -OutFile $checksumPath

    $checksumLine = (Get-Content -LiteralPath $checksumPath -TotalCount 1).Trim()
    $expected = ($checksumLine -split "\s+")[0].ToLowerInvariant()
    if ($expected -notmatch "^[0-9a-f]{64}$") {
      throw "Invalid SHA-256 checksum format in $checksumUrl. Refusing to install."
    }

    $actual = Get-TinyTopFileSha256 -Path $tempPath
    if ($actual -ne $expected) {
      throw "SHA-256 checksum mismatch for $url (expected $expected, got $actual). Refusing to install."
    }

    Move-Item -LiteralPath $tempPath -Destination $destination -Force
    Write-Host "Verified SHA-256 ($actual) and installed TinyTop Rust collector binary: $destination"
  } catch {
    throw "Could not download or verify a prebuilt TinyTop Rust collector binary for this platform. Install Rust and run .\tinytop.ps1 rust build. $($_.Exception.Message)"
  } finally {
    Remove-Item -LiteralPath $tempPath -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $checksumPath -Force -ErrorAction SilentlyContinue
  }
}

function Invoke-TinyTopRustBuild {
  param([switch]$PrintCommand)

  $cargoArgs = @(
    "build",
    "--release",
    "--manifest-path",
    "agent/Cargo.toml",
    "-p",
    "tinytop-agent",
    "--no-default-features",
    "--features",
    "windows-collector"
  )

  if ($PrintCommand) {
    Write-Host ("cargo " + ($cargoArgs -join " "))
    return
  }

  if (-not (Test-TinyTopCommand "cargo")) {
    throw "Rust/Cargo is required. Install Rust from https://rustup.rs, then rerun .\tinytop.ps1 rust build."
  }

  Push-Location $RootDir
  try {
    & cargo @cargoArgs
  } finally {
    Pop-Location
  }
}

function Start-TinyTop {
  New-TinyTopDirectories
  Show-TinyTopLoopbackNeighbor
  $agent = Get-TinyTopRunnableAgent
  if (-not (Test-Path $agent)) {
    throw "Rust collector binary is missing. Run .\tinytop.ps1 rust install-binary or .\tinytop.ps1 rust build."
  }

  $logPath = Get-TinyTopLogPath
  $errorLogPath = Get-TinyTopErrorLogPath
  $sqlitePath = Get-TinyTopSqlitePath
  $args = @("serve", "--host", $DefaultHost, "--port", "$DefaultPort", "--sqlite", $sqlitePath)
  $process = Start-Process -FilePath $agent -ArgumentList $args -WorkingDirectory $RootDir -RedirectStandardOutput $logPath -RedirectStandardError $errorLogPath -PassThru -WindowStyle Hidden
  Set-Content -Path (Get-TinyTopPidPath) -Value $process.Id -Encoding ascii
  Write-Host "Started TinyTop on http://$DefaultHost`:$DefaultPort"
  Write-Host "PID: $($process.Id)"
  Write-Host "Log: $logPath"
  Write-Host "Error log: $errorLogPath"
}

function Stop-TinyTop {
  $pidPath = Get-TinyTopPidPath
  if (-not (Test-Path $pidPath)) {
    Write-Host "No TinyTop PID file found."
    return
  }

  $processId = [int](Get-Content $pidPath -Raw)
  $process = Get-Process -Id $processId -ErrorAction SilentlyContinue
  if ($process) {
    Stop-Process -Id $processId
    Write-Host "Stopped TinyTop process $processId."
  } else {
    Write-Host "TinyTop process $processId is not running."
  }
  Remove-Item $pidPath -Force -ErrorAction SilentlyContinue
}

function Restart-TinyTop {
  Stop-TinyTop
  Start-TinyTop
}

function Get-TinyTopStatus {
  $url = "http://$DefaultHost`:$DefaultPort/api/version"
  try {
    $version = Invoke-RestMethod -Uri $url -TimeoutSec 2
    Write-Host "Running daemon: $($version.runtime) $($version.component) v$($version.version) ($($version.dashboard) dashboard)"
    if ($version.daemon) {
      Write-Host "Daemon OS: $($version.daemon.os) $($version.daemon.arch)"
      Write-Host "Daemon binary: $($version.daemon.install.executable)"
      Write-Host "SQLite: $($version.daemon.storage.sqlitePath)"
    }
  } catch {
    Write-Host "Running daemon: unknown ($url unavailable)"
  }

  Show-TinyTopLoopbackNeighbor

  $agent = Get-TinyTopRunnableAgent
  if (Test-Path $agent) {
    Write-Host "Rust collector binary: ok ($agent)"
  } else {
    Write-Host "Rust collector binary: missing (run .\tinytop.ps1 rust install-binary or .\tinytop.ps1 rust build)"
  }

  $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
  if ($task) {
    Write-Host "Windows startup task: $($task.State)"
  } else {
    Write-Host "Windows startup task: not installed"
  }
}

function Show-TinyTopLoopbackNeighbor {
  if ($DefaultPort -eq $WslDashboardPort) {
    return
  }

  $url = "http://$DefaultHost`:$WslDashboardPort/api/version"
  try {
    $version = Invoke-RestMethod -Uri $url -TimeoutSec 1
    Write-Warning "Detected another TinyTop daemon on ${url}: $($version.runtime) $($version.component) v$($version.version). Windows defaults to http://$DefaultHost`:$DefaultPort to avoid colliding with the WSL/Linux dashboard."
  } catch {
    return
  }
}

function Show-TinyTopLogs {
  $logPath = Get-TinyTopLogPath
  $errorLogPath = Get-TinyTopErrorLogPath
  $paths = @(@($logPath, $errorLogPath) | Where-Object { Test-Path $_ })
  if (@($paths).Count -eq 0) {
    Write-Host "No TinyTop logs found at $logPath or $errorLogPath"
    return
  }

  Get-Content -Path $paths -Tail 80 -Wait
}

function Install-TinyTopService {
  New-TinyTopDirectories
  $agent = Get-TinyTopRunnableAgent
  if (-not (Test-Path $agent)) {
    throw "Rust collector binary is missing. Run .\tinytop.ps1 rust install-binary or .\tinytop.ps1 rust build first."
  }

  $existing = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
  if ($existing) {
    throw "TinyTop Windows startup task already exists. Run .\tinytop.ps1 service uninstall first."
  }

  $sqlitePath = Get-TinyTopSqlitePath
  $arguments = "serve --host $DefaultHost --port $DefaultPort --sqlite `"$sqlitePath`""
  $action = New-ScheduledTaskAction -Execute $agent -Argument $arguments -WorkingDirectory $RootDir
  $trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
  $principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Limited
  $settings = New-ScheduledTaskSettingsSet `
    -AllowStartIfOnBatteries `
    -DontStopIfGoingOnBatteries `
    -ExecutionTimeLimit ([TimeSpan]::Zero) `
    -Hidden `
    -MultipleInstances IgnoreNew `
    -RestartCount 3 `
    -RestartInterval (New-TimeSpan -Minutes 1)

  Register-ScheduledTask `
    -TaskName $TaskName `
    -Action $action `
    -Trigger $trigger `
    -Principal $principal `
    -Settings $settings `
    -Description "TinyTop Rust collector and dashboard daemon (per-user startup task, ADR 0043)" | Out-Null

  Write-Host "Installed TinyTop per-user Windows startup task '$TaskName' (no Administrator elevation required)."
  Write-Host "Start now with: .\tinytop.ps1 service start"
}

function Uninstall-TinyTopService {
  $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
  if ($task) {
    if ($task.State -eq "Running") {
      Stop-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    }
    Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false
    Write-Host "Removed TinyTop Windows startup task '$TaskName'."
  } else {
    Write-Host "TinyTop Windows startup task is not installed."
  }
}

function Invoke-TinyTopService {
  param([Parameter(Mandatory = $true)][string]$Action)

  switch ($Action) {
    "install" { Install-TinyTopService }
    "uninstall" { Uninstall-TinyTopService }
    "start" {
      Start-ScheduledTask -TaskName $TaskName
      Write-Host "Started TinyTop Windows startup task '$TaskName'."
    }
    "stop" {
      Stop-ScheduledTask -TaskName $TaskName
      Write-Host "Stopped TinyTop Windows startup task '$TaskName'."
    }
    "restart" {
      Stop-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
      Start-Sleep -Seconds 1
      Start-ScheduledTask -TaskName $TaskName
      Write-Host "Restarted TinyTop Windows startup task '$TaskName'."
    }
    "status" {
      $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
      if ($task) {
        $info = Get-ScheduledTaskInfo -TaskName $TaskName -ErrorAction SilentlyContinue
        [PSCustomObject]@{
          TaskName       = $task.TaskName
          State          = $task.State
          LastRunTime    = if ($info) { $info.LastRunTime } else { $null }
          LastTaskResult = if ($info) { $info.LastTaskResult } else { $null }
        } | Format-List
      } else {
        Write-Host "TinyTop Windows startup task is not installed."
      }
    }
    default { throw "Unknown service command: $Action" }
  }
}

function Invoke-TinyTopRust {
  param([string[]]$Rest)

  $sub = if (@($Rest).Count -gt 0) { $Rest[0] } else { "help" }
  switch ($sub) {
    "install-binary" {
      $installUrl = if (@($Rest).Count -gt 1) { $Rest[1] } else { "" }
      Install-TinyTopRustBinary -Url $installUrl
    }
    "build" {
      $printCommand = $Rest -contains "--print-command"
      Invoke-TinyTopRustBuild -PrintCommand:$printCommand
    }
    "help" { Write-TinyTopHelp }
    default { throw "Unknown rust command: $sub" }
  }
}

$Command = if (@($args).Count -gt 0) { $args[0] } else { "help" }
[string[]]$Rest = if (@($args).Count -gt 1) { @($args[1..(@($args).Count - 1)]) } else { @() }

switch ($Command) {
  "help" { Write-TinyTopHelp }
  "-h" { Write-TinyTopHelp }
  "--help" { Write-TinyTopHelp }
  "version" { Write-Output $TinyTopVersion }
  "--version" { Write-Output $TinyTopVersion }
  "--llm-guide" {
    $agent = Get-TinyTopRunnableAgent
    if (-not (Test-Path $agent)) {
      throw "Rust collector binary is missing. Run .\tinytop.cmd rust install-binary or .\tinytop.cmd rust build."
    }
    & $agent "--llm-guide" @Rest
  }
  "llm-guide" {
    $agent = Get-TinyTopRunnableAgent
    if (-not (Test-Path $agent)) {
      throw "Rust collector binary is missing. Run .\tinytop.cmd rust install-binary or .\tinytop.cmd rust build."
    }
    & $agent "--llm-guide" @Rest
  }
  "doctor" { Get-TinyTopStatus }
  "status" { Get-TinyTopStatus }
  "rust" { Invoke-TinyTopRust -Rest $Rest }
  "start" { Start-TinyTop }
  "stop" { Stop-TinyTop }
  "restart" { Restart-TinyTop }
  "logs" { Show-TinyTopLogs }
  "service" {
    $serviceAction = if (@($Rest).Count -gt 0) { $Rest[0] } else { "status" }
    Invoke-TinyTopService -Action $serviceAction
  }
  "task" {
    $serviceAction = if (@($Rest).Count -gt 0) { $Rest[0] } else { "status" }
    Invoke-TinyTopService -Action $serviceAction
  }
  default { throw "Unknown command: $Command" }
}
