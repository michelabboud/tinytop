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
