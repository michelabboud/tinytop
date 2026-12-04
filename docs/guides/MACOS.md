# TinyTop on macOS

TinyTop ships a native Rust daemon (`tinytop-agent`) for Apple Silicon (`aarch64-apple-darwin`) and Intel (`x86_64-apple-darwin`) Macs with zero Bun dependency required.

## Telemetry Coverage on macOS

- **CPU, Memory, Swap, Load, Processes, Disks:** Native `sysinfo` collector (`macos-collector`) with accurate 200 ms first-tick CPU baseline, dual By CPU / By memory process ranking, and grouped app rollup.
- **Disk I/O & Network I/O:** Live read/write bytes/s across disks (`Disk::usage()`) and non-loopback RX/TX bytes/s & packets/s (`Networks`, skipping `lo0`).
- **GPU (IOKit `IOAccelerator`, ADR 0042):** Native Apple Silicon (`AGXAccelerator`) and Intel/AMD PCI adapter identity, `Device Utilization %`, VRAM / unified memory usage, and GPU temperature without root or subprocesses.
- **Opt-in Thermals:** Enable **Settings → Thermals** to read macOS hardware temperature sensors via `sysinfo::Components` (off by default).

## Install & Run

### Option 1: One-line installer (recommended, no `git clone` needed)

Downloads the right Apple Silicon (`aarch64`) or Intel (`x86_64`) binary from GitHub Releases, verifies its `.sha256` checksum, clears quarantine, and installs the `launchd` LaunchAgent:

```sh
curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh -s -- --service
```

Open `http://127.0.0.1:4274`. (Omit `-s -- --service` to install `~/.local/bin/tinytop-agent` only.)

### Option 2: Prebuilt binary or local Rust build from the repository + `launchd` LaunchAgent

```bash
git clone https://github.com/michelabboud/tinytop.git
cd tinytop
./tinytop rust install-binary   # or: ./tinytop rust build
./tinytop launchd install --now
./tinytop launchd status
```

Open `http://127.0.0.1:4274`.

If macOS Gatekeeper quarantines a downloaded unsigned release binary, clear the quarantine attribute once:

```bash
xattr -d com.apple.quarantine ~/.local/bin/tinytop-agent
```

### Option 3: Homebrew formula

A ready-to-use Homebrew formula lives at [`packaging/homebrew/tinytop.rb`](../../packaging/homebrew/tinytop.rb):

```bash
brew install --formula ./packaging/homebrew/tinytop.rb
brew services start tinytop
```

## `launchd` Lifecycle Commands (ADR 0043)

```bash
./tinytop launchd render          # Preview io.tinytop.agent.plist XML
./tinytop launchd install [--now] # Write ~/Library/LaunchAgents/io.tinytop.agent.plist
./tinytop launchd start|stop|restart|status|logs
./tinytop launchd uninstall
```

Default paths on macOS:
- Plist: `~/Library/LaunchAgents/io.tinytop.agent.plist` (override with `TINYTOP_LAUNCHD_DIR`)
- Logs: `~/Library/Logs/TinyTop/tinytop.{out,err}.log` (override with `TINYTOP_LOG_DIR`)
- SQLite history: `~/.local/share/tinytop/history.sqlite` (override with `TINYTOP_HISTORY_DB` or `XDG_DATA_HOME`)
