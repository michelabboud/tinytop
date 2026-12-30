//! Real binary + isolated files and loopback listeners. No Hub, existing
//! history database or service installation is used by these tests.
use serde_json::Value;
use std::{
    io::Write,
    net::TcpListener,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Node {
    dir: tempfile::TempDir,
}
impl Node {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }
    fn path(&self) -> PathBuf {
        self.dir.path().join("history.sqlite")
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tinytop"));
        cmd.env("TINYTOP_HISTORY_DB", self.path())
            .env("TOKIO_WORKER_THREADS", "2")
            .env_remove("TINYTOP_PACKWATCH_WEBHOOK");
        cmd
    }
    fn call(&self, args: &[&str], input: Option<&Value>, success: bool) -> Value {
        let mut child = self
            .command()
            .arg("packwatch")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(v) = input {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(v.to_string().as_bytes())
                .unwrap()
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(
            output.status.success(),
            success,
            "{args:?} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        if !success {
            return Value::Null;
        }
        serde_json::from_slice(&output.stdout).unwrap()
    }
    fn ok(&self, args: &[&str]) -> Value {
        self.call(args, None, true)
    }
    fn configure(&self, addr: &str) -> Value {
        self.ok(&["profile", "set", "watchdog-only"]);
        self.ok(&[
            "policy",
            "set",
            "--interval",
            "2",
            "--timeout",
            "1",
            "--failures",
            "2",
            "--recoveries",
            "1",
        ]);
        self.ok(&["check", "add", "agent", "--id", "pulse"]);
        self.ok(&["check", "add", "agent", "--id", "private"]);
        self.ok(&["enable", "--listen", addr]);
        self.ok(&["pairing", "create", "--share", "pulse"])
    }
    fn pair(&self, local: &Value, remote: &Value, success: bool) {
        self.call(
            &[
                "peer",
                "pair",
                "--offer",
                local["id"].as_str().unwrap(),
                "--fingerprint",
                remote["fingerprint"].as_str().unwrap(),
                "--input",
                "-",
            ],
            Some(remote),
            success,
        );
    }
    fn start(&self) -> Running {
        Running(
            self.command()
                .arg("serve")
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }
    fn wait(&self, condition: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let status = self.ok(&["status"]);
            if condition(&status) {
                return status;
            }
            assert!(
                start.elapsed() < Duration::from_secs(25),
                "last status {status}"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn state<'a>(status: &'a Value, key: &str) -> &'a Value {
    status["states"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key)
        .unwrap_or(&Value::Null)
}

#[test]
fn defaults_validation_and_configuration_round_trip() {
    let node = Node::new();
    assert_eq!(node.ok(&["status"])["configuration"]["profile"], "monitor");
    assert_eq!(std::fs::read_dir(node.dir.path()).unwrap().count(), 0);
    node.call(&["policy", "set", "--timeout", "5"], None, false);
    node.call(&["check", "add", "agent", "--id", "bad/id"], None, false);
    node.ok(&["profile", "set", "combined"]);
    node.call(&["enable", "--listen", "0.0.0.0:4290"], None, false);
    node.ok(&[
        "check",
        "add",
        "http",
        "--url",
        "http://127.0.0.1/private",
        "--id",
        "ready",
    ]);
    let cfg = node.ok(&["config", "export"]);
    assert!(!node.ok(&["status"]).to_string().contains("/private"));
    node.call(&["config", "import", "--input", "-"], Some(&cfg), true);
    assert_eq!(node.ok(&["config", "export"]), cfg);
    let mut unsafe_cfg = cfg.clone();
    unsafe_cfg["alerts"] = Value::Bool(true);
    node.call(
        &["config", "import", "--input", "-"],
        Some(&unsafe_cfg),
        false,
    );
    assert_eq!(node.ok(&["config", "export"]), cfg);
    assert!(!node.path().exists());
}

#[test]
fn two_way_mesh_survives_loss_restart_and_revocation_without_a_hub() {
    let (a, b) = (Node::new(), Node::new());
    let sockets = [
        TcpListener::bind("127.0.0.1:0").unwrap(),
        TcpListener::bind("127.0.0.1:0").unwrap(),
    ];
    let one = a.configure(&sockets[0].local_addr().unwrap().to_string());
    let two = b.configure(&sockets[1].local_addr().unwrap().to_string());
    a.pair(&one, &two, true);
    b.pair(&two, &one, true);
    a.pair(&one, &two, false);
    drop(sockets);
    let _first = a.start();
    let second = b.start();
    let id = two["observer_id"].as_str().unwrap();
    let heartbeat = format!("heartbeat/{id}");
    let pulse = format!("peer/{id}/pulse");
    let incoming = format!("peer/{}/pulse", one["observer_id"].as_str().unwrap());
    let status = a.wait(|s| state(s, &pulse)["state"] == "healthy");
    assert!(state(&status, &format!("peer/{id}/private")).is_null());
    b.wait(|s| state(s, &incoming)["state"] == "healthy");
    assert!(!a.path().exists() && !b.path().exists());
    drop(second);
    a.wait(|s| {
        state(s, &heartbeat)["incident_id"].is_number() && state(s, &pulse)["state"] == "stale"
    });
    let _again = b.start();
    a.wait(|s| {
        state(s, &heartbeat)["state"] == "healthy"
            && state(s, &heartbeat)["incident_id"].is_null()
            && state(s, &pulse)["state"] == "healthy"
    });
    a.ok(&["peer", "revoke", id]);
    a.wait(|s| {
        s["peers"] == serde_json::json!([])
            && state(s, &pulse).is_null()
            && state(s, &heartbeat).is_null()
    });
    assert_eq!(a.ok(&["peer", "revoke", id])["changed"], false);
    a.ok(&["disable"]);
    a.wait(|s| s["running"] == false);
}

#[test]
fn packwatch_per_check_options_restrict_sharing_and_report_coverage() {
    let n = Node::new();
    n.ok(&["profile", "set", "watchdog-only"]);
    n.ok(&["zone", "set", "local", "host-a"]);
    n.ok(&["policy", "set", "--freshness-intervals", "4"]);
    n.call(&["policy", "set", "--interval", "1200"], None, false);
    n.ok(&[
        "check",
        "add",
        "agent",
        "--id",
        "private",
        "--interval",
        "9",
        "--timeout",
        "3",
        "--failures",
        "4",
        "--recoveries",
        "3",
        "--privacy",
        "local-only",
    ]);
    n.ok(&["enable", "--listen", "127.0.0.1:4290"]);
    n.call(&["pairing", "create", "--share", "private"], None, false);
    n.ok(&["check", "disable", "private"]);
    let cfg = n.ok(&["status"])["configuration"].clone();
    assert_eq!(cfg["failure_zone"], "host-a");
    assert_eq!(cfg["freshness_intervals"], 4);
    assert!(cfg["startup_coverage"].is_string());
    let c = &cfg["checks"][0];
    assert_eq!(c["interval_seconds"], 9);
    assert_eq!(c["timeout_seconds"], 3);
    assert_eq!(c["failures"], 4);
    assert_eq!(c["recoveries"], 3);
    assert_eq!(c["enabled"], false);
    n.ok(&["check", "enable", "private"]);
    n.call(
        &["check", "add", "agent", "--id", "bad", "--timeout", "5"],
        None,
        false,
    );
}

#[test]
fn hub_sharing_is_bound_to_consent_configuration_and_enrollment() {
    let node = Node::new();
    let file = node.dir.path().join("history.sqlite.hub-link.json");
    let mut link = tinytop_link::state::LinkState {
        host: "127.0.0.1".into(),
        port: 4280,
        authorities: vec![],
        proven_authorities: vec![],
        machine_id: "fixture-machine".into(),
        machine_name: "fixture".into(),
        token: "private-enrollment-value".into(),
        send_processes: false,
        hide_mounts: false,
        name_salt: "fixture".into(),
        floor: tinytop_link::Pace::default(),
        pending_replay: None,
    };
    let preview = ["hub", "preview", "--share", "web"];
    let status = || node.ok(&["hub", "status"]);
    assert_eq!(status()["enabled"], false);
    node.ok(&[
        "check",
        "add",
        "http",
        "--id",
        "web",
        "--url",
        "http://127.0.0.1/private-route",
    ]);
    node.ok(&[
        "check",
        "add",
        "agent",
        "--id",
        "private",
        "--privacy",
        "local-only",
    ]);
    node.ok(&["check", "add", "agent", "--id", "pulse"]);
    node.call(&preview, None, false);
    link.save(&file).unwrap();
    node.call(&preview, None, false); // monitor cannot send
    node.ok(&["profile", "set", "watchdog-only"]);
    for invalid in [
        "private",
        "web,private",
        "web,web",
        "peer/foreign",
        "missing",
    ] {
        node.call(&["hub", "preview", "--share", invalid], None, false);
    }
    let proposed = node.ok(&preview);
    assert_eq!(proposed["recipient"]["machine_id"], link.machine_id);
    assert_eq!(proposed["labels"], serde_json::json!(["web"]));
    assert_eq!(status()["enabled"], false);
    let confirmation = proposed["confirmation"].as_str().unwrap();
    node.call(
        &["hub", "on", "--share", "pulse", "--confirm", confirmation],
        None,
        false,
    );
    let activate = ["hub", "on", "--share", "web", "--confirm", confirmation];
    assert_eq!(node.ok(&activate)["enabled"], true);
    for report in [proposed.clone(), status()] {
        let json = report.to_string();
        assert!(!json.contains(&link.token));
        assert!(!json.contains("private-route"));
    }
    assert!(node.ok(&["config", "export"]).get("hub").is_none());
    link.token = "replacement-enrollment".into();
    link.save(&file).unwrap();
    assert_eq!(status()["enabled"], false);
    node.call(&activate, None, false);
    let fresh = node.ok(&preview);
    let activate = [
        "hub",
        "on",
        "--share",
        "web",
        "--confirm",
        fresh["confirmation"].as_str().unwrap(),
    ];
    assert_eq!(node.ok(&activate)["enabled"], true);
    let mut cfg = node.ok(&["config", "export"]);
    cfg["checks"][0]["target"] = serde_json::json!("http://127.0.0.1/changed");
    node.call(&["config", "import", "--input", "-"], Some(&cfg), true);
    assert_eq!(status()["enabled"], false);
    node.call(&activate, None, false);
    node.ok(&["hub", "off"]);
    assert_eq!(status(), serde_json::json!({"enabled":false}));
    assert!(!node.path().exists());
}

#[test]
fn recovery_is_local_and_requires_a_paired_loopback_check() {
    let n = Node::new();
    assert_eq!(n.ok(&["recovery", "status"])["mode"], "off");
    n.call(&["recovery", "arm", "--confirm", "stale"], None, false);
    n.ok(&["profile", "set", "watchdog-only"]);
    n.ok(&[
        "check",
        "add",
        "service",
        "--id",
        "svc",
        "--name",
        match std::env::consts::OS {
            "linux" => "user:demo.service",
            "macos" => "system/demo",
            _ => "demo",
        },
    ]);
    for (id, url) in [
        ("nonlocal", "http://example.org:8000/"),
        ("local", "http://127.0.0.1:8080/private"),
    ] {
        n.ok(&["check", "add", "http", "--id", id, "--url", url]);
        let valid = id == "local" && cfg!(target_os = "linux");
        let result = n.call(
            &["recovery", "preview", "--service", "svc", "--ready", id],
            None,
            valid,
        );
        if valid {
            assert!(
                result["documentation"]
                    .as_str()
                    .unwrap()
                    .starts_with("file:///tinytop/packwatch/v1/demo.service/")
            );
            assert!(!result.to_string().contains("private"));
        }
    }
    assert_eq!(n.ok(&["recovery", "off"])["mode"], "off");
}
