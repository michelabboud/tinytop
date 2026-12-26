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
