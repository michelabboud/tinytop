use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    sync::{Mutex, MutexGuard},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[test]
fn serve_exposes_dashboard_and_history_api() {
    let (_server_guard, port) = reserve_port();
    let public_dir = temp_public_dir();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            "sqlite::memory:",
            "--poll-ms",
            "100000",
            "--public-dir",
            public_dir
                .to_str()
                .expect("public path should be valid UTF-8"),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start");

    let result = wait_for_server(&mut child, port)
        .and_then(|_| http_get(port, "/health"))
        .map(|response| {
            assert!(response.contains(r#""status":"ok""#));
            assert!(response.contains(r#""sqlitePath":"memory""#));
            assert!(response.contains(r#""os":"#));
        })
        .and_then(|_| http_get(port, "/"))
        .map(|response| assert!(response.contains("TinyTop test dashboard")))
        .and_then(|_| http_get(port, "/api/history?limit=1"))
        .map(|response| assert!(response.contains("\"samples\"")));

    stop_child(&mut child);
    fs::remove_dir_all(public_dir).ok();

    result.expect("server should expose dashboard and history API");
}

#[test]
fn serve_exposes_embedded_dashboard_without_public_dir() {
    let (_server_guard, port) = reserve_port();
    let cwd = temp_empty_dir("tinytop-agent-empty-cwd");
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            "sqlite::memory:",
            "--poll-ms",
            "100000",
        ])
        .current_dir(&cwd)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start from a cwd without dashboard files");

    let result = wait_for_server(&mut child, port)
        .and_then(|_| http_get(port, "/"))
        .map(|response| assert!(response.contains("<title>TinyTop</title>")))
        .and_then(|_| http_get(port, "/embed?theme=dark"))
        .map(|response| assert!(response.contains("<title>TinyTop</title>")))
        .and_then(|_| http_get(port, "/styles.css"))
        .map(|response| assert!(response.contains("status-message")))
        .and_then(|_| http_get(port, "/app.js"))
        .map(|response| assert!(response.contains("requestConfirmation")))
        .and_then(|_| http_get(port, "/ladder-rules.js"))
        .map(|response| assert!(response.contains("historyWindowFor")))
        .and_then(|_| http_get(port, "/favicon.svg"))
        .map(|response| {
            assert!(response.contains("<svg"));
            assert!(response.contains("TinyTop"));
        })
        .and_then(|_| http_get(port, "/vendor/echarts.min.js"))
        .map(|response| assert!(response.contains("echarts")));

    stop_child(&mut child);
    fs::remove_dir_all(cwd).ok();

    result.expect("server should expose embedded dashboard assets without --public-dir");
}

#[test]
fn serve_exposes_embed_dashboard_with_configurable_frame_ancestors() {
    let (_server_guard, port) = reserve_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .env(
            "TINYTOP_EMBED_FRAME_ANCESTORS",
            "'self' http://127.0.0.1:9323",
        )
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            "sqlite::memory:",
            "--poll-ms",
            "100000",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start");

    let result = wait_for_server(&mut child, port)
        .and_then(|_| http_get_raw(port, "/embed?theme=dark"))
        .map(|response| {
            assert!(response.contains("http/1.1 200 ok"));
            assert!(
                response.contains(
                    "content-security-policy: frame-ancestors 'self' http://127.0.0.1:9323"
                )
            );
            assert!(response.contains("<title>tinytop</title>"));
            assert!(response.contains(r#"id="main""#));
        })
        .and_then(|_| http_get(port, "/api/version"))
        .map(|response| {
            assert!(response.contains(r#""dashboard":"embedded""#));
            assert!(response.contains(r#""capabilities":["snapshot","history","embed","mcp"]"#));
        });

    stop_child(&mut child);

    result.expect("server should expose framed embed dashboard");
}

#[test]
fn serve_sets_frame_ancestors_on_dashboard_html_routes() {
    let (_server_guard, port) = reserve_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            "sqlite::memory:",
            "--poll-ms",
            "100000",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start");

    let result = wait_for_server(&mut child, port)
        .and_then(|_| http_get_raw(port, "/"))
        .map(|response| {
            assert!(response.contains("http/1.1 200 ok"));
            assert!(
                response.contains("content-security-policy: frame-ancestors 'self'"),
                "root dashboard HTML must carry a frame-ancestors CSP, got {response}"
            );
        })
        .and_then(|_| http_get_raw(port, "/index.html"))
        .map(|response| {
            assert!(
                response.contains("content-security-policy: frame-ancestors 'self'"),
                "/index.html must carry a frame-ancestors CSP, got {response}"
            );
        })
        .and_then(|_| http_get_raw(port, "/styles.css"))
        .map(|response| {
            assert!(
                !response.contains("content-security-policy"),
                "non-HTML assets must not carry a frame-ancestors CSP, got {response}"
            );
        });

    stop_child(&mut child);

    result.expect("server should set frame-ancestors on dashboard HTML routes");
}

#[test]
fn serve_respects_empty_explicit_history_bounds() {
    let (_server_guard, port) = reserve_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            "sqlite::memory:",
            "--poll-ms",
            "100000",
            "--no-dashboard",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start");

    let result = wait_for_server(&mut child, port)
        .and_then(|_| http_get(port, "/api/history?limit=5&since_ms=0&until_ms=1"))
        .map(|response| {
            assert!(
                response.contains(r#""samples":[]"#),
                "explicitly bounded empty history window should stay empty, got {response}"
            );
        });

    stop_child(&mut child);

    result.expect("server should preserve explicit empty history bounds");
}

#[test]
fn serve_exposes_version_identity() {
    let (_server_guard, port) = reserve_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            "sqlite::memory:",
            "--poll-ms",
            "100000",
            "--no-dashboard",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start");

    let result = wait_for_server(&mut child, port)
        .and_then(|_| http_get(port, "/api/version"))
        .map(|response| {
            let version = product_version();
            assert!(
                response.contains(&format!(r#""version":"{version}""#)),
                "version endpoint should report product version {version}, got {response}"
            );
            assert!(response.contains(r#""runtime":"rust""#));
            assert!(response.contains(r#""component":"collector-dashboard-daemon""#));
            assert!(response.contains(r#""dashboard":"disabled""#));
            assert!(response.contains(r#""daemon":{"#));
            assert!(response.contains(r#""install":{"#));
            assert!(response.contains(r#""storage":{"#));
            assert!(response.contains(r#""sqliteUrl":"sqlite::memory:""#));
            assert!(response.contains(r#""sqlitePath":"memory""#));
            assert!(response.contains(r#""bind":{"#));
            assert!(response.contains(&format!(r#""port":{port}"#)));
        })
        .and_then(|_| http_get(port, "/version"))
        .map(|response| {
            assert!(response.contains(r#""runtime":"rust""#));
            assert!(response.contains(r#""component":"collector-dashboard-daemon""#));
        });

    stop_child(&mut child);

    result.expect("server should expose version identity");
}

#[test]
fn serve_persists_dashboard_settings_api() {
    let (_server_guard, port) = reserve_port();
    let dir = temp_empty_dir("tinytop-agent-settings");
    let db_url = format!("sqlite://{}", dir.join("history.sqlite").display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            &db_url,
            "--poll-ms",
            "100000",
            "--no-dashboard",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start");

    let settings = r#"{"defaultTheme":"aurora","defaultGraphMode":"heatmap","pollIntervalMs":3000,"defaultHistoryWindow":"1h","retentionHours":96,"rollupRetentionDays":30,"topProcessCount":12,"redactionDefault":true,"thresholds":{"cpuWarn":75,"memoryWarn":82,"diskWarn":88},"enabledSections":{"overview":true,"history":true,"filesystem":true,"pressure":true,"processes":true}}"#;

    let result = wait_for_server(&mut child, port)
        .and_then(|_| http_get(port, "/api/settings"))
        .map(|response| {
            assert!(response.contains(r#""defaultTheme":"midnight""#));
            assert!(response.contains(r#""pollIntervalMs":1500"#));
        })
        .and_then(|_| http_request(port, "PUT", "/api/settings", Some(settings)))
        .map(|response| {
            assert!(
                response.starts_with("HTTP/1.1 401"),
                "settings should not change without the token, got {response}"
            );
        })
        .and_then(|_| put_settings(port, &settings_token(&db_url), settings))
        .map(|response| {
            assert!(response.contains(r#""defaultTheme":"aurora""#));
            assert!(response.contains(r#""defaultGraphMode":"heatmap""#));
            assert!(response.contains(r#""pollIntervalMs":3000"#));
            assert!(response.contains(r#""redactionDefault":true"#));
        })
        .and_then(|_| http_get(port, "/api/settings"))
        .map(|response| {
            assert!(response.contains(r#""defaultTheme":"aurora""#));
            assert!(response.contains(r#""retentionHours":96"#));
            assert!(response.contains(r#""topProcessCount":12"#));
        });

    stop_child(&mut child);
    fs::remove_dir_all(dir).ok();

    result.expect("server should persist dashboard settings through the API");
}

/// Starts the daemon, sends one settings write, and returns the answer and
/// everything the daemon printed.
fn write_settings_without_a_usable_token(db_url: &str) -> (String, String) {
    let (_server_guard, port) = reserve_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            db_url,
            "--poll-ms",
            "100000",
            "--no-dashboard",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop serve should start");
    let response = wait_for_server(&mut child, port)
        .and_then(|_| put_settings(port, "0123456789abcdef", "{}"));
    child.kill().ok();
    let output = child.wait_with_output().expect("daemon output");
    (
        response.expect("the daemon should answer"),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

#[test]
fn serve_says_why_settings_cannot_be_changed_without_a_usable_token() {
    // Break caught: the refusal asks for a token that does not exist.
    let dir = temp_empty_dir("tinytop-agent-no-token");
    fs::create_dir(dir.join("history.sqlite.token")).expect("something in the way");
    let db_url = format!("sqlite://{}", dir.join("history.sqlite").display());
    let (response, _) = write_settings_without_a_usable_token(&db_url);
    fs::remove_dir_all(dir).ok();
    assert!(response.starts_with("HTTP/1.1 503"), "{response}");
    assert!(
        response.contains(r#""code":"settings_token_unavailable""#),
        "{response}"
    );
    assert!(response.contains("is not a regular file"), "{response}");
}

#[test]
fn serve_with_a_database_in_memory_prints_no_token() {
    let (response, stdout) = write_settings_without_a_usable_token("sqlite::memory:");
    assert!(response.starts_with("HTTP/1.1 503"), "{response}");
    assert!(response.contains("database in memory"), "{response}");
    assert!(stdout.contains("History database"), "{stdout}");
    assert!(
        !stdout
            .split(|character: char| !character.is_ascii_hexdigit())
            .any(|word| word.len() >= 32),
        "the daemon printed something that looks like a token"
    );
}

#[test]
fn serve_rejects_invalid_dashboard_settings_api() {
    let (_server_guard, port) = reserve_port();
    let dir = temp_empty_dir("tinytop-agent-settings");
    let db_url = format!("sqlite://{}", dir.join("history.sqlite").display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            &db_url,
            "--poll-ms",
            "100000",
            "--no-dashboard",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start");

    let settings = r#"{"defaultTheme":"midnight","defaultGraphMode":"line","pollIntervalMs":100,"defaultHistoryWindow":"live","retentionHours":72,"rollupRetentionDays":30,"topProcessCount":8,"redactionDefault":false,"thresholds":{"cpuWarn":80,"memoryWarn":85,"diskWarn":85},"enabledSections":{"overview":true,"history":true,"filesystem":true,"pressure":true,"processes":true}}"#;

    let result = wait_for_server(&mut child, port)
        .and_then(|_| put_settings(port, &settings_token(&db_url), settings))
        .map(|response| {
            assert!(
                response.starts_with("HTTP/1.1 400"),
                "invalid settings should return HTTP 400, got {response}"
            );
            assert!(response.contains("pollIntervalMs"));
        });

    stop_child(&mut child);
    fs::remove_dir_all(dir).ok();

    result.expect("server should reject invalid dashboard settings");
}

#[test]
fn serve_exposes_history_coverage_api() {
    let (_server_guard, port) = reserve_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            "sqlite::memory:",
            "--poll-ms",
            "100000",
            "--no-dashboard",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start");

    let result = wait_for_server(&mut child, port)
        .and_then(|_| http_get(port, "/api/history/coverage"))
        .map(|response| {
            assert!(
                response.starts_with("HTTP/1.1 200"),
                "coverage endpoint should return HTTP 200, got {response}"
            );
            assert!(response.contains(r#""sampleCount":"#));
            assert!(response.contains(r#""retentionHours":72"#));
            assert!(response.contains(r#""rollupRetentionDays":30"#));
            assert!(response.contains(r#""rollupBucketCount":"#));
            assert!(response.contains(r#""databaseBytes":"#));
            assert!(response.contains(r#""targetDatabaseBytes":134217728"#));
            assert!(response.contains(r#""databaseBudgetPercent":"#));
        });

    stop_child(&mut child);

    result.expect("server should expose history coverage");
}

#[test]
fn serve_exposes_rollup_history_points_and_markers_api() {
    let (_server_guard, port) = reserve_port();
    let dir = temp_empty_dir("tinytop-agent-settings");
    let db_url = format!("sqlite://{}", dir.join("history.sqlite").display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            &db_url,
            "--poll-ms",
            "100000",
            "--no-dashboard",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tinytop-agent serve should start");

    let settings = r#"{"defaultTheme":"aurora","defaultGraphMode":"line","pollIntervalMs":3000,"defaultHistoryWindow":"7d","retentionHours":96,"rollupRetentionDays":45,"targetDatabaseBytes":268435456,"topProcessCount":12,"redactionDefault":true,"thresholds":{"cpuWarn":75,"memoryWarn":82,"diskWarn":88},"enabledSections":{"overview":true,"history":true,"filesystem":true,"pressure":true,"processes":true}}"#;

    let result = wait_for_server(&mut child, port)
        .and_then(|_| http_get(port, "/api/history/points?limit=5&source=rollup"))
        .map(|response| {
            assert!(
                response.starts_with("HTTP/1.1 200"),
                "points endpoint should return HTTP 200, got {response}"
            );
            assert!(response.contains(r#""points":["#));
            assert!(response.contains(r#""source":"rollup""#));
        })
        .and_then(|_| http_get(port, "/api/history/markers?limit=10&expected_gap_ms=60000"))
        .map(|response| {
            assert!(response.contains(r#""markers":["#));
            assert!(
                response.contains(r#""markerType":"daemonStart""#),
                "startup should write a daemonStart marker, got {response}"
            );
        })
        .and_then(|_| put_settings(port, &settings_token(&db_url), settings))
        .map(|response| {
            assert!(response.contains(r#""defaultHistoryWindow":"7d""#));
            assert!(response.contains(r#""targetDatabaseBytes":268435456"#));
        })
        .and_then(|_| http_get(port, "/api/history/markers?limit=10&expected_gap_ms=60000"))
        .map(|response| {
            assert!(
                response.contains(r#""markerType":"settingsChange""#),
                "settings PUT should write a settingsChange marker, got {response}"
            );
            assert!(response.contains("targetDatabaseBytes"));
        });

    stop_child(&mut child);
    fs::remove_dir_all(dir).ok();

    result.expect("server should expose history points and markers");
}

// The child needs to bind after this listener closes. Keep sibling tests
// from picking the same ephemeral port until the child has stopped.
fn reserve_port() -> (MutexGuard<'static, ()>, u16) {
    static SERVER: Mutex<()> = Mutex::new(());
    // No state to recover if a previous test panicked.
    let guard = SERVER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let listener = TcpListener::bind("127.0.0.1:0").expect("should reserve a local port");
    let port = listener
        .local_addr()
        .expect("reserved listener should have an address")
        .port();
    (guard, port)
}

fn temp_empty_dir(prefix: &str) -> std::path::PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}-{stamp}"));
    fs::create_dir_all(&dir).expect("temp directory should be created");
    dir
}

fn temp_public_dir() -> std::path::PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("tinytop-agent-public-{stamp}"));
    fs::create_dir_all(dir.join("vendor")).expect("public vendor directory should be created");
    fs::write(dir.join("index.html"), "TinyTop test dashboard").expect("index should be written");
    fs::write(dir.join("styles.css"), "body{}").expect("styles should be written");
    fs::write(dir.join("app.js"), "console.log('test')").expect("app should be written");
    fs::write(dir.join("vendor/echarts.min.js"), "window.echarts = {};")
        .expect("vendor script should be written");
    dir
}

fn product_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

fn wait_for_server(child: &mut Child, port: u16) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(25);
    while Instant::now() < deadline {
        let healthy =
            http_get(port, "/health").is_ok_and(|response| response.contains(r#""status":"ok""#));
        // Even a successful probe could come from an unrelated listener.
        // Report only the exit status, never the daemon's output.
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Err(format!(
                "server exited before readiness on port {port} ({status})"
            ));
        }
        if healthy {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(format!(
        "server did not become healthy on port {port} within 25s"
    ))
}

#[test]
fn readiness_reports_a_child_that_exited_before_listening() {
    let (_server_guard, port) = reserve_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("version command should start");
    let status = child.wait().expect("version command should exit");
    let error = wait_for_server(&mut child, port).expect_err("an exited child cannot be ready");
    assert!(error.contains(&status.to_string()), "{error}");
}

fn http_get(port: u16, path: &str) -> Result<String, String> {
    http_request(port, "GET", path, None)
}

fn http_get_raw(port: u16, path: &str) -> Result<String, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|error| error.to_string())?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .map_err(|error| error.to_string())?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|error| error.to_string())?;
    Ok(response.to_ascii_lowercase())
}

/// What `tinytop token` prints for this database.
fn settings_token(db_url: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["token", "--sqlite", db_url])
        .output()
        .expect("tinytop token should run");
    assert!(
        output.status.success(),
        "tinytop token failed: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8(output.stdout)
        .expect("the token should be text")
        .trim()
        .to_string()
}

fn put_settings(port: u16, token: &str, body: &str) -> Result<String, String> {
    http_request_with(
        port,
        "PUT",
        "/api/settings",
        &format!("X-TinyTop-Token: {token}\r\n"),
        Some(body),
    )
}

fn http_request(port: u16, method: &str, path: &str, body: Option<&str>) -> Result<String, String> {
    http_request_with(port, method, path, "", body)
}

fn http_request_with(
    port: u16,
    method: &str,
    path: &str,
    headers: &str,
    body: Option<&str>,
) -> Result<String, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|error| error.to_string())?;
    if let Some(body) = body {
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .map_err(|error| error.to_string())?;
    } else {
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}Connection: close\r\n\r\n"
        )
        .map_err(|error| error.to_string())?;
    }
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|error| error.to_string())?;
    Ok(response)
}

fn stop_child(child: &mut Child) {
    child.kill().ok();
    child.wait().ok();
}

#[cfg(unix)]
#[test]
fn serve_handles_sigterm_gracefully_and_checkpoints_wal() {
    let (_server_guard, port) = reserve_port();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "tinytop-sigterm-test-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    let db_path = dir.join("history.sqlite");
    let db_url = format!("sqlite://{}", db_path.display());

    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            &db_url,
            "--poll-ms",
            "100000",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("tinytop-agent serve should start");

    let ready = wait_for_server(&mut child, port);
    if let Err(err) = ready {
        stop_child(&mut child);
        fs::remove_dir_all(&dir).ok();
        panic!("server did not become healthy before SIGTERM: {err}");
    }

    let pid = child.id().to_string();
    let kill_status = Command::new("kill")
        .args(["-TERM", &pid])
        .status()
        .expect("kill -TERM should run");
    assert!(kill_status.success(), "kill -TERM should succeed");

    let deadline = Instant::now() + Duration::from_secs(6);
    let exit_status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        if Instant::now() >= deadline {
            stop_child(&mut child);
            fs::remove_dir_all(&dir).ok();
            panic!("tinytop-agent serve did not exit cleanly within 6s of SIGTERM");
        }
        thread::sleep(Duration::from_millis(50));
    };

    assert!(
        exit_status.success(),
        "SIGTERM should trigger clean exit code 0, got {:?}",
        exit_status
    );

    // Verify SQLite file is healthy after clean shutdown.
    let check_output = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["db", "check", "--sqlite", &db_url])
        .output()
        .expect("db check should run");
    assert!(
        check_output.status.success(),
        "db check failed after SIGTERM shutdown: {}",
        String::from_utf8_lossy(&check_output.stderr)
    );
    let check_stdout = String::from_utf8_lossy(&check_output.stdout);
    assert!(check_stdout.contains(r#""result": "ok""#));

    fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn serve_headless_and_persisted_headless_mode_bind_zero_tcp_ports() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "tinytop-headless-test-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    let db_path = dir.join("history.sqlite");
    let db_url = format!("sqlite://{}", db_path.display());

    // 1. Persist headless mode via `tinytop mode headless --no-restart`
    let mode_out = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["mode", "headless", "--no-restart", "--sqlite", &db_url])
        .output()
        .expect("tinytop mode headless should run");
    assert!(
        mode_out.status.success(),
        "mode headless failed: {}",
        String::from_utf8_lossy(&mode_out.stderr)
    );

    // 2. Start `tinytop serve` WITHOUT --headless flag; persisted mode must enforce headless!
    let (_server_guard, port) = reserve_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args([
            "serve",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--sqlite",
            &db_url,
            "--poll-ms",
            "100000",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("tinytop serve (persisted headless) should start");

    // Wait until stdout announces headless mode (meaning SQLite initialized + initial sample collected)
    let mut stdout_reader = child.stdout.take().expect("piped stdout");
    let mut line_buf = String::new();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut chunk = [0u8; 256];
    while Instant::now() < deadline {
        if let Ok(n) = stdout_reader.read(&mut chunk)
            && n > 0
        {
            line_buf.push_str(&String::from_utf8_lossy(&chunk[..n]));
            if line_buf.contains("running in headless mode") {
                break;
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(
        line_buf.contains("running in headless mode"),
        "expected headless banner on stdout, got: {line_buf:?}"
    );

    // The requested TCP port MUST still be completely free (zero listener bound)!
    let rebound = TcpListener::bind(("127.0.0.1", port));
    assert!(
        rebound.is_ok(),
        "headless daemon must not bind TCP port {port}"
    );
    drop(rebound);

    // Graceful SIGTERM shutdown
    let pid = child.id().to_string();
    let kill_status = Command::new("kill")
        .args(["-TERM", &pid])
        .status()
        .expect("kill -TERM");
    assert!(kill_status.success());

    let stop_deadline = Instant::now() + Duration::from_secs(6);
    let exit_status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        if Instant::now() >= stop_deadline {
            stop_child(&mut child);
            fs::remove_dir_all(&dir).ok();
            panic!("headless daemon did not exit cleanly within 6s of SIGTERM");
        }
        thread::sleep(Duration::from_millis(50));
    };
    assert!(
        exit_status.success(),
        "headless daemon SIGTERM should exit 0, got {exit_status:?}"
    );

    // Verify at least 1 sample was collected into SQLite
    let stats_out = Command::new(env!("CARGO_BIN_EXE_tinytop"))
        .args(["db", "stats", "--json", "--sqlite", &db_url])
        .output()
        .expect("db stats should run");
    assert!(stats_out.status.success());
    let stats_text = String::from_utf8_lossy(&stats_out.stdout);
    assert!(
        !stats_text.contains(r#""sampleCount": 0"#),
        "headless daemon must collect at least one sample: {stats_text}"
    );

    fs::remove_dir_all(&dir).ok();
}
