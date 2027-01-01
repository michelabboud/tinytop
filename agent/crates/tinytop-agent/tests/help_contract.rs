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
    assert!(
        !String::from_utf8(no_color_env.stdout)
            .unwrap()
            .contains('\u{1b}')
    );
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

#[test]
fn skill_and_integration_cli_install_status_uninstall_and_print_work() {
    let temp_home = std::env::temp_dir().join(format!(
        "tinytop-skill-cli-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(temp_home.join(".claude")).expect("create .claude");
    std::fs::create_dir_all(temp_home.join(".codex")).expect("create .codex");

    // 1. --skill prints embedded markdown
    let raw_skill = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .arg("--skill")
        .output()
        .expect("tinytop --skill should run");
    assert!(raw_skill.status.success());
    let skill_text = String::from_utf8(raw_skill.stdout).expect("UTF-8");
    assert!(skill_text.starts_with("---\n"));
    assert!(skill_text.contains("name: tinytop"));

    // 2. integration status --json shows not_installed initially
    let status_before = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["integration", "status", "--json"])
        .env("HOME", &temp_home)
        .env("USERPROFILE", &temp_home)
        .output()
        .expect("integration status should run");
    assert!(status_before.status.success());
    let before_doc: serde_json::Value =
        serde_json::from_slice(&status_before.stdout).expect("status JSON");
    let claude_before = before_doc["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["target"] == "claude")
        .expect("claude target");
    assert_eq!(claude_before["detected"], true);
    assert_eq!(claude_before["state"], "not_installed");

    // 3. skill install all installs into detected harnesses (.claude, .codex) + shared agents
    let install_all = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["skill", "install", "all", "--json"])
        .env("HOME", &temp_home)
        .env("USERPROFILE", &temp_home)
        .output()
        .expect("skill install all should run");
    assert!(install_all.status.success());
    let installed_doc: serde_json::Value =
        serde_json::from_slice(&install_all.stdout).expect("install JSON");
    let installed_targets: Vec<&str> = installed_doc["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["target"].as_str().unwrap())
        .collect();
    assert!(installed_targets.contains(&"agents"));
    assert!(installed_targets.contains(&"claude"));
    assert!(installed_targets.contains(&"codex"));
    assert!(!installed_targets.contains(&"cursor"));
    assert!(temp_home.join(".claude/skills/tinytop/SKILL.md").exists());

    // 4. Re-running status shows current
    let status_after = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["skill", "status", "--json"])
        .env("HOME", &temp_home)
        .env("USERPROFILE", &temp_home)
        .output()
        .expect("skill status after should run");
    assert!(status_after.status.success());
    let after_doc: serde_json::Value =
        serde_json::from_slice(&status_after.stdout).expect("status JSON");
    let claude_after = after_doc["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["target"] == "claude")
        .unwrap();
    assert_eq!(claude_after["state"], "current");

    // 5. Uninstall claude cleanly removes SKILL.md and empty tinytop/ dir
    let uninstall = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["integration", "uninstall", "claude", "--json"])
        .env("HOME", &temp_home)
        .env("USERPROFILE", &temp_home)
        .output()
        .expect("uninstall should run");
    assert!(uninstall.status.success());
    assert!(!temp_home.join(".claude/skills/tinytop/SKILL.md").exists());
    assert!(!temp_home.join(".claude/skills/tinytop").exists());

    let _ = std::fs::remove_dir_all(&temp_home);
}

#[test]
fn rendered_service_keeps_the_cli_path_over_the_environment() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .env("TINYTOP_BASE_PATH", "/other")
        .args(["service", "render", "--base-path", "/tools/mon", "--sqlite"])
        .arg(dir.path().join("history.sqlite"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("--base-path") && text.contains("/tools/mon"));
    assert!(!text.contains("/other"));
}

#[test]
fn dashboard_hint_includes_the_mount() {
    for args in [vec![], vec!["unknown-command"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_tinytop"))
            .env("TINYTOP_BASE_PATH", "/tools/mon")
            .args(&args)
            .output()
            .unwrap();
        let text = if args.is_empty() {
            output.stdout
        } else {
            output.stderr
        };
        assert!(String::from_utf8_lossy(&text).contains("/tools/mon"));
    }
}
