//! The sending side against a hub that behaves badly on purpose: real TLS on
//! this computer, and answers that each test decides.
//!
//! The tests drive [`Sender::step`] by hand and move Tokio's clock instead of
//! waiting, so that hours pass in no time.

use std::{
    collections::BTreeMap,
    io::Read,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

use rustls::{
    ServerConfig,
    crypto::aws_lc_rs,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};
use tinytop_link::{
    Batch, FilesystemFacts, IdentityReply, JoinLine, JoinReply, MinuteBlock, PATH_BATCH,
    PATH_IDENTITY, PATH_JOIN, PROTOCOL_VERSION, Pace, SeriesDef, Trust, Unit,
    client::{LinkError, join},
    error_code,
    limits::MINUTE_MS,
    sender::{Facts, LinkStatus, MinuteBuilder, Reading, Sender, Source},
    sha256,
    state::LinkState,
    to_hex,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
};
use tokio_rustls::TlsAcceptor;

const VERSION: &str = "0.0.0";
const CODE: &str = "cccccccccccccccccccccccc";
const TOKEN: &str = "a-token-for-tests";
/// Any whole minute will do.
const START_MS: i64 = 1_798_106_400_000;

const AUTHORITY_A: &[u8] = include_bytes!("certificates/authority-a.der");
const AUTHORITY_B: &[u8] = include_bytes!("certificates/authority-b.der");
/// (certificate, key), see `certificates/make.sh`.
type Identity = (&'static [u8], &'static [u8]);
const HUB_A: Identity = (
    include_bytes!("certificates/hub-a.der"),
    include_bytes!("certificates/hub-a.key.der"),
);
const HUB_B: Identity = (
    include_bytes!("certificates/hub-b.der"),
    include_bytes!("certificates/hub-b.key.der"),
);
const OTHER_NAME_A: Identity = (
    include_bytes!("certificates/other-name-a.der"),
    include_bytes!("certificates/other-name-a.key.der"),
);

#[derive(Debug, Clone)]
struct Request {
    path: String,
    authorization: Option<String>,
    body: Vec<u8>,
    connection: usize,
}

impl Request {
    fn batch(&self) -> Batch {
        serde_json::from_slice(&self.body).expect("a batch")
    }
}

#[derive(Debug, Clone)]
struct Reply {
    status: u16,
    headers: String,
    body: String,
    /// Says nothing at all instead.
    is_silent: bool,
}

fn reply(status: u16, body: &serde_json::Value) -> Reply {
    Reply {
        status,
        headers: String::new(),
        body: body.to_string(),
        is_silent: false,
    }
}

fn refusal(status: u16, code: &str, message: &str) -> Reply {
    reply(
        status,
        &serde_json::json!({ "error": code, "message": message }),
    )
}

fn accepted(next_minute_ms: i64) -> Reply {
    reply(
        200,
        &serde_json::json!({
            "pace": { "fastSeconds": 5, "slowSeconds": 300 },
            "nextMinuteMs": next_minute_ms,
        }),
    )
}

fn with_authorities(mut answer: Reply, authorities: &[String]) -> Reply {
    let mut body: serde_json::Value = serde_json::from_str(&answer.body).expect("JSON");
    body["authorities"] = serde_json::json!(authorities);
    answer.body = body.to_string();
    answer
}

type Answer = Box<dyn FnMut(&Request) -> Reply + Send>;

struct Shared {
    answer: Mutex<Answer>,
    seen: Mutex<Vec<Request>>,
}

struct FakeHub {
    port: u16,
    shared: Arc<Shared>,
    identity: watch::Sender<Arc<ServerConfig>>,
}

fn server_config((certificate, key): Identity) -> Arc<ServerConfig> {
    let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(certificate)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
        )
        .expect("a certificate with its key");
    Arc::new(config)
}

impl FakeHub {
    async fn start(
        identity: Identity,
        answer: impl FnMut(&Request) -> Reply + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
        let port = listener.local_addr().expect("address").port();
        let shared = Arc::new(Shared {
            answer: Mutex::new(Box::new(answer)),
            seen: Mutex::default(),
        });
        let (sender, identity) = watch::channel(server_config(identity));
        let inside = Arc::clone(&shared);
        tokio::spawn(async move {
            for connection in 0.. {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(serve(
                    stream,
                    connection,
                    identity.clone(),
                    Arc::clone(&inside),
                ));
            }
        });
        Self {
            port,
            shared,
            identity: sender,
        }
    }

    /// Changes the certificate, and closes every connection.
    async fn change_to(&self, identity: Identity) {
        self.identity.send_replace(server_config(identity));
        // So that the other side has noticed, and doesn't use one of them again.
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    fn answer(&self, answer: impl FnMut(&Request) -> Reply + Send + 'static) {
        *self.shared.answer.lock().expect("lock") = Box::new(answer);
    }

    fn seen(&self) -> Vec<Request> {
        self.shared.seen.lock().expect("lock").clone()
    }

    fn paths(&self) -> Vec<String> {
        self.seen()
            .into_iter()
            .map(|request| request.path)
            .collect()
    }

    /// Every history block that arrived, whether it was accepted or not.
    fn blocks(&self) -> Vec<MinuteBlock> {
        self.seen()
            .iter()
            .filter_map(|request| request.batch().minutes)
            .collect()
    }

    fn forget(&self) {
        self.shared.seen.lock().expect("lock").clear();
    }

    fn line(&self, trust: Trust) -> JoinLine {
        JoinLine {
            host: "127.0.0.1".to_string(),
            port: self.port,
            trust,
            code: CODE.to_string(),
        }
    }

    fn joined(&self) -> LinkState {
        serde_json::from_value(serde_json::json!({
            "host": "127.0.0.1",
            "port": self.port,
            "authorities": [to_hex(AUTHORITY_A)],
            "machineId": "m-1",
            "machineName": "nas",
            "token": TOKEN,
            "nameSalt": "salt",
        }))
        .expect("a link")
    }
}

/// HTTP/1.1, as much of it as these tests need.
async fn serve(
    stream: TcpStream,
    connection: usize,
    mut identity: watch::Receiver<Arc<ServerConfig>>,
    shared: Arc<Shared>,
) {
    let config = Arc::clone(&identity.borrow_and_update());
    // A client that doesn't trust the certificate hangs up here.
    let Ok(mut stream) = TlsAcceptor::from(config).accept(stream).await else {
        return;
    };
    let mut bytes = Vec::new();
    loop {
        let (request, length) = loop {
            if let Some(found) = parse(&bytes, connection) {
                break found;
            }
            let mut chunk = [0_u8; 16 * 1024];
            let read = tokio::select! {
                read = stream.read(&mut chunk) => read.unwrap_or(0),
                _ = identity.changed() => 0,
            };
            if read == 0 {
                let _ = stream.shutdown().await;
                return;
            }
            bytes.extend_from_slice(&chunk[..read]);
        };
        bytes.drain(..length);
        let answer = (shared.answer.lock().expect("lock"))(&request);
        shared.seen.lock().expect("lock").push(request);
        if answer.is_silent {
            // Longer than any request may take.
            pass(Duration::from_secs(31)).await;
            std::future::pending::<()>().await;
        }
        let text = format!(
            "HTTP/1.1 {} -\r\ncontent-length: {}\r\n{}\r\n{}",
            answer.status,
            answer.body.len(),
            answer.headers,
            answer.body
        );
        if stream.write_all(text.as_bytes()).await.is_err() || stream.flush().await.is_err() {
            return;
        }
    }
}

/// A whole request at the start of `bytes`, and how long it is.
fn parse(bytes: &[u8], connection: usize) -> Option<(Request, usize)> {
    let head_end = bytes.windows(4).position(|four| four == b"\r\n\r\n")? + 4;
    let head = std::str::from_utf8(&bytes[..head_end]).expect("a text head");
    let header = |name: &str| {
        head.lines()
            .filter_map(|line| line.split_once(": "))
            .find(|(found, _)| found.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.to_string())
    };
    let length = header("content-length").map_or(0, |value| value.parse().expect("a length"));
    let body = bytes.get(head_end..head_end + length)?;
    let body = if header("content-encoding").as_deref() == Some("gzip") {
        let mut unpacked = Vec::new();
        flate2::read::GzDecoder::new(body)
            .read_to_end(&mut unpacked)
            .expect("gzip");
        unpacked
    } else {
        body.to_vec()
    };
    let path = head.split_whitespace().nth(1).expect("a path").to_string();
    let request = Request {
        path,
        authorization: header("authorization"),
        body,
        connection,
    };
    Some((request, head_end + length))
}

/// What a real hub does with history: it keeps each minute, moves its cursor, and
/// refuses a batch that breaks a rule or that the test wants refused.
#[derive(Default)]
struct Kept {
    next_ms: i64,
    minutes: BTreeMap<i64, f64>,
}

type SharedKept = Arc<Mutex<Kept>>;

fn keeping(
    kept: &SharedKept,
    mut refuses: impl FnMut(&Batch) -> Option<Reply> + Send + 'static,
) -> impl FnMut(&Request) -> Reply + Send + 'static {
    let kept = Arc::clone(kept);
    move |request| {
        let batch = request.batch();
        if let Err(reason) = batch.validate() {
            return refusal(400, error_code::BAD_REQUEST, &reason);
        }
        if let Some(refusal) = refuses(&batch) {
            return refusal;
        }
        let mut kept = kept.lock().expect("lock");
        if let Some(block) = batch.minutes
            && block.from_ms <= kept.next_ms
        {
            for minute in &block.minutes {
                kept.minutes.insert(minute.start_ms, minute.rows[0].2);
            }
            kept.next_ms = kept.next_ms.max(block.to_ms);
        }
        accepted(kept.next_ms)
    }
}

fn kept_from(next_ms: i64) -> SharedKept {
    Arc::new(Mutex::new(Kept {
        next_ms,
        ..Kept::default()
    }))
}

fn series(key: &str) -> SeriesDef {
    SeriesDef {
        key: key.to_string(),
        unit: Unit::Percent,
        label: key.to_string(),
        high: None,
        critical: None,
    }
}

/// A machine whose clock stands still, with one value in every finished minute.
struct Machine {
    now_ms: i64,
    /// Lets a hub change the clock while a request is in flight.
    shared_clock: Option<Arc<AtomicI64>>,
    /// Its history ends here.
    stored_until_ms: i64,
    history_cpu: f64,
    disks: Vec<String>,
    label: String,
    problem: Option<String>,
    /// How many minutes each read wanted.
    reads: Vec<usize>,
    /// Optional storage lag, independent of the simulated wall clock.
    require_fresh_commit: bool,
    commit_generation: u64,
    replay_after_generation: Option<u64>,
    rollbacks: usize,
}

impl Machine {
    /// With this many finished minutes since [`START_MS`].
    fn with_minutes(count: i64) -> Self {
        let end_ms = START_MS + count * MINUTE_MS;
        Self {
            // Long enough after the last minute that it counts as finished.
            now_ms: end_ms + 10_000,
            shared_clock: None,
            stored_until_ms: end_ms,
            history_cpu: 1.0,
            disks: Vec::new(),
            label: "CPU".to_string(),
            problem: None,
            reads: Vec::new(),
            require_fresh_commit: false,
            commit_generation: 1,
            replay_after_generation: None,
            rollbacks: 0,
        }
    }
}

impl Source for Machine {
    fn now_ms(&self) -> i64 {
        self.shared_clock
            .as_ref()
            .map_or(self.now_ms, |clock| clock.load(Ordering::Relaxed))
    }

    async fn clock_rolled_back(&mut self) -> Result<(), String> {
        self.rollbacks += 1;
        if self.require_fresh_commit {
            self.replay_after_generation = Some(self.commit_generation);
        }
        Ok(())
    }

    async fn reading(&mut self) -> Option<Reading> {
        let cpu = SeriesDef {
            label: self.label.clone(),
            ..series("cpu.percent")
        };
        Some(Reading {
            captured_at_ms: self.now_ms(),
            uptime_seconds: 60,
            series: vec![(cpu, Some(1.0))],
            processes: Vec::new(),
        })
    }

    async fn facts(&mut self) -> Option<Facts> {
        Some(Facts {
            hostname: "nas".to_string(),
            platform: "linux".to_string(),
            arch: "x86_64".to_string(),
            distro: "Test".to_string(),
            kernel: "1".to_string(),
            runtime: "Linux".to_string(),
            cores: 1,
            memory_total_bytes: 1,
            swap_total_bytes: 0,
            gpus: Vec::new(),
            filesystems: Vec::<FilesystemFacts>::new(),
        })
    }

    async fn minutes(&mut self, from_ms: i64, to_ms: i64) -> Result<MinuteBlock, String> {
        self.minutes_at_most(from_ms, to_ms, usize::MAX).await
    }

    async fn minutes_at_most(
        &mut self,
        from_ms: i64,
        to_ms: i64,
        most: usize,
    ) -> Result<MinuteBlock, String> {
        self.reads.push(most);
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        if self
            .replay_after_generation
            .is_some_and(|generation| self.commit_generation <= generation)
        {
            return Ok(MinuteBuilder::default().build(from_ms, from_ms));
        }
        self.replay_after_generation = None;
        let to_ms = to_ms.min(self.stored_until_ms).max(from_ms);
        let mut builder = MinuteBuilder::default();
        let mut at_ms = from_ms.max(START_MS);
        while at_ms < to_ms && builder.minute_count() <= 120 {
            builder.add(at_ms, &series("cpu.percent"), self.history_cpu);
            for disk in &self.disks {
                builder.add(at_ms, &series(&format!("disk.percent:{disk}")), 2.0);
            }
            at_ms += MINUTE_MS;
        }
        Ok(builder.build(from_ms, to_ms))
    }
}

thread_local! {
    /// Each test has a thread and a clock of its own, which the test and its hub
    /// both move, one after the other.
    static CLOCK: Arc<tokio::sync::Mutex<()>> = Arc::default();
}

/// Lets this much time pass at once.
async fn pass(time: Duration) {
    let clock = CLOCK.with(Arc::clone);
    let _turn = clock.lock().await;
    tokio::time::pause();
    tokio::time::advance(time).await;
    tokio::time::resume();
}

fn now(sender: &Sender<Machine>) -> LinkStatus {
    sender.status().borrow().clone()
}

/// What [`Sender::run`] does for `time`, without waiting for it.
async fn run_for(sender: &mut Sender<Machine>, time: Duration) {
    let mut passed = Duration::ZERO;
    while passed < time {
        let wait = sender.step().await;
        assert!(wait > Duration::ZERO, "a loop without a pause");
        pass(wait).await;
        passed += wait;
    }
}

fn sender(hub: &FakeHub, machine: Machine) -> Sender<Machine> {
    Sender::new(machine, hub.joined(), None, VERSION)
}

fn numbers(block: &MinuteBlock) -> Vec<i64> {
    let minute = |at_ms| (at_ms - START_MS) / MINUTE_MS;
    block.minutes.iter().map(|m| minute(m.start_ms)).collect()
}

fn join_answers(authority: &'static [u8]) -> impl FnMut(&Request) -> Reply + Send {
    move |request| match request.path.as_str() {
        PATH_IDENTITY => reply(
            200,
            &serde_json::to_value(IdentityReply {
                app: "tinytop-hub".to_string(),
                protocols: vec![PROTOCOL_VERSION],
                authority: Some(to_hex(authority)),
            })
            .expect("JSON"),
        ),
        PATH_JOIN => reply(
            200,
            &serde_json::to_value(JoinReply {
                machine_id: "m-1".to_string(),
                machine_name: "na\u{202e}s".to_string(),
                token: TOKEN.to_string(),
            })
            .expect("JSON"),
        ),
        other => panic!("unexpected request to {other}"),
    }
}

// Joining

#[tokio::test]
async fn joining_the_right_hub_saves_its_authority_and_the_token() {
    let hub = FakeHub::start(HUB_A, join_answers(AUTHORITY_A)).await;
    let line = hub.line(Trust::Pinned(sha256(AUTHORITY_A)));
    let long_name = "n".repeat(1_000);
    let link = join(&line, &long_name, VERSION).await.expect("join");
    assert_eq!(link.token, TOKEN);
    assert_eq!(link.authorities, [to_hex(AUTHORITY_A)]);
    assert_eq!(link.machine_name, "na s");
    assert_eq!(hub.paths(), [PATH_IDENTITY, PATH_JOIN]);
    let request: tinytop_link::JoinRequest =
        serde_json::from_slice(&hub.seen()[1].body).expect("a join request");
    assert_eq!(request.code, CODE);
    assert!(request.hostname.len() <= 256);
}

#[tokio::test]
async fn a_server_with_the_wrong_certificate_never_gets_the_code() {
    let pin = Trust::Pinned(sha256(AUTHORITY_A));
    for (what, identity, claims, trust, expected_paths) in [
        // Says openly that it is another hub.
        (
            "another hub",
            HUB_B,
            AUTHORITY_B,
            pin,
            vec![PATH_IDENTITY.to_string()],
        ),
        // Repeats the right authority, which is public, but can't prove it.
        (
            "an impostor",
            HUB_B,
            AUTHORITY_A,
            pin,
            vec![PATH_IDENTITY.to_string()],
        ),
        // Has a certificate of the right authority for another name.
        (
            "another name",
            OTHER_NAME_A,
            AUTHORITY_A,
            pin,
            vec![PATH_IDENTITY.to_string()],
        ),
        // A public hub needs a certificate that the web trusts.
        ("not public", HUB_A, AUTHORITY_A, Trust::Public, Vec::new()),
    ] {
        let hub = FakeHub::start(identity, join_answers(claims)).await;
        let error = join(&hub.line(trust), "nas", VERSION)
            .await
            .expect_err(what);
        assert!(matches!(error, LinkError::NotTrusted(_)), "{what}: {error}");
        assert_eq!(hub.paths(), expected_paths, "{what}");
        for request in hub.seen() {
            assert!(!String::from_utf8_lossy(&request.body).contains(CODE));
        }
    }
}

#[tokio::test]
async fn a_redirect_does_not_take_the_token_elsewhere() {
    let elsewhere = FakeHub::start(HUB_A, |_| accepted(START_MS)).await;
    let port = elsewhere.port;
    let hub = FakeHub::start(HUB_A, move |_| Reply {
        headers: format!("location: https://tinytop-hub.internal:{port}{PATH_BATCH}\r\n"),
        ..reply(307, &serde_json::json!({}))
    })
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(0));
    sender.step().await;
    assert!(!now(&sender).connected);
    assert_eq!(hub.seen().len(), 1);
    assert!(elsewhere.seen().is_empty());
}

#[tokio::test]
async fn an_impostor_never_sees_a_report() {
    let hub = FakeHub::start(HUB_B, |_| accepted(START_MS)).await;
    let mut sender = sender(&hub, Machine::with_minutes(1));
    sender.step().await;
    let error = now(&sender).last_error.expect("an error");
    assert!(error.contains("not your hub"), "{error}");
    assert!(hub.seen().is_empty());
}

// New authorities

struct Rotation {
    folder: tempfile::TempDir,
    hub: FakeHub,
    sender: Sender<Machine>,
}

impl Rotation {
    /// A machine that trusts authority A, and a hub that announces `authorities`
    /// whenever the machine reports others.
    async fn new(authorities: &[String]) -> Self {
        let hub = FakeHub::start(HUB_A, announcing(authorities)).await;
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("hub-link.json");
        hub.joined().save(&path).expect("save");
        let machine = Machine::with_minutes(0);
        let sender = Sender::new(machine, hub.joined(), Some(path), VERSION);
        Self {
            folder,
            hub,
            sender,
        }
    }

    fn saved(&self) -> LinkState {
        LinkState::load(&self.folder.path().join("hub-link.json"))
            .expect("read")
            .expect("a link")
    }

    /// Sends a live report.
    async fn report(&mut self) -> LinkStatus {
        self.sender.step().await;
        pass(Duration::from_secs(60)).await;
        now(&self.sender)
    }
}

fn announcing(authorities: &[String]) -> impl FnMut(&Request) -> Reply + Send + 'static {
    let authorities = authorities.to_vec();
    let pins: Vec<String> = authorities
        .iter()
        .filter_map(|authority| tinytop_link::from_hex(authority))
        .map(|der| to_hex(&sha256(&der)))
        .collect();
    move |request| {
        let answer = accepted(START_MS);
        if request.batch().trusts == pins {
            answer
        } else {
            with_authorities(answer, &authorities)
        }
    }
}

#[tokio::test]
async fn a_new_authority_replaces_the_old_one_after_it_has_worked() {
    let both = [to_hex(AUTHORITY_A), to_hex(AUTHORITY_B)];
    let mut rotation = Rotation::new(&both).await;
    assert_eq!(rotation.report().await.last_error, None);
    // Announced, and not proved yet.
    assert_eq!(rotation.saved().authorities, both);
    assert_eq!(rotation.saved().proven_authorities, both[..1]);
    assert_eq!(rotation.report().await.last_error, None);
    assert!(rotation.saved().proven_authorities.is_empty());
    let last = rotation.hub.seen().pop().expect("a request").batch();
    assert_eq!(last.trusts.len(), 2);

    // The hub changes to the new one, and later drops the old one.
    rotation.hub.change_to(HUB_B).await;
    rotation.hub.answer(announcing(&both[1..]));
    for _ in 0..2 {
        let status = rotation.report().await;
        assert!(status.connected, "{:?}", status.last_error);
    }
    assert_eq!(rotation.saved().authorities, both[1..]);
    assert!(rotation.saved().proven_authorities.is_empty());
}

#[tokio::test]
async fn a_list_that_is_not_certificates_is_refused_and_changes_nothing() {
    let a_key = to_hex(HUB_A.1);
    let too_many = vec![to_hex(AUTHORITY_A); 5];
    for authorities in [
        vec!["00".to_string()],
        vec!["not hexadecimal".to_string()],
        vec![to_hex(AUTHORITY_A), a_key],
        too_many,
    ] {
        let mut rotation = Rotation::new(&authorities).await;
        for _ in 0..2 {
            let status = rotation.report().await;
            assert!(status.connected);
            let error = status.last_error.expect("a warning");
            assert!(error.contains("can't be used"), "{error}");
        }
        assert_eq!(rotation.saved(), rotation.hub.joined());
    }
}

/// The hub announces an authority that doesn't sign its own certificate.
#[tokio::test]
async fn an_authority_that_does_not_fit_the_hub_does_not_lock_the_machine_out() {
    let only_b = [to_hex(AUTHORITY_B)];
    let mut rotation = Rotation::new(&only_b).await;
    assert!(rotation.report().await.connected);
    // The new one is tried once and fails, then the old one works again.
    assert!(!rotation.report().await.connected);
    for _ in 0..3 {
        let status = rotation.report().await;
        assert!(status.connected);
        let error = status.last_error.expect("a warning");
        assert!(error.contains("doesn't match"), "{error}");
    }

    // A restart goes through the same, and also ends up with the old one.
    let path = rotation.folder.path().join("hub-link.json");
    let machine = Machine::with_minutes(0);
    rotation.sender = Sender::new(machine, rotation.saved(), Some(path), VERSION);
    rotation.report().await;
    assert!(rotation.report().await.connected);

    // When the hub does change to the announced one, the machine follows.
    rotation.hub.change_to(HUB_B).await;
    rotation.report().await;
    let status = rotation.report().await;
    assert!(status.connected, "{:?}", status.last_error);
    assert_eq!(status.last_error, None);
    assert_eq!(rotation.saved().authorities, only_b);
    assert!(rotation.saved().proven_authorities.is_empty());
}

#[tokio::test]
async fn an_authority_that_the_hub_withdraws_is_forgotten() {
    let mut rotation = Rotation::new(&[to_hex(AUTHORITY_B)]).await;
    for _ in 0..3 {
        rotation.report().await;
    }
    rotation.hub.answer(announcing(&[to_hex(AUTHORITY_A)]));
    assert_eq!(rotation.report().await.last_error, None);
    assert_eq!(rotation.saved(), rotation.hub.joined());
}

#[tokio::test]
async fn an_authority_that_can_not_be_saved_is_not_used() {
    let both = [to_hex(AUTHORITY_A), to_hex(AUTHORITY_B)];
    let mut rotation = Rotation::new(&both).await;
    // A folder in the place of the lock file makes every change fail.
    let lock = rotation.folder.path().join("hub-link.json.lock");
    std::fs::create_dir(&lock).expect("folder");
    for _ in 0..2 {
        let status = rotation.report().await;
        assert!(status.connected);
        assert!(status.last_error.expect("a warning").contains("not saved"));
    }
    assert_eq!(rotation.saved(), rotation.hub.joined());
    let last = rotation.hub.seen().pop().expect("a request").batch();
    assert_eq!(last.trusts.len(), 1, "the hub must keep waiting");

    std::fs::remove_dir(&lock).expect("remove");
    rotation.report().await;
    assert_eq!(rotation.saved().authorities, both);
}

// Refusals

#[tokio::test]
async fn a_removed_machine_asks_again_only_now_and_then() {
    let hub = FakeHub::start(HUB_A, |_| {
        refusal(401, error_code::NOT_AUTHORIZED, "removed")
    })
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(1));
    let wait = sender.step().await;
    assert!(now(&sender).revoked);
    assert!(wait >= Duration::from_secs(600), "{wait:?}");
    assert_eq!(
        hub.seen()[0].authorization.as_deref(),
        Some(format!("Bearer {TOKEN}").as_str())
    );

    // A hub that was restored may know it again.
    hub.answer(|_| accepted(START_MS));
    pass(wait).await;
    sender.step().await;
    assert!(now(&sender).connected && !now(&sender).revoked);
}

#[tokio::test]
async fn one_refused_minute_is_found_and_only_that_one_is_left_out() {
    let bad_ms = START_MS + 40 * MINUTE_MS;
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, move |batch| {
            let block = batch.minutes.as_ref()?;
            let is_bad = block.minutes.iter().any(|m| m.start_ms == bad_ms);
            is_bad.then(|| refusal(400, error_code::BAD_REQUEST, "nonsense"))
        }),
    )
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(120));
    run_for(&mut sender, Duration::from_secs(60)).await;
    let kept = kept.lock().expect("lock");
    assert_eq!(kept.minutes.len(), 119);
    assert!(!kept.minutes.contains_key(&bad_ms));
    let status = now(&sender);
    assert_eq!((status.minutes_behind, status.minutes_left_out), (0, 1));
    assert_eq!((status.last_error, status.history_error), (None, None));
    // Halving, not trying one minute after the other.
    let blocks = hub.blocks().len();
    assert!(blocks <= 25, "{blocks} blocks");
}

#[tokio::test]
async fn after_a_refusal_history_travels_alone() {
    let kept = kept_from(START_MS);
    let mut refusals = 0;
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, move |batch| {
            let refuses = batch.minutes.is_some() && refusals == 0;
            refusals += i32::from(refuses);
            refuses.then(|| refusal(413, error_code::TOO_LARGE, "too large"))
        }),
    )
    .await;
    // So few that history and live reports normally travel together.
    let mut sender = sender(&hub, Machine::with_minutes(2));
    for _ in 0..2 {
        sender.step().await;
        pass(Duration::from_secs(5)).await;
    }
    let together = hub.seen()[1].batch();
    assert!(together.fast.is_some() && together.minutes.is_some());
    hub.forget();
    sender.step().await;
    sender.step().await;
    let seen = hub.seen();
    assert!(seen[0].batch().minutes.is_none(), "live first");
    assert!(seen[1].batch().fast.is_none(), "then history alone");
    assert_eq!(kept.lock().expect("lock").minutes.len(), 2);
}

/// A hub that is older than this program refuses every block of a newer format.
#[tokio::test]
async fn a_hub_that_refuses_all_history_loses_none_of_it() {
    let kept = kept_from(START_MS);
    let mut column = 100;
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, move |batch| {
            batch.minutes.as_ref()?;
            column += 7;
            let message = format!("the body can't be read at line 1, column {column}");
            Some(refusal(400, error_code::BAD_REQUEST, &message))
        }),
    )
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(30));
    run_for(&mut sender, Duration::from_secs(60)).await;
    let status = now(&sender);
    assert!(status.connected);
    assert_eq!(status.last_error, None);
    let error = status.history_error.expect("a lasting error");
    assert!(error.contains("refuses this machine's history"), "{error}");
    assert_eq!((status.minutes_behind, status.minutes_left_out), (30, 0));
    assert_eq!(kept.lock().expect("lock").next_ms, START_MS);

    // It asks again now and then, with one minute, and live reports go on.
    hub.forget();
    run_for(&mut sender, Duration::from_secs(1_500)).await;
    let blocks = hub.blocks();
    assert!((6..=12).contains(&blocks.len()), "{} blocks", blocks.len());
    assert!(blocks.iter().all(|block| block.minutes.len() == 1));
    assert!(blocks.iter().any(|block| numbers(block) == [0]));
    assert!(blocks.iter().any(|block| numbers(block)[0] >= 3));
    assert_eq!(kept.lock().expect("lock").next_ms, START_MS);
    assert_eq!(now(&sender).minutes_left_out, 0);
    let live = hub.seen().len() - blocks.len();
    assert!(live >= 250, "{live} live reports");
    assert!(now(&sender).history_error.is_some());

    // The hub is updated: everything arrives, from the first minute on.
    hub.answer(keeping(&kept, |_| None));
    run_for(&mut sender, Duration::from_secs(600)).await;
    assert_eq!(kept.lock().expect("lock").minutes.len(), 30);
    let status = now(&sender);
    assert_eq!((status.minutes_behind, status.minutes_left_out), (0, 0));
    assert_eq!(status.history_error, None);
}

#[tokio::test]
async fn several_damaged_minutes_do_not_hold_healthy_history_forever() {
    let bad_until = START_MS + 6 * MINUTE_MS;
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, move |batch| {
            batch
                .minutes
                .as_ref()?
                .minutes
                .iter()
                .any(|minute| minute.start_ms < bad_until)
                .then(|| refusal(400, error_code::BAD_REQUEST, "damaged minute"))
        }),
    )
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(30));
    run_for(&mut sender, Duration::from_secs(1_500)).await;
    let kept = kept.lock().expect("lock");
    assert_eq!(kept.next_ms, START_MS + 30 * MINUTE_MS);
    assert_eq!(kept.minutes.len(), 24);
    assert!(kept.minutes.keys().all(|minute| *minute >= bad_until));
    let status = now(&sender);
    assert_eq!((status.minutes_behind, status.minutes_left_out), (0, 6));
    assert_eq!(status.history_error, None);
}

#[tokio::test]
async fn a_hub_rewind_retries_history_before_pending_refusals() {
    let old_cursor = START_MS + 10 * MINUTE_MS;
    let kept = kept_from(old_cursor);
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, |batch| {
            batch
                .minutes
                .as_ref()
                .map(|_| refusal(400, error_code::BAD_REQUEST, "old hub"))
        }),
    )
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(16));
    run_for(&mut sender, Duration::from_secs(60)).await;
    assert!(now(&sender).history_error.is_some());
    assert_eq!(kept.lock().expect("lock").next_ms, old_cursor);

    kept.lock().expect("lock").next_ms = START_MS;
    hub.answer(keeping(&kept, |_| None));
    hub.forget();
    run_for(&mut sender, Duration::from_secs(330)).await;

    assert_eq!(
        hub.blocks().first().expect("restarted block").from_ms,
        START_MS
    );
    let minutes = kept.lock().expect("lock").minutes.clone();
    let expected: Vec<_> = (0..16)
        .map(|minute| START_MS + minute * MINUTE_MS)
        .collect();
    assert_eq!(minutes.into_keys().collect::<Vec<_>>(), expected);
    let status = now(&sender);
    assert_eq!((status.minutes_behind, status.minutes_left_out), (0, 0));
}

#[tokio::test]
async fn an_empty_later_probe_returns_to_the_oldest_minute() {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, |batch| {
            batch
                .minutes
                .as_ref()
                .map(|_| refusal(400, error_code::BAD_REQUEST, "old hub"))
        }),
    )
    .await;
    let mut machine = Machine::with_minutes(3);
    machine.now_ms += MINUTE_MS; // The later minute is still absent from history.
    let mut sender = sender(&hub, machine);
    run_for(&mut sender, Duration::from_secs(60)).await;
    assert!(now(&sender).history_error.is_some());

    hub.forget();
    let reads = sender.source_mut().reads.len();
    run_for(&mut sender, Duration::from_secs(310)).await;
    assert_eq!(
        hub.blocks().iter().map(numbers).collect::<Vec<_>>(),
        [vec![0]]
    );
    assert_eq!(
        sender.source_mut().reads.len() - reads,
        2,
        "oldest and one later probe"
    );
    assert_eq!(kept.lock().expect("lock").next_ms, START_MS);

    hub.answer(keeping(&kept, |_| None));
    run_for(&mut sender, Duration::from_secs(330)).await;
    assert_eq!(kept.lock().expect("lock").minutes.len(), 3);
    assert_eq!(now(&sender).minutes_left_out, 0);
}

#[tokio::test]
async fn a_refused_minute_waits_until_another_one_shows_that_it_is_alone() {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, |batch| {
            let block = batch.minutes.as_ref()?;
            let is_bad = block.minutes.iter().any(|m| m.start_ms == START_MS);
            is_bad.then(|| refusal(400, error_code::BAD_REQUEST, "nonsense"))
        }),
    )
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(1));
    run_for(&mut sender, Duration::from_secs(60)).await;
    assert_eq!(kept.lock().expect("lock").next_ms, START_MS);
    assert!(hub.blocks().len() <= 2, "{} blocks", hub.blocks().len());

    sender.source_mut().now_ms += MINUTE_MS;
    sender.source_mut().stored_until_ms += MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(60)).await;
    let minutes = kept.lock().expect("lock").minutes.clone();
    assert_eq!(
        minutes.into_keys().collect::<Vec<_>>(),
        [START_MS + MINUTE_MS]
    );
    assert_eq!(now(&sender).minutes_left_out, 1);
}

#[tokio::test]
async fn a_lone_refused_minute_is_explained_and_retried_without_new_samples() {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, |batch| {
            batch
                .minutes
                .as_ref()
                .map(|_| refusal(400, error_code::BAD_REQUEST, "old format"))
        }),
    )
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(1));
    run_for(&mut sender, Duration::from_secs(60)).await;
    let status = now(&sender);
    assert!(status.connected);
    let error = status.history_error.expect("explain a single refusal");
    for text in [
        "old format",
        "Retrying automatically",
        "Check the hub version and logs",
    ] {
        assert!(error.contains(text), "{error}");
    }
    hub.answer(keeping(&kept, |_| None));
    run_for(&mut sender, Duration::from_secs(180)).await;
    assert_eq!(kept.lock().expect("lock").next_ms, START_MS);
    run_for(&mut sender, Duration::from_secs(180)).await;
    assert_eq!(kept.lock().expect("lock").next_ms, START_MS + MINUTE_MS);
    let status = now(&sender);
    assert_eq!(status.history_error, None);
    assert_eq!((status.minutes_behind, status.minutes_left_out), (0, 0));
}

// A hub that is slow, busy or broken

#[tokio::test]
async fn a_block_that_the_hub_does_not_manage_gets_smaller() {
    let html = |status| Reply {
        body: "<html>".to_string(),
        ..reply(status, &serde_json::json!({}))
    };
    let silence = Reply {
        is_silent: true,
        ..html(200)
    };
    for (what, answer) in [
        (
            "a slow upload",
            refusal(408, error_code::INTERNAL, "too slow"),
        ),
        (
            "a problem in the hub",
            refusal(500, error_code::INTERNAL, "see its log"),
        ),
        ("a proxy that gives up", html(504)),
        ("a proxy with a limit", html(413)),
        ("no answer", silence),
    ] {
        let kept = kept_from(START_MS);
        let mut failures = 0;
        let hub = FakeHub::start(
            HUB_A,
            keeping(&kept, move |batch| {
                let fails = batch.minutes.is_some() && failures < 2;
                failures += i32::from(fails);
                fails.then(|| answer.clone())
            }),
        )
        .await;
        let mut sender = sender(&hub, Machine::with_minutes(120));
        while hub.blocks().len() < 3 {
            let wait = sender.step().await;
            pass(wait).await;
        }
        let sizes: Vec<usize> = hub.blocks().iter().map(|b| b.minutes.len()).collect();
        assert_eq!(sizes[..3], [120, 60, 30], "{what}");
    }
}

fn is_block(request: &Request) -> bool {
    request.batch().minutes.is_some()
}

#[tokio::test]
async fn a_busy_hub_is_left_alone_for_a_moment_on_the_same_connection() {
    for retry_after in ["retry-after: 0\r\n", "", "retry-after: 999999999\r\n"] {
        let hub = FakeHub::start(HUB_A, move |_| Reply {
            headers: retry_after.to_string(),
            ..refusal(429, error_code::TOO_MANY, "wait")
        })
        .await;
        let mut sender = sender(&hub, Machine::with_minutes(0));
        for _ in 0..4 {
            let wait = sender.step().await;
            let allowed = Duration::from_secs(1)..=Duration::from_secs(600);
            assert!(allowed.contains(&wait), "{wait:?} after {retry_after:?}");
        }
        let connections: Vec<usize> = hub.seen().iter().map(|r| r.connection).collect();
        assert_eq!(connections, [0; 4]);
    }
}

#[tokio::test]
async fn a_hub_that_never_moves_on_is_not_flooded() {
    let hub = FakeHub::start(HUB_A, |_| accepted(START_MS)).await;
    let mut sender = sender(&hub, Machine::with_minutes(500));
    run_for(&mut sender, Duration::from_secs(1_200)).await;
    let blocks = hub.blocks().len();
    assert!((3..=15).contains(&blocks), "{blocks} blocks in 20 minutes");
    assert!(hub.seen().len() >= 200, "live reports go on");
    let error = now(&sender).history_error.expect("an error");
    assert!(error.contains("keeps asking"), "{error}");
    assert_eq!(sender.source_mut().reads.len(), blocks);
}

/// Moving back and forth is no progress either.
#[tokio::test]
async fn a_hub_that_goes_round_in_circles_is_not_flooded() {
    let mut turn = 0;
    let hub = FakeHub::start(HUB_A, move |request| {
        turn += i64::from(is_block(request));
        accepted(START_MS + (turn % 2) * MINUTE_MS)
    })
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(500));
    run_for(&mut sender, Duration::from_secs(1_200)).await;
    let blocks = hub.blocks().len();
    assert!(blocks <= 30, "{blocks} blocks in 20 minutes");
}

#[tokio::test]
async fn a_hub_restored_from_a_backup_gets_the_minutes_again() {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(HUB_A, keeping(&kept, |_| None)).await;
    let mut sender = sender(&hub, Machine::with_minutes(300));
    run_for(&mut sender, Duration::from_secs(30)).await;
    assert_eq!(now(&sender).minutes_behind, 0);
    *kept.lock().expect("lock") = Kept {
        next_ms: START_MS + 10 * MINUTE_MS,
        ..Kept::default()
    };
    sender.source_mut().now_ms += MINUTE_MS;
    sender.source_mut().stored_until_ms += MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(30)).await;
    assert_eq!(kept.lock().expect("lock").minutes.len(), 291);
    let status = now(&sender);
    assert_eq!((status.minutes_behind, status.history_error), (0, None));
}

#[tokio::test]
async fn new_minutes_after_a_clock_rollback_are_replayed_behind_the_hub_cursor() {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(HUB_A, keeping(&kept, |_| None)).await;
    let mut sender = sender(&hub, Machine::with_minutes(20));
    run_for(&mut sender, Duration::from_secs(30)).await;
    assert_eq!(now(&sender).minutes_behind, 0);
    hub.forget();

    sender.source_mut().now_ms -= 10 * MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert!(
        hub.blocks().is_empty(),
        "the rolled-back current minute is not complete"
    );
    sender.source_mut().now_ms += MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(10)).await;
    let blocks = hub.blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(numbers(&blocks[0]), [10]);
    assert_eq!(
        kept.lock().expect("lock").next_ms,
        START_MS + 20 * MINUTE_MS
    );
    assert_eq!(now(&sender).history_error, None);

    // A second correction while replaying must move the replay position back.
    hub.forget();
    sender.source_mut().now_ms -= 3 * MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(10)).await;
    sender.source_mut().now_ms += MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert_eq!(numbers(&hub.blocks()[0]), [8]);

    hub.forget();
    sender.source_mut().now_ms = START_MS + 22 * MINUTE_MS + 10_000;
    sender.source_mut().stored_until_ms = START_MS + 22 * MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(30)).await;
    assert_eq!(kept.lock().expect("lock").minutes.len(), 22);
    let status = now(&sender);
    assert_eq!((status.minutes_behind, status.history_error), (0, None));
}

#[tokio::test]
async fn clock_catch_up_does_not_release_replay_before_a_new_commit() {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(HUB_A, keeping(&kept, |_| None)).await;
    let mut machine = Machine::with_minutes(20);
    machine.require_fresh_commit = true;
    let previous_now = machine.now_ms;
    let mut sender = sender(&hub, machine);
    run_for(&mut sender, Duration::from_secs(30)).await;
    hub.forget();

    sender.source_mut().now_ms -= 10 * MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert_eq!(sender.source_mut().rollbacks, 1);
    sender.source_mut().now_ms = previous_now + MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(20)).await;
    assert!(
        hub.blocks().is_empty(),
        "wall-clock catch-up is not a commit"
    );
    assert_eq!(
        kept.lock().expect("lock").next_ms,
        START_MS + 20 * MINUTE_MS
    );

    sender.source_mut().commit_generation += 1;
    run_for(&mut sender, Duration::from_secs(20)).await;
    assert_eq!(
        hub.blocks().iter().map(numbers).collect::<Vec<_>>(),
        [(10..20).collect::<Vec<_>>()]
    );
    assert_eq!(now(&sender).history_error, None);
}

#[tokio::test]
async fn a_rollback_during_a_request_replays_minutes_behind_its_acknowledgment() {
    let kept = kept_from(START_MS);
    let mut machine = Machine::with_minutes(20);
    machine.require_fresh_commit = true;
    let clock = Arc::new(AtomicI64::new(machine.now_ms));
    machine.shared_clock = Some(Arc::clone(&clock));
    let hub_clock = Arc::clone(&clock);
    let rolled_back_ms = START_MS + 10 * MINUTE_MS + 10_000;
    let mut first_block = true;
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, move |batch| {
            if batch.minutes.is_some() && std::mem::take(&mut first_block) {
                hub_clock.store(rolled_back_ms, Ordering::Relaxed);
            }
            None
        }),
    )
    .await;
    let mut sender = sender(&hub, machine);
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert_eq!(clock.load(Ordering::Relaxed), rolled_back_ms);
    assert_eq!(
        kept.lock().expect("lock").next_ms,
        START_MS + 20 * MINUTE_MS
    );
    assert_eq!(now(&sender).history_error, None);
    hub.forget();

    clock.store(rolled_back_ms + MINUTE_MS, Ordering::Relaxed);
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert!(
        hub.blocks().is_empty(),
        "the reply must arm the source's commit barrier"
    );
    assert_eq!(sender.source_mut().rollbacks, 1);
    sender.source_mut().commit_generation += 1;
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert_eq!(
        hub.blocks().iter().map(numbers).collect::<Vec<_>>(),
        [vec![10]]
    );
    let status = now(&sender);
    assert_eq!((status.minutes_behind, status.history_error), (0, None));
}

/// The hub already holds twenty minutes when the clock moves back to minute ten.
async fn before_rollback(path: &std::path::Path) -> (FakeHub, SharedKept, Sender<Machine>) {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(HUB_A, keeping(&kept, |_| None)).await;
    let link = hub.joined();
    link.save(path).expect("save link");
    let mut sender = Sender::new(Machine::with_minutes(20), link, Some(path.into()), VERSION);
    run_for(&mut sender, Duration::from_secs(30)).await;
    assert_eq!(kept.lock().expect("lock").minutes.len(), 20);
    hub.forget();
    (hub, kept, sender)
}

async fn interrupt_replay(mut sender: Sender<Machine>, hub: &FakeHub, kept: &SharedKept) {
    sender.source_mut().now_ms -= 10 * MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert_eq!(sender.source_mut().rollbacks, 1);
    assert!(hub.blocks().is_empty());
    assert_eq!(
        kept.lock().expect("lock").next_ms,
        START_MS + 20 * MINUTE_MS
    );
}

#[tokio::test]
async fn a_failed_replay_save_is_reported_and_retried_while_live_reports_continue() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("hub-link.json");
    let (hub, kept, mut sender) = before_rollback(&path).await;
    let lock = folder.path().join("hub-link.json.lock");
    std::fs::create_dir(&lock).expect("block the lock file");
    sender.source_mut().now_ms -= 10 * MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(10)).await;
    let status = now(&sender);
    assert!(status.connected);
    assert!(
        status
            .history_error
            .expect("a warning")
            .contains("not saved")
    );
    assert!(hub.seen().iter().any(|r| r.batch().fast.is_some()));
    let load = || LinkState::load(&path).expect("read").expect("link");
    assert_eq!(load(), hub.joined());

    std::fs::remove_dir(&lock).expect("allow saving again");
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert_eq!(now(&sender).history_error, None);
    drop(sender);
    let mut machine = Machine::with_minutes(11);
    machine.history_cpu = 42.0;
    let mut restarted = Sender::new(machine, load(), Some(path.clone()), VERSION);
    run_for(&mut restarted, Duration::from_secs(20)).await;
    assert_eq!(
        kept.lock().expect("lock").minutes[&(START_MS + 10 * MINUTE_MS)],
        42.0,
        "a restart must recover the retried save"
    );
}

#[tokio::test]
async fn a_changed_registration_never_inherits_the_old_senders_replay() {
    for change_token in [true, false] {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("hub-link.json");
        let (hub, kept, old) = before_rollback(&path).await;
        let snapshot = LinkState::load(&path).expect("read").expect("link");
        let mut replacement = snapshot.clone();
        if change_token {
            replacement.token.push_str("-rotated");
        } else {
            replacement.machine_id = "m-2".to_string();
        }
        replacement.save(&path).expect("replace registration");
        interrupt_replay(old, &hub, &kept).await;
        assert_eq!(LinkState::load(&path).expect("read"), Some(replacement));

        hub.forget();
        let mut stale = Sender::new(Machine::with_minutes(11), snapshot, Some(path), VERSION);
        stale.step().await;
        let status = now(&stale);
        assert!(!status.connected);
        assert!(
            status
                .last_error
                .expect("stale link")
                .contains("registration changed")
        );
        assert!(hub.seen().is_empty(), "no report for a stale registration");
    }
}

#[tokio::test]
async fn settings_change_preserves_pending_replay_behind_the_hub_cursor() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("hub-link.json");
    let (hub, kept, old) = before_rollback(&path).await;
    interrupt_replay(old, &hub, &kept).await;
    let mut link = LinkState::load(&path).expect("read").expect("link");
    link.hide_mounts = true;
    link.save(&path).expect("save settings");
    let updated = LinkState::load(&path).expect("read").expect("updated link");
    let mut machine = Machine::with_minutes(11);
    machine.history_cpu = 42.0;
    machine.disks.push("/private".to_string());
    machine.require_fresh_commit = true;
    let mut sender = Sender::new(machine, updated, Some(path), VERSION);
    run_for(&mut sender, Duration::from_secs(20)).await;
    assert!(hub.blocks().is_empty(), "wait for a fresh commit");
    sender.source_mut().commit_generation += 1;
    run_for(&mut sender, Duration::from_secs(20)).await;
    let blocks = hub.blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(numbers(&blocks[0]), [10]);
    assert_eq!(blocks[0].series.len(), 2);
    assert!(blocks[0].series.iter().all(|s| !s.key.contains("/private")));
    assert_eq!(now(&sender).history_error, None);
    let kept = kept.lock().expect("lock");
    assert_eq!(kept.next_ms, START_MS + 20 * MINUTE_MS);
    assert_eq!(kept.minutes[&(START_MS + 10 * MINUTE_MS)], 42.0);
}

#[tokio::test]
async fn replacement_recovers_replay_saved_after_its_settings_were_read() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("hub-link.json");
    let (hub, kept, old) = before_rollback(&path).await;
    // The supervisor reads the new settings before the old sender stops.
    let mut link = LinkState::load(&path).expect("read").expect("link");
    link.hide_mounts = true;
    link.save(&path).expect("save settings");
    let snapshot = LinkState::load(&path).expect("read").expect("updated link");
    interrupt_replay(old, &hub, &kept).await;
    assert!(
        LinkState::load(&path)
            .expect("read")
            .expect("link")
            .hide_mounts
    );

    let mut machine = Machine::with_minutes(11);
    machine.history_cpu = 42.0;
    let mut replacement = Sender::new(machine, snapshot, Some(path), VERSION);
    run_for(&mut replacement, Duration::from_secs(20)).await;
    assert_eq!(now(&replacement).history_error, None);
    assert_eq!(
        kept.lock().expect("lock").minutes[&(START_MS + 10 * MINUTE_MS)],
        42.0
    );
}

#[tokio::test]
async fn restart_after_clock_catch_up_corrects_minutes_behind_the_hub_cursor() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("hub-link.json");
    let (hub, kept, old) = before_rollback(&path).await;
    interrupt_replay(old, &hub, &kept).await;
    let load = || LinkState::load(&path).expect("read").expect("link");
    let mut machine = Machine::with_minutes(21);
    machine.history_cpu = 42.0;
    machine.require_fresh_commit = true;
    let mut sender = Sender::new(machine, load(), Some(path.clone()), VERSION);
    run_for(&mut sender, Duration::from_secs(20)).await;
    assert!(hub.blocks().is_empty(), "catch-up is not a fresh commit");
    sender.source_mut().commit_generation += 1;
    run_for(&mut sender, Duration::from_secs(20)).await;
    assert_eq!(now(&sender).history_error, None);
    {
        let kept = kept.lock().expect("lock");
        assert_eq!(kept.next_ms, START_MS + 21 * MINUTE_MS);
        for minute in 0..21 {
            assert_eq!(
                kept.minutes[&(START_MS + minute * MINUTE_MS)],
                if minute < 10 { 1.0 } else { 42.0 },
                "minute {minute}"
            );
        }
    }

    drop(sender);
    hub.forget();
    let mut restarted = Sender::new(
        Machine::with_minutes(21),
        load(),
        Some(path.clone()),
        VERSION,
    );
    run_for(&mut restarted, Duration::from_secs(20)).await;
    assert!(now(&restarted).connected);
    assert!(hub.blocks().is_empty(), "completed replay stays complete");
}

#[tokio::test]
async fn a_minute_that_can_not_be_is_not_followed() {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(HUB_A, |_| accepted(START_MS)).await;
    let mut sender = sender(&hub, Machine::with_minutes(10));
    for nonsense in [
        i64::MIN,
        -MINUTE_MS,
        START_MS + 1,
        START_MS + 11 * MINUTE_MS,
        i64::MAX,
    ] {
        hub.answer(move |_| accepted(nonsense));
        hub.forget();
        run_for(&mut sender, Duration::from_secs(20)).await;
        let status = now(&sender);
        assert!(status.connected, "live reports go on");
        let error = status.history_error.expect("an error");
        assert!(error.contains("can't be"), "{nonsense}: {error}");
        assert!(hub.blocks().is_empty(), "{nonsense}");
    }
    hub.answer(keeping(&kept, |_| None));
    run_for(&mut sender, Duration::from_secs(20)).await;
    assert_eq!(kept.lock().expect("lock").minutes.len(), 10);
    assert_eq!(now(&sender).history_error, None);
}

// The machine's own side

#[tokio::test]
async fn only_the_minutes_that_fit_are_read() {
    let kept = kept_from(START_MS);
    let mut is_first = true;
    let hub = FakeHub::start(
        HUB_A,
        keeping(&kept, move |batch| {
            let refuses = batch.minutes.is_some() && std::mem::take(&mut is_first);
            refuses.then(|| refusal(500, error_code::INTERNAL, "busy"))
        }),
    )
    .await;
    let mut sender = sender(&hub, Machine::with_minutes(120));
    run_for(&mut sender, Duration::from_secs(5)).await;
    assert_eq!(sender.source_mut().reads[..2], [120, 60]);
}

#[tokio::test]
async fn a_minute_that_is_not_stored_yet_is_sent_later_and_whole() {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(HUB_A, keeping(&kept, |_| None)).await;
    let mut machine = Machine::with_minutes(3);
    machine.stored_until_ms -= MINUTE_MS;
    let mut sender = sender(&hub, machine);
    run_for(&mut sender, Duration::from_secs(30)).await;
    assert_eq!(kept.lock().expect("lock").minutes.len(), 2);
    assert_eq!(now(&sender).history_error, None);
    let reads = sender.source_mut().reads.len();
    assert!(reads <= 10, "{reads} reads");

    sender.source_mut().stored_until_ms += MINUTE_MS;
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert_eq!(kept.lock().expect("lock").minutes.len(), 3);
}

#[tokio::test]
async fn history_that_can_not_be_read_is_not_kept_quiet() {
    let hub = FakeHub::start(HUB_A, |_| accepted(START_MS)).await;
    let mut machine = Machine::with_minutes(100);
    machine.problem = Some("the disk is broken".to_string());
    let mut sender = sender(&hub, machine);
    run_for(&mut sender, Duration::from_secs(20)).await;
    let status = now(&sender);
    assert!(status.connected);
    let error = status.history_error.expect("an error");
    assert!(error.contains("the disk is broken"), "{error}");
}

#[tokio::test]
async fn two_hidden_disks_with_the_same_name_do_not_stop_the_history() {
    // The names have six digits, so among some thousand paths two are the same.
    let mut names = std::collections::HashMap::new();
    let (first, second) = (0..100_000)
        .find_map(|number| {
            let mount = format!("/mnt/{number}");
            let mut name = to_hex(&sha256(format!("salt\0{mount}").as_bytes()));
            name.truncate(6);
            names
                .insert(name, mount.clone())
                .map(|earlier| (earlier, mount))
        })
        .expect("two paths with the same name");
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(HUB_A, keeping(&kept, |_| None)).await;
    let mut machine = Machine::with_minutes(3);
    machine.disks = vec![first, "/srv".to_string(), second];
    let mut link = hub.joined();
    link.hide_mounts = true;
    let mut sender = Sender::new(machine, link, None, VERSION);
    run_for(&mut sender, Duration::from_secs(10)).await;
    assert_eq!(kept.lock().expect("lock").minutes.len(), 3);
    let blocks = hub.blocks();
    assert_eq!(blocks.len(), 1, "nothing was refused");
    assert_eq!(blocks[0].series.len(), 3);
    assert!(blocks[0].minutes.iter().all(|m| m.rows.len() == 3));
}

#[tokio::test]
async fn a_name_that_reads_backwards_does_not_get_the_report_refused() {
    let kept = kept_from(START_MS);
    let hub = FakeHub::start(HUB_A, keeping(&kept, |_| None)).await;
    let mut machine = Machine::with_minutes(0);
    machine.label = "CPU \u{202e}exe".to_string();
    let mut sender = sender(&hub, machine);
    sender.step().await;
    assert_eq!(now(&sender).last_error, None);
    let slow = hub.seen()[0].batch().slow.expect("facts");
    assert!(slow.catalog[0].label.starts_with("CPU exe~"));
    let pace = hub.seen()[0].batch().pace.expect("a pace");
    assert_eq!(pace, Pace::default());
}
