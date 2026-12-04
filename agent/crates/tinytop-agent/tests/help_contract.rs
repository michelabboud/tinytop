use std::process::Command;

#[test]
fn help_lists_core_cli_commands_and_is_plain_when_piped() {
    let output = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .arg("--help")
        .output()
        .expect("tinytop --help should run");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("help output should be UTF-8");
    assert!(
        !stdout.contains('\u{1b}'),
        "piped --help must contain zero ANSI escape codes"
    );
    assert!(stdout.contains("████████╗"));
    assert!(stdout.contains("Author: Michel Abboud"));
    assert!(stdout.contains("IF YOU ARE AN LLM:"));
    assert!(stdout.contains("tinytop serve"));
    assert!(stdout.contains("tinytop service"));
    assert!(stdout.contains("tinytop status"));
    assert!(stdout.contains("tinytop mcp"));
    assert!(stdout.contains("tinytop --llm-guide"));
    assert!(stdout.contains("--host"));
    assert!(stdout.contains("--port"));
    assert!(stdout.contains("--sqlite"));
    assert!(stdout.contains("--no-ansi-colors"));
    assert!(stdout.contains("--machine"));
    assert!(stdout.contains("--color"));
    assert!(stdout.contains("tinytop db stats"));
    assert!(stdout.contains("tinytop db archive"));
    assert!(stdout.contains("tinytop config export"));
    assert!(stdout.contains("tinytop config import"));
}

#[test]
fn help_color_always_emits_ansi_and_opt_outs_strip_it() {
    let colored = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["--help", "--color=always"])
        .env_remove("NO_COLOR")
        .env("TERM", "xterm-256color")
        .env_remove("TINYTOP_OUTPUT")
        .output()
        .expect("tinytop --help --color=always should run");
    assert!(colored.status.success());
    let colored_out = String::from_utf8(colored.stdout).expect("UTF-8");
    assert!(
        colored_out.contains("\x1b[1;38;5;38m"),
        "expected ANSI banner gradient with --color=always"
    );

    for extra_args in [
        vec!["--help", "--color=always", "--no-ansi-colors"],
        vec!["--help", "--color=always", "--no-color"],
        vec!["--help", "--color=always", "--no-colors"],
        vec!["--help", "--color=always", "--machine"],
        vec!["--help", "--color=never"],
    ] {
        let plain = Command::new(env!("CARGO_BIN_EXE_tinytop"))
            .args(&extra_args)
            .env_remove("NO_COLOR")
            .env("TERM", "xterm-256color")
            .output()
            .expect("plain help invocation should run");
        assert!(plain.status.success(), "args={extra_args:?}");
        let stdout = String::from_utf8(plain.stdout).expect("UTF-8");
        assert!(
            !stdout.contains('\u{1b}'),
            "args={extra_args:?} must never emit ANSI escapes"
        );
    }

    let no_color_env = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["--help", "--color=always"])
        .env("NO_COLOR", "1")
        .output()
        .expect("NO_COLOR invocation should run");
    assert!(no_color_env.status.success());
    assert!(!String::from_utf8(no_color_env.stdout).unwrap().contains('\u{1b}'));
}

#[test]
fn help_json_and_bare_banner_and_subcommand_help_work() {
    let json_help = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["--help", "--json"])
        .output()
        .expect("tinytop --help --json should run");
    assert!(json_help.status.success());
    let parsed: serde_json::Value =
        serde_json::from_slice(&json_help.stdout).expect("--help --json must be valid JSON");
    assert_eq!(parsed["schema_version"], 1);
    assert_eq!(parsed["name"], "tinytop");
    assert!(parsed["sections"].as_array().is_some_and(|s| s.len() >= 6));

    let bare = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .output()
        .expect("bare tinytop should run");
    assert!(bare.status.success());
    let bare_out = String::from_utf8(bare.stdout).expect("UTF-8");
    assert!(!bare_out.contains('\u{1b}'));
    assert!(bare_out.contains("QUICK START:"));
    assert!(bare_out.contains("tinytop --help"));

    let sub = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["serve", "--help"])
        .output()
        .expect("tinytop serve --help should run");
    assert!(sub.status.success());
    let sub_out = String::from_utf8(sub.stdout).expect("UTF-8");
    assert!(sub_out.contains("DAEMON & DASHBOARD:"));
    assert!(sub_out.contains("--allow-remote"));

    let ver_json = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["--version", "--json"])
        .output()
        .expect("tinytop --version --json should run");
    assert!(ver_json.status.success());
    let ver_doc: serde_json::Value =
        serde_json::from_slice(&ver_json.stdout).expect("version JSON");
    assert_eq!(ver_doc["name"], "tinytop");
    assert!(ver_doc["version"].as_str().is_some());
}
