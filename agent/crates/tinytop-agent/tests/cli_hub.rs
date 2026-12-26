//! `tinytop hub` without a hub: what it refuses, and that it leaves no trace.

use std::process::{Command, Output};

fn hub(folder: &tempfile::TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .arg("hub")
        .args(args)
        .env("TINYTOP_HISTORY_DB", folder.path().join("history.sqlite"))
        .output()
        .expect("run tinytop")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn write_link(path: &std::path::Path, machine_name: &str) {
    let link = tinytop_link::state::LinkState {
        host: "127.0.0.1".to_string(),
        port: 4280,
        authorities: Vec::new(),
        proven_authorities: Vec::new(),
        machine_id: format!("id-{machine_name}"),
        machine_name: machine_name.to_string(),
        token: "a-private-token-that-must-stay-private".to_string(),
        send_processes: false,
        hide_mounts: false,
        name_salt: "salt".to_string(),
        floor: tinytop_link::Pace::default(),
        pending_replay: None,
    };
    link.save(path).expect("save fixture link");
}

fn status_document(folder: &tempfile::TempDir, database: &str) -> serde_json::Value {
    let database = folder.path().join(database);
    let output = hub(
        folder,
        &[
            "status",
            "--json",
            "--sqlite",
            database.to_str().expect("path"),
        ],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!text(&output.stdout).contains("a-private-token"));
    serde_json::from_slice(&output.stdout).expect("status JSON")
}

#[test]
fn databases_in_one_folder_keep_separate_links_and_leaving_does_not_reactivate_legacy() {
    let folder = tempfile::tempdir().expect("folder");
    write_link(&folder.path().join("history.sqlite.hub-link.json"), "first");
    write_link(&folder.path().join("other.sqlite.hub-link.json"), "second");
    write_link(&folder.path().join("hub-link.json"), "legacy");
    assert_eq!(
        status_document(&folder, "history.sqlite")["machineName"],
        "first"
    );
    assert_eq!(
        status_document(&folder, "other.sqlite")["machineName"],
        "second"
    );
    let output = hub(&folder, &["leave"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(status_document(&folder, "history.sqlite")["joined"], false);
    assert_eq!(
        status_document(&folder, "other.sqlite")["machineName"],
        "second"
    );
    assert!(
        folder.path().join("hub-link.json").is_file(),
        "legacy recovery artifact is preserved"
    );
}

#[test]
fn legacy_ownership_requires_explicit_adoption_and_cannot_be_claimed_twice() {
    let folder = tempfile::tempdir().expect("folder");
    let legacy = folder.path().join("hub-link.json");
    write_link(&legacy, "legacy");
    let before = std::fs::read(&legacy).expect("original");
    assert_eq!(
        status_document(&folder, "history.sqlite")["legacySharedLink"],
        true
    );
    assert_eq!(
        status_document(&folder, "other.sqlite")["legacySharedLink"],
        true
    );
    assert!(
        !folder.path().join("hub-link-owner.json").exists(),
        "status never guesses an owner"
    );

    let output = hub(&folder, &["adopt", "--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(std::fs::read(&legacy).expect("preserved"), before);
    assert!(
        !folder.path().join("history.sqlite.hub-link.json").exists(),
        "adoption never copies the credential"
    );
    assert!(
        !folder
            .path()
            .join("history.sqlite.hub-link-managed")
            .exists(),
        "one atomic owner marker is the whole adoption"
    );
    let owner: serde_json::Value = serde_json::from_slice(
        &std::fs::read(folder.path().join("hub-link-owner.json")).expect("owner marker"),
    )
    .expect("owner JSON");
    assert_eq!(owner["database"], "history.sqlite");
    let status = status_document(&folder, "history.sqlite");
    assert_eq!(status["machineName"], "legacy");
    assert_eq!(status["legacySharedLink"], false);
    assert_eq!(status_document(&folder, "other.sqlite")["joined"], false);

    let other = folder.path().join("other.sqlite");
    let duplicate = hub(
        &folder,
        &["adopt", "--sqlite", other.to_str().expect("path")],
    );
    assert!(!duplicate.status.success());
    assert!(text(&duplicate.stderr).contains("already adopted"));
    assert!(!folder.path().join("other.sqlite.hub-link.json").exists());
    assert!(hub(&folder, &["leave"]).status.success());
    assert_eq!(status_document(&folder, "history.sqlite")["joined"], false);
}

#[test]
fn legacy_leave_stops_the_shared_identity_for_every_database_and_keeps_recovery_bytes() {
    let folder = tempfile::tempdir().expect("folder");
    let legacy = folder.path().join("hub-link.json");
    write_link(&legacy, "shared");
    let original = std::fs::read(&legacy).expect("original");
    assert_eq!(status_document(&folder, "other.sqlite")["joined"], true);
    let left = hub(&folder, &["leave", "--json"]);
    assert!(left.status.success(), "{}", text(&left.stderr));
    assert_eq!(status_document(&folder, "history.sqlite")["joined"], false);
    assert_eq!(status_document(&folder, "other.sqlite")["joined"], false);
    assert_eq!(std::fs::read(&legacy).expect("recovery bytes"), original);
    let owner: serde_json::Value = serde_json::from_slice(
        &std::fs::read(folder.path().join("hub-link-owner.json")).expect("owner marker"),
    )
    .expect("owner JSON");
    assert_eq!(owner["stopped"], true);
    let other = folder.path().join("other.sqlite");
    let set = hub(
        &folder,
        &[
            "set",
            "--processes",
            "on",
            "--sqlite",
            other.to_str().expect("path"),
        ],
    );
    assert!(!set.status.success());
    assert_eq!(std::fs::read(legacy).expect("still preserved"), original);
}

#[test]
fn leaving_a_replacement_after_adoption_keeps_the_legacy_identity_stopped() {
    let folder = tempfile::tempdir().expect("folder");
    write_link(&folder.path().join("hub-link.json"), "legacy");
    assert!(hub(&folder, &["adopt"]).status.success());
    // Persisted result of a successful `hub join --replace` publication.
    write_link(
        &folder.path().join("history.sqlite.hub-link.json"),
        "replacement",
    );
    std::fs::write(
        folder.path().join("history.sqlite.hub-link-managed"),
        "database-scoped\n",
    )
    .expect("scoped choice");
    assert_eq!(
        status_document(&folder, "history.sqlite")["machineName"],
        "replacement"
    );
    let left = hub(&folder, &["leave"]);
    assert!(left.status.success(), "{}", text(&left.stderr));
    assert_eq!(status_document(&folder, "history.sqlite")["joined"], false);
    assert!(
        folder.path().join("hub-link.json").is_file(),
        "preserved only for recovery"
    );
}

#[cfg(unix)]
#[test]
fn legacy_symlink_configuration_keeps_its_original_hub_instead_of_the_targets_hub() {
    let folder = tempfile::tempdir().expect("folder");
    let actual = folder.path().join("actual");
    let configured = folder.path().join("configured");
    std::fs::create_dir(&actual).expect("actual folder");
    std::fs::create_dir(&configured).expect("configured folder");
    let database = actual.join("history.sqlite");
    std::fs::write(&database, "").expect("database");
    let alias = configured.join("alias.sqlite");
    std::os::unix::fs::symlink(&database, &alias).expect("database symlink");
    write_link(&configured.join("hub-link.json"), "original-configured-hub");
    assert_eq!(
        status_document(&folder, "configured/alias.sqlite")["machineName"],
        "original-configured-hub",
        "an upgrade must keep a legacy link even when the target has none"
    );
    write_link(&actual.join("hub-link.json"), "unrelated-target-hub");
    assert_eq!(
        status_document(&folder, "configured/alias.sqlite")["machineName"],
        "original-configured-hub"
    );
    let set = hub(
        &folder,
        &[
            "set",
            "--processes",
            "on",
            "--sqlite",
            alias.to_str().expect("path"),
        ],
    );
    assert!(set.status.success(), "{}", text(&set.stderr));
    assert!(
        tinytop_link::state::LinkState::load(&configured.join("hub-link.json"))
            .expect("original")
            .expect("link")
            .send_processes
    );
    assert!(
        !tinytop_link::state::LinkState::load(&actual.join("hub-link.json"))
            .expect("target")
            .expect("link")
            .send_processes
    );
    let adopt = hub(
        &folder,
        &["adopt", "--sqlite", alias.to_str().expect("path")],
    );
    assert!(adopt.status.success(), "{}", text(&adopt.stderr));
    let owner: serde_json::Value = serde_json::from_slice(
        &std::fs::read(configured.join("hub-link-owner.json")).expect("configured owner"),
    )
    .expect("owner");
    assert_eq!(owner["database"], "alias.sqlite");
    assert!(!actual.join("hub-link-owner.json").exists());
    assert_eq!(
        status_document(&folder, "configured/alias.sqlite")["machineName"],
        "original-configured-hub"
    );
    assert!(
        !actual.join("history.sqlite.hub-link.json").exists(),
        "adoption never copies credentials"
    );
    let left = hub(
        &folder,
        &["leave", "--sqlite", alias.to_str().expect("path")],
    );
    assert!(left.status.success(), "{}", text(&left.stderr));
    assert_eq!(
        status_document(&folder, "configured/alias.sqlite")["joined"],
        false
    );
    assert_eq!(
        status_document(&folder, "actual/history.sqlite")["machineName"],
        "unrelated-target-hub"
    );
}

#[cfg(unix)]
#[test]
fn a_configured_database_symlink_without_a_legacy_link_does_not_inherit_the_targets_hub() {
    let folder = tempfile::tempdir().expect("folder");
    let actual = folder.path().join("actual");
    let configured = folder.path().join("configured");
    std::fs::create_dir(&actual).expect("actual folder");
    std::fs::create_dir(&configured).expect("configured folder");
    let database = actual.join("history.sqlite");
    std::fs::write(&database, "").expect("database");
    std::os::unix::fs::symlink(&database, configured.join("alias.sqlite"))
        .expect("database symlink");
    write_link(&actual.join("hub-link.json"), "unrelated");
    assert_eq!(
        status_document(&folder, "configured/alias.sqlite")["joined"],
        false
    );
}

#[test]
fn a_damaged_owner_marker_fails_closed_without_copying_credentials() {
    let folder = tempfile::tempdir().expect("folder");
    write_link(&folder.path().join("hub-link.json"), "legacy");
    std::fs::write(folder.path().join("hub-link-owner.json"), "{partial").expect("damaged marker");
    assert_eq!(status_document(&folder, "history.sqlite")["joined"], false);
    assert_eq!(status_document(&folder, "other.sqlite")["joined"], false);
    let adopt = hub(&folder, &["adopt"]);
    assert!(!adopt.status.success());
    assert!(text(&adopt.stderr).contains("damaged"));
    assert!(!folder.path().join("history.sqlite.hub-link.json").exists());
}

#[test]
fn failure_to_publish_ownership_leaves_no_second_credential() {
    let folder = tempfile::tempdir().expect("folder");
    let legacy = folder.path().join("hub-link.json");
    write_link(&legacy, "legacy");
    let original = std::fs::read(&legacy).expect("original");
    std::fs::create_dir(folder.path().join("hub-link-owner.json"))
        .expect("block owner publication");
    let adopt = hub(&folder, &["adopt"]);
    assert!(!adopt.status.success());
    assert!(!folder.path().join("history.sqlite.hub-link.json").exists());
    assert!(
        !folder
            .path()
            .join("history.sqlite.hub-link-managed")
            .exists()
    );
    assert_eq!(std::fs::read(legacy).expect("recovery artifact"), original);
}

#[cfg(unix)]
#[test]
fn commands_through_a_database_symlink_share_the_canonical_link() {
    let folder = tempfile::tempdir().expect("folder");
    let real = folder.path().join("actual");
    let alias = folder.path().join("alias");
    std::fs::create_dir(&real).expect("real folder");
    std::fs::create_dir(&alias).expect("alias folder");
    let database = real.join("history.sqlite");
    std::fs::write(&database, "").expect("database fixture");
    std::os::unix::fs::symlink(&database, alias.join("different.sqlite"))
        .expect("database symlink");
    let link = real.join("history.sqlite.hub-link.json");
    write_link(&link, "canonical");
    assert_eq!(
        status_document(&folder, "alias/different.sqlite")["machineName"],
        "canonical"
    );
    let alias_database = alias.join("different.sqlite");
    let set = hub(
        &folder,
        &[
            "set",
            "--processes",
            "on",
            "--sqlite",
            alias_database.to_str().expect("path"),
        ],
    );
    assert!(set.status.success(), "{}", text(&set.stderr));
    assert!(
        tinytop_link::state::LinkState::load(&link)
            .expect("load")
            .expect("link")
            .send_processes
    );
    let left = hub(
        &folder,
        &["leave", "--sqlite", alias_database.to_str().expect("path")],
    );
    assert!(left.status.success(), "{}", text(&left.stderr));
    assert_eq!(
        status_document(&folder, "actual/history.sqlite")["joined"],
        false
    );
    assert!(!alias.join("different.sqlite.hub-link.json").exists());
    assert!(real.join("history.sqlite.hub-link-managed").is_file());
}

#[test]
fn a_machine_without_a_hub_says_so() {
    let folder = tempfile::tempdir().expect("folder");
    let status = hub(&folder, &["status", "--json"]);
    assert!(status.status.success());
    let document: serde_json::Value = serde_json::from_slice(&status.stdout).expect("JSON");
    assert_eq!(document["joined"], false);
    for args in [&["leave"][..], &["set", "--processes", "on"]] {
        let output = hub(&folder, args);
        assert!(!output.status.success());
        assert!(text(&output.stderr).contains("has not joined"), "{args:?}");
    }
}

/// `sqlite::memory:` has no folder. The link would land in the current one, which
/// can be a checkout that is pushed somewhere, and it holds a token.
#[test]
fn a_database_in_memory_is_refused_and_leaves_no_file_behind() {
    let folder = tempfile::tempdir().expect("folder");
    let line = format!("tth1,127.0.0.1,9,{},{}", "ab".repeat(32), "c".repeat(32));
    // A link that is there already is not this database's either.
    std::fs::write(folder.path().join("hub-link.json"), "{}").expect("write");
    for args in [&["join", &line][..], &["status"], &["set"], &["leave"]] {
        for url in ["sqlite::memory:", "sqlite:file:x?mode=memory"] {
            let output = Command::new(env!("CARGO_BIN_EXE_tinytop"))
                .arg("hub")
                .args(args)
                .args(["--sqlite", url])
                .current_dir(folder.path())
                .output()
                .expect("run tinytop");
            assert!(!output.status.success(), "{args:?}");
            let error = text(&output.stderr);
            assert!(error.contains("database in memory"), "{args:?}: {error}");
        }
    }
    let files = std::fs::read_dir(folder.path()).expect("read").count();
    assert_eq!(files, 1);
}

#[test]
fn a_join_line_can_come_from_standard_input() {
    use std::{io::Write, process::Stdio};
    let folder = tempfile::tempdir().expect("folder");
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["hub", "join", "-"])
        .env("TINYTOP_HISTORY_DB", folder.path().join("history.sqlite"))
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run tinytop");
    let line = format!("tth1,127.0.0.1,9,{},{}\n", "ab".repeat(32), "c".repeat(32));
    child
        .stdin
        .take()
        .expect("input")
        .write_all(line.as_bytes())
        .expect("write");
    let output = child.wait_with_output().expect("end");
    let error = text(&output.stderr);
    assert!(error.contains("can't be reached"), "{error}");
}

#[test]
fn a_bad_line_or_option_is_refused_before_anything_happens() {
    let folder = tempfile::tempdir().expect("folder");
    let pin = "ab".repeat(32);
    let unreachable = format!("tth1,127.0.0.1,9,{pin},{}", "c".repeat(32));
    for (args, expected) in [
        (vec!["join"], "needs the line"),
        (vec!["join", "hello"], "not a join line"),
        (vec!["join", &unreachable], "can't be reached"),
        (
            vec!["join", &unreachable, "--processes", "maybe"],
            "must be on or off",
        ),
        (vec!["set", "--fastest", "0"], "--fastest must be"),
        (vec!["status", "--replace"], "unknown hub status option"),
        (vec!["dance"], "usage:"),
        (vec![], "usage:"),
    ] {
        let output = hub(&folder, &args);
        assert!(!output.status.success(), "{args:?}");
        let error = text(&output.stderr);
        assert!(error.contains(expected), "{args:?}: {error}");
        // The code works once and is a secret until then.
        assert!(!error.contains(&"c".repeat(32)));
    }
    assert_eq!(std::fs::read_dir(folder.path()).expect("read").count(), 0);
}
