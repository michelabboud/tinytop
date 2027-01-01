#!/bin/sh
# TinyTop standalone installer for Linux, WSL, and macOS (Apple Silicon & Intel).
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh -s -- --service
#
# Options (pass via `sh -s -- <options>` or environment variables):
#   --version <ver>     Install a specific release (e.g. v0.27.0 or 0.27.0). Default: latest
#   --dir <path>        Binary install directory. Default: $HOME/.local/bin (or TINYTOP_INSTALL_DIR)
#   --service           Also install & start a user-level background service (systemd on Linux, launchd on macOS)
#   --no-start          With --service, write the service definition without starting it
#   --host <host>       Default bind host for --service. Default: 127.0.0.1
#   --port <port>       Default bind port for --service. Default: 4274
#   -h, --help          Show this help message
#
# Environment overrides:
#   TINYTOP_VERSION           Same as --version
#   TINYTOP_INSTALL_DIR       Same as --dir
#   TINYTOP_INSTALL_SERVICE   Set to 1 to enable --service
#   TINYTOP_DOWNLOAD_BASE_URL Override release asset base URL (for mirrors or testing)
#   TINYTOP_OS / TINYTOP_ARCH Override uname OS/arch detection (for testing)

set -eu

REPO="michelabboud/tinytop"
BINARY_NAME="tinytop"
INSTALL_DIR="${TINYTOP_INSTALL_DIR:-${HOME:-}/.local/bin}"
VERSION="${TINYTOP_VERSION:-}"
INSTALL_SERVICE="${TINYTOP_INSTALL_SERVICE:-0}"
START_SERVICE="1"
BASE_PATH="${TINYTOP_BASE_PATH:-}"
BIND_HOST="${HOST:-127.0.0.1}"
BIND_PORT="${PORT:-4274}"
PORT_EXPLICIT="0"
if [ -n "${PORT:-}" ]; then
  PORT_EXPLICIT="1"
fi
TMP_DIR=""
STAGED_BIN=""
EXISTING_DAEMON="0"
SERVICE_RESTARTED="0"

say() {
  printf '%s\n' "$*"
}

warn() {
  printf 'Warning: %s\n' "$*" >&2
}

die() {
  printf 'Error: %s\n' "$*" >&2
  exit 1
}

cleanup() {
  if [ -n "$STAGED_BIN" ] && [ -f "$STAGED_BIN" ]; then
    rm -f "$STAGED_BIN"
  fi
  if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
    rm -rf "$TMP_DIR"
  fi
}

usage() {
  cat <<'EOF'
TinyTop Installer (Linux, WSL & macOS)

Usage:
  curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh
  curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh -s -- --service

Options:
  --version <ver>   Install a specific release (e.g. v0.27.0 or 0.27.0; default: latest)
  --dir <path>      Install directory (default: ~/.local/bin)
  --service         Install and start user background service (systemd on Linux, launchd on macOS)
  --no-start        With --service, write service config without starting it
  --base-path PATH  Serve under a path like /tools/mon
  --host <host>     Bind host for --service (default: 127.0.0.1)
  --port <port>     Bind port for --service (default: 4274)
  -h, --help        Show this help message
EOF
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --version)
        [ "$#" -ge 2 ] || die "--version requires a value"
        VERSION="$2"
        shift 2
        ;;
      --version=*)
        VERSION="${1#*=}"
        shift
        ;;
      --dir)
        [ "$#" -ge 2 ] || die "--dir requires a value"
        INSTALL_DIR="$2"
        shift 2
        ;;
      --dir=*)
        INSTALL_DIR="${1#*=}"
        shift
        ;;
      --service)
        INSTALL_SERVICE="1"
        shift
        ;;
      --no-start)
        START_SERVICE="0"
        shift
        ;;
      --base-path)
        [ "$#" -ge 2 ] && [ -n "$2" ] || die "--base-path requires a path"
        BASE_PATH="$2"
        shift 2
        ;;
      --base-path=*)
        BASE_PATH="${1#*=}"
        [ -n "$BASE_PATH" ] || die "--base-path requires a path"
        shift
        ;;
      --host)
        [ "$#" -ge 2 ] || die "--host requires a value"
        BIND_HOST="$2"
        shift 2
        ;;
      --host=*)
        BIND_HOST="${1#*=}"
        shift
        ;;
      --port)
        [ "$#" -ge 2 ] || die "--port requires a value"
        BIND_PORT="$2"
        PORT_EXPLICIT="1"
        shift 2
        ;;
      --port=*)
        BIND_PORT="${1#*=}"
        PORT_EXPLICIT="1"
        shift
        ;;
      -h|--help)
        usage
        exit 0
        ;;
      *)
        die "Unknown option: $1 (use --help for usage)"
        ;;
    esac
  done
}

detect_platform() {
  os_raw="${TINYTOP_OS:-$(uname -s)}"
  arch_raw="${TINYTOP_ARCH:-$(uname -m)}"

  case "$os_raw" in
    Linux|linux)
      TARGET_OS="linux"
      ;;
    Darwin|darwin|macos)
      TARGET_OS="macos"
      ;;
    MINGW*|MSYS*|CYGWIN*|Windows_NT)
      die "Detected Windows ($os_raw). Download tinytop-windows-x86_64.exe from GitHub Releases or install via Scoop (scoop install packaging/scoop/tinytop.json)."
      ;;
    *)
      die "Unsupported operating system: $os_raw"
      ;;
  esac

  case "$arch_raw" in
    x86_64|amd64)
      TARGET_ARCH="x86_64"
      ;;
    arm64|aarch64)
      TARGET_ARCH="aarch64"
      ;;
    *)
      die "Unsupported CPU architecture: $arch_raw"
      ;;
  esac

  case "${TARGET_OS}-${TARGET_ARCH}" in
    linux-x86_64)
      ASSET_NAME="tinytop-linux-x86_64"
      LEGACY_ASSET_NAME="tinytop-agent-linux-x86_64"
      ;;
    macos-aarch64)
      ASSET_NAME="tinytop-macos-aarch64"
      LEGACY_ASSET_NAME="tinytop-agent-macos-aarch64"
      ;;
    macos-x86_64)
      ASSET_NAME="tinytop-macos-x86_64"
      LEGACY_ASSET_NAME="tinytop-agent-macos-x86_64"
      ;;
    linux-aarch64)
      ASSET_NAME="tinytop-linux-aarch64"
      LEGACY_ASSET_NAME="tinytop-agent-linux-aarch64"
      ;;
    *)
      die "No prebuilt release binary for ${TARGET_OS}-${TARGET_ARCH}"
      ;;
  esac
}

download_file() {
  url="$1"
  dest="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 2 --connect-timeout 15 -o "$dest" "$url"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$dest" "$url"
  else
    die "Neither curl nor wget is installed. Please install curl and rerun."
  fi
}

compute_sha256() {
  file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print tolower($1)}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | awk '{print tolower($1)}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$file" | awk '{print tolower($NF)}'
  else
    die "No SHA-256 tool found (need sha256sum, shasum, or openssl). Refusing to install unverified binary."
  fi
}

verify_sha256() {
  bin_file="$1"
  sha_file="$2"
  expected="$(awk 'NR==1 {print tolower($1)}' "$sha_file")"
  case "$expected" in
    *[!0-9a-f]*|"")
      die "Invalid SHA-256 checksum format in checksum file. Refusing to install."
      ;;
  esac
  if [ "${#expected}" -ne 64 ]; then
    die "Invalid SHA-256 checksum length (${#expected}, expected 64). Refusing to install."
  fi

  actual="$(compute_sha256 "$bin_file")"
  if [ "$actual" != "$expected" ]; then
    die "SHA-256 checksum mismatch (expected $expected, got $actual). Refusing to install."
  fi
  VERIFIED_SHA256="$actual"
}

xml_escape() {
  val="$1"
  case "$val" in
    *"
"*)
      die "Service configuration values must not contain newline characters."
      ;;
  esac
  printf '%s\n' "$val" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' -e 's/"/\&quot;/g' -e "s/'/\&apos;/g"
}

history_db_path() {
  if [ -n "${TINYTOP_HISTORY_DB:-}" ]; then
    printf '%s\n' "$TINYTOP_HISTORY_DB"
  else
    printf '%s/tinytop/history.sqlite\n' "${XDG_DATA_HOME:-$HOME/.local/share}"
  fi
}

resolve_install_port() {
  dest_bin="$1"
  port_json="$("$dest_bin" port check --host "$BIND_HOST" --port "$BIND_PORT" --pick-free --json 2>/dev/null || true)"
  [ -n "$port_json" ] || return 0

  port_status="$(printf '%s\n' "$port_json" | sed -n 's/.*"status"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  selected_port="$(printf '%s\n' "$port_json" | sed -n 's/.*"selectedPort"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p' | head -n 1)"

  case "$port_status" in
    tinytop)
      EXISTING_DAEMON="1"
      say "Existing TinyTop daemon detected on ${BIND_HOST}:${BIND_PORT}; keeping port ${BIND_PORT}."
      ;;
    in_use)
      if [ "$PORT_EXPLICIT" = "1" ]; then
        if [ -n "$selected_port" ]; then
          die "Port ${BIND_PORT} on ${BIND_HOST} is already in use by another process. Free port suggestion: ${selected_port} (rerun with --port ${selected_port})."
        else
          die "Port ${BIND_PORT} on ${BIND_HOST} is already in use by another process."
        fi
      fi
      if [ -n "$selected_port" ]; then
        warn "Port ${BIND_PORT} on ${BIND_HOST} is already in use by another process; using free port ${selected_port}."
        BIND_PORT="$selected_port"
      else
        warn "Port ${BIND_PORT} on ${BIND_HOST} appears to be in use; pass --port <port> or start with --auto-port."
      fi
      ;;
  esac
}

install_linux_systemd() {
  dest_bin="$1"
  unit_dir="${TINYTOP_SYSTEMD_UNIT_DIR:-$HOME/.config/systemd/user}"
  unit_path="$unit_dir/tinytop.service"
  db_path="$(history_db_path)"

  (umask 077 && mkdir -p "$unit_dir" "$(dirname "$db_path")")
  cat > "$unit_path" <<EOF
[Unit]
Description=TinyTop Rust Collector and Dashboard
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
Environment=HOST=${BIND_HOST}
Environment=PORT=${BIND_PORT}
Environment=TINYTOP_HISTORY_DB=${db_path}
ExecStart=${dest_bin} serve --host ${BIND_HOST} --port ${BIND_PORT}${BASE_PATH:+ --base-path $BASE_PATH} --sqlite ${db_path}
Restart=on-failure
RestartSec=2

[Install]
WantedBy=default.target
EOF

  say "Installed systemd user service: $unit_path"

  if [ "$START_SERVICE" = "1" ]; then
    if command -v systemctl >/dev/null 2>&1; then
      if systemctl --user daemon-reload && systemctl --user enable tinytop.service && systemctl --user restart tinytop.service; then
        SERVICE_RESTARTED="1"
        say "Started TinyTop via systemd --user (http://${BIND_HOST}:${BIND_PORT}${BASE_PATH:+$BASE_PATH/})"
      else
        warn "Could not start systemd --user automatically. Run: systemctl --user daemon-reload && systemctl --user enable tinytop.service && systemctl --user restart tinytop.service"
      fi
    else
      warn "systemctl not found. Start manually with: ${dest_bin} serve --host ${BIND_HOST} --port ${BIND_PORT}${BASE_PATH:+ --base-path $BASE_PATH}"
    fi
  fi
}

install_macos_launchd() {
  dest_bin="$1"
  launchd_dir="${TINYTOP_LAUNCHD_DIR:-$HOME/Library/LaunchAgents}"
  log_dir="${TINYTOP_LOG_DIR:-$HOME/Library/Logs/TinyTop}"
  plist_path="$launchd_dir/io.tinytop.agent.plist"
  db_path="$(history_db_path)"

  esc_bin="$(xml_escape "$dest_bin")"
  esc_host="$(xml_escape "$BIND_HOST")"
  esc_port="$(xml_escape "$BIND_PORT")"
  esc_db="$(xml_escape "$db_path")"
  esc_out="$(xml_escape "$log_dir/tinytop.out.log")"
  esc_err="$(xml_escape "$log_dir/tinytop.err.log")"

  (umask 077 && mkdir -p "$launchd_dir" "$log_dir" "$(dirname "$db_path")")
  cat > "$plist_path" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>io.tinytop.agent</string>
  <key>ProgramArguments</key>
  <array>
    <string>${esc_bin}</string>
    <string>serve</string>
    <string>--host</string>
    <string>${esc_host}</string>
    <string>--port</string>
    <string>${esc_port}</string>${BASE_PATH:+<string>--base-path</string><string>$BASE_PATH</string>}
    <string>--sqlite</string>
    <string>${esc_db}</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>HOST</key>
    <string>${esc_host}</string>
    <key>PORT</key>
    <string>${esc_port}</string>
    <key>TINYTOP_HISTORY_DB</key>
    <string>${esc_db}</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>StandardOutPath</key>
  <string>${esc_out}</string>
  <key>StandardErrorPath</key>
  <string>${esc_err}</string>
</dict>
</plist>
EOF

  say "Installed macOS LaunchAgent: $plist_path"

  if [ "$START_SERVICE" = "1" ]; then
    if command -v launchctl >/dev/null 2>&1; then
      domain="gui/$(id -u)"
      launchctl bootout "$domain" "$plist_path" >/dev/null 2>&1 || true
      if launchctl bootstrap "$domain" "$plist_path"; then
        SERVICE_RESTARTED="1"
        say "Started TinyTop LaunchAgent (http://${BIND_HOST}:${BIND_PORT}${BASE_PATH:+$BASE_PATH/})"
      else
        warn "Could not load LaunchAgent automatically. Run: launchctl bootstrap $domain \"$plist_path\""
      fi
    else
      warn "launchctl not found. Start manually with: ${dest_bin} serve --host ${BIND_HOST} --port ${BIND_PORT}${BASE_PATH:+ --base-path $BASE_PATH}"
    fi
  fi
}

restart_installed_service_if_running() {
  [ "$START_SERVICE" = "1" ] || return 0
  if [ "$TARGET_OS" = "linux" ]; then
    unit_dir="${TINYTOP_SYSTEMD_UNIT_DIR:-$HOME/.config/systemd/user}"
    unit_path="$unit_dir/tinytop.service"
    if [ -f "$unit_path" ] && command -v systemctl >/dev/null 2>&1; then
      if systemctl --user is-active --quiet tinytop.service 2>/dev/null; then
        if systemctl --user restart tinytop.service; then
          SERVICE_RESTARTED="1"
          say "Restarted existing systemd user service (tinytop.service) with the new binary."
        else
          warn "Installed new binary, but could not restart tinytop.service automatically. Run: tinytop service restart"
        fi
      fi
    fi
  elif [ "$TARGET_OS" = "macos" ]; then
    launchd_dir="${TINYTOP_LAUNCHD_DIR:-$HOME/Library/LaunchAgents}"
    plist_path="$launchd_dir/io.tinytop.agent.plist"
    if [ -f "$plist_path" ] && command -v launchctl >/dev/null 2>&1; then
      domain="gui/$(id -u)"
      target="${domain}/io.tinytop.agent"
      if launchctl print "$target" >/dev/null 2>&1; then
        if launchctl kickstart -k "$target" >/dev/null 2>&1 || { launchctl bootout "$target" >/dev/null 2>&1 || true; launchctl bootstrap "$domain" "$plist_path"; }; then
          SERVICE_RESTARTED="1"
          say "Restarted existing macOS LaunchAgent (io.tinytop.agent) with the new binary."
        else
          warn "Installed new binary, but could not restart io.tinytop.agent automatically. Run: tinytop service restart"
        fi
      fi
    fi
  fi
}

main() {
  parse_args "$@"
  case "$BASE_PATH" in
    "") ;;
    /api/version|/health|*[!a-zA-Z0-9_./-]*|*/|*//*|*/./*|*/../*|*/.|*/..) die "Invalid --base-path" ;;
    /*) ;;
    *) die "Invalid --base-path" ;;
  esac

  [ -n "${HOME:-}" ] || die "HOME is not set; pass --dir <path> explicitly."
  detect_platform

  if [ -n "${TINYTOP_DOWNLOAD_BASE_URL:-}" ]; then
    base_url="${TINYTOP_DOWNLOAD_BASE_URL%/}"
  elif [ -n "$VERSION" ]; then
    case "$VERSION" in
      v*) tag="$VERSION" ;;
      *) tag="v$VERSION" ;;
    esac
    base_url="https://github.com/${REPO}/releases/download/${tag}"
  else
    base_url="https://github.com/${REPO}/releases/latest/download"
  fi

  bin_url="${base_url}/${ASSET_NAME}"
  sha_url="${bin_url}.sha256"

  TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/tinytop-install.XXXXXX")"
  trap cleanup EXIT INT TERM

  say "TinyTop installer (${TARGET_OS}/${TARGET_ARCH})"
  say "Downloading ${bin_url}..."
  if ! download_file "$bin_url" "${TMP_DIR}/${ASSET_NAME}" 2>/dev/null; then
    # Backwards-compatible fallback for releases <= v0.27.0 that used `tinytop-agent-*`.
    ASSET_NAME="${LEGACY_ASSET_NAME}"
    bin_url="${base_url}/${ASSET_NAME}"
    sha_url="${bin_url}.sha256"
    say "Trying legacy asset name ${bin_url}..."
    download_file "$bin_url" "${TMP_DIR}/${ASSET_NAME}" || die "Failed to download ${bin_url}"
  fi

  say "Verifying SHA-256 checksum..."
  download_file "$sha_url" "${TMP_DIR}/${ASSET_NAME}.sha256" || die "Failed to download ${sha_url}"
  verify_sha256 "${TMP_DIR}/${ASSET_NAME}" "${TMP_DIR}/${ASSET_NAME}.sha256"

  mkdir -p "$INSTALL_DIR"
  dest_bin="${INSTALL_DIR}/${BINARY_NAME}"
  # Stage inside INSTALL_DIR so the final rename is same-filesystem atomic (never ETXTBSY).
  STAGED_BIN="${INSTALL_DIR}/.${BINARY_NAME}.new.$$"
  cp "${TMP_DIR}/${ASSET_NAME}" "$STAGED_BIN"
  chmod 755 "$STAGED_BIN"
  mv -f "$STAGED_BIN" "$dest_bin"
  STAGED_BIN=""

  if [ "$TARGET_OS" = "macos" ] && command -v xattr >/dev/null 2>&1; then
    xattr -d com.apple.quarantine "$dest_bin" >/dev/null 2>&1 || true
  fi

  # A digest-specific, empty directory records installer provenance. mkdir
  # never follows or replaces an existing entry. It grants no update authority.
  receipt="$INSTALL_DIR/.tinytop-install-sh-$VERIFIED_SHA256"
  if ! (umask 077 && mkdir "$receipt") 2>/dev/null && [ ! -d "$receipt" ]; then
    warn "Could not record the optional install.sh receipt. Update checks may show an unknown installer."
  fi
  say "Verified SHA-256 (${VERIFIED_SHA256})"
  say "Installed TinyTop to: ${dest_bin}"

  resolve_install_port "$dest_bin"

  if [ "$INSTALL_SERVICE" = "1" ]; then
    if [ "$TARGET_OS" = "linux" ]; then
      install_linux_systemd "$dest_bin"
    elif [ "$TARGET_OS" = "macos" ]; then
      install_macos_launchd "$dest_bin"
    fi
  else
    restart_installed_service_if_running
  fi

  case ":${PATH:-}:" in
    *":${INSTALL_DIR}:"*)
      in_path="1"
      ;;
    *)
      in_path="0"
      ;;
  esac

  say ""
  if [ "$SERVICE_RESTARTED" = "1" ]; then
    :
  elif [ "$EXISTING_DAEMON" = "1" ] && [ "$INSTALL_SERVICE" != "1" ]; then
    say "Note: An existing foreground TinyTop daemon is still running on ${BIND_HOST}:${BIND_PORT}."
    say "Restart it (Ctrl+C and rerun 'tinytop serve') to switch to the new binary."
    say ""
  elif [ "$INSTALL_SERVICE" != "1" ]; then
    say "Start TinyTop now:"
    if [ "$in_path" = "1" ]; then
      if [ "$BIND_PORT" = "4274" ]; then
        say "  tinytop serve${BASE_PATH:+ --base-path $BASE_PATH}"
      else
        say "  tinytop serve --port ${BIND_PORT}${BASE_PATH:+ --base-path $BASE_PATH}"
      fi
    else
      if [ "$BIND_PORT" = "4274" ]; then
        say "  ${dest_bin} serve${BASE_PATH:+ --base-path $BASE_PATH}"
      else
        say "  ${dest_bin} serve --port ${BIND_PORT}${BASE_PATH:+ --base-path $BASE_PATH}"
      fi
    fi
    say ""
    say "Or install as a login background service:"
    say "  curl -fsSL https://raw.githubusercontent.com/${REPO}/main/install.sh | sh -s -- --service"
    say ""
  fi
  say "Dashboard URL: http://${BIND_HOST}:${BIND_PORT}${BASE_PATH:+$BASE_PATH/}"

  if [ "$in_path" != "1" ]; then
    say ""
    say "Tip: Add ${INSTALL_DIR} to your PATH so you can run 'tinytop' from anywhere:"
    say "  export PATH=\"${INSTALL_DIR}:\$PATH\""
  fi
}

main "$@"
