#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn mode(path: &Path) -> u32 {
    fs::metadata(path)
        .expect("installed path")
        .permissions()
        .mode()
        & 0o777
}

fn install_without_service_control(database: &Path, service_dir: &Path, _log_dir: &Path) {
    // Umask is process-global: change it only in this isolated child shell.
    // Arguments stay positional, including paths with spaces.
    let mut command = Command::new("sh");
    command
        .args(["-c", "umask 000\nexec \"$@\"", "tinytop-service-test"])
        .arg(env!("CARGO_BIN_EXE_tinytop"))
        .args(["service", "install", "--no-ctl", "--headless", "--sqlite"])
        .arg(database);
    #[cfg(target_os = "linux")]
    command.env("TINYTOP_SYSTEMD_UNIT_DIR", service_dir);
    #[cfg(target_os = "macos")]
    command
        .env("TINYTOP_LAUNCHD_DIR", service_dir)
        .env("TINYTOP_LOG_DIR", _log_dir);
    let output = command.output().expect("run isolated service installation");
    assert!(
        output.status.success(),
        "service installation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    #[cfg(target_os = "linux")]
    let service_file = service_dir.join("tinytop.service");
    #[cfg(target_os = "macos")]
    let service_file = service_dir.join("io.tinytop.agent.plist");
    assert!(
        service_file.is_file(),
        "installer must write its service file"
    );
    assert!(!database.exists(), "installation must not start the daemon");
}

#[test]
fn service_install_keeps_history_ancestors_private_when_service_paths_overlap() {
    // Regression: creating the unit/plist tree first makes the shared ancestor
    // mode 0777 under this umask, which the private helper must not chmod later.
    let fixture = tempfile::tempdir().expect("fixture");
    let operator_parent = fixture.path().join("operator-owned");
    fs::create_dir(&operator_parent).expect("operator parent");
    fs::set_permissions(&operator_parent, fs::Permissions::from_mode(0o755))
        .expect("operator-selected permissions");
    let shared = operator_parent.join("shared data");
    let history = shared.join("history");
    let service_dir = shared.join("service");
    let database = history.join("history.sqlite");
    let log_dir = fixture.path().join("separate-logs");

    install_without_service_control(&database, &service_dir, &log_dir);

    assert_eq!(mode(&shared), 0o700, "new shared history ancestor");
    assert_eq!(mode(&history), 0o700, "new history directory");
    assert_eq!(
        mode(&operator_parent),
        0o755,
        "existing parent is unchanged"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn service_install_keeps_history_ancestors_private_when_only_log_paths_overlap() {
    // The plist does not create the shared ancestor in this case; the log
    // directory alone must not pre-create it with permissive access.
    let fixture = tempfile::tempdir().expect("fixture");
    let shared = fixture.path().join("shared data");
    let history = shared.join("history");
    let log_dir = shared.join("logs");
    let database = history.join("history.sqlite");
    let service_dir = fixture.path().join("separate-agents");

    install_without_service_control(&database, &service_dir, &log_dir);

    assert_eq!(mode(&shared), 0o700, "new shared history/log ancestor");
    assert_eq!(mode(&history), 0o700, "new history directory");
    assert!(log_dir.is_dir(), "installer must prepare its log directory");
}
