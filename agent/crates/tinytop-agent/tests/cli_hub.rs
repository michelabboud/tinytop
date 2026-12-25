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
