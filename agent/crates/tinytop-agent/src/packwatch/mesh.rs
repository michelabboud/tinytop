//! Authenticated, observation-only PackWatch transport. See the transport report.
//!
//! Certificate pins grant read access to explicit check IDs, never execution.
//! Each connection handles one bounded request. No Hub credentials are used.

mod cursor;
pub(super) mod state;
#[cfg(test)]
mod tests;

pub(crate) use cursor::ObservationCursor;
pub(crate) use state::{MeshIdentity, MeshStore, PairingOffer, Peer};

use std::{
    collections::{BTreeSet, HashMap},
    net::SocketAddr,
    sync::Arc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use rustls::{ClientConfig, RootCertStore, ServerConfig, pki_types::ServerName};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Mutex, Semaphore, watch},
    task::JoinSet,
};
use tokio_rustls::{TlsAcceptor, TlsConnector};

pub(crate) const PROTOCOL_VERSION: u32 = 1;
pub(crate) const MAX_PEERS: usize = 32;
pub(crate) const MAX_CHECKS: usize = 64;
pub(crate) const MAX_FRAME_BYTES: usize = 64 * 1024;
const MAX_SESSIONS: usize = 8;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const MIN_REQUEST_INTERVAL: Duration = Duration::from_secs(1);
const MAX_FRESHNESS: Duration = Duration::from_secs(60 * 60);
const TRAFFIC_BYTES_PER_SECOND: f64 = 5.0 * 1024.0;
const CERTIFICATE_NAME: &str = "packwatch.local";
const ALPN: &[u8] = b"tinytop-packwatch/1";
const NONCE_BYTES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ObservationState {
    Healthy,
    Unhealthy,
    Unknown,
    Stale,
}

/// The runtime supplies local checks only. Peer reports must never be forwarded.
#[derive(Clone, Debug)]
pub(crate) struct LocalSnapshot {
    pub boot_id: String,
    pub observations: Vec<LocalObservation>,
}

#[derive(Clone, Debug)]
pub(crate) struct LocalObservation {
    pub check_id: String,
    pub sequence: u64,
    pub config_revision: u64,
    pub observed_at: Instant,
    pub observed_unix_ms: u64,
    pub duration_ms: u64,
    pub state: ObservationState,
    pub reason_code: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PeerObservation {
    pub observer_id: String,
    pub boot_id: String,
    pub check_id: String,
    pub sequence: u64,
    pub config_revision: u64,
    pub observed_unix_ms: u64,
    pub duration_ms: u64,
    pub state: ObservationState,
    pub reason_code: String,
    /// Conservative age includes the entire round trip when returned by fetch.
    pub age_ms: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct PeerBatch {
    pub peer_id: String,
    pub received_at: Instant,
    pub round_trip: Duration,
    pub observations: Vec<PeerObservation>,
    grant_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u32,
    request_id: String,
    observer_id: String,
    check_ids: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    version: u32,
    request_id: String,
    observer_id: String,
    observations: Vec<PeerObservation>,
}

fn valid_check_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 48
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

fn valid_nonce(value: &str) -> bool {
    value.len() == NONCE_BYTES * 2
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validate_checks(ids: &[String]) -> Result<(), String> {
    if ids.len() > MAX_CHECKS || ids.iter().any(|id| !valid_check_id(id)) {
        return Err("invalid_check_ids".into());
    }
    let unique: BTreeSet<_> = ids.iter().collect();
    if unique.len() != ids.len() {
        return Err("duplicate_check_ids".into());
    }
    Ok(())
}

fn validate_reason(reason: &str) -> bool {
    !reason.is_empty()
        && reason.len() <= 64
        && reason
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn millis(duration: Duration) -> u64 {
    duration.as_millis().min(u64::MAX as u128) as u64
}

fn random_nonce() -> Result<String, String> {
    let mut bytes = [0; NONCE_BYTES];
    getrandom::fill(&mut bytes).map_err(|_| "os_random_unavailable".to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

fn server_config(identity: &MeshIdentity, peers: &[Peer]) -> Result<ServerConfig, String> {
    let mut roots = RootCertStore::empty();
    for peer in peers {
        roots
            .add(peer.certificate())
            .map_err(|_| "invalid_peer_certificate".to_string())?;
    }
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots),
        crypto_provider(),
    )
    .build()
    .map_err(|_| "client_trust_unavailable".to_string())?;
    let mut config = ServerConfig::builder_with_provider(crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| "tls_configuration_failed".to_string())?
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![identity.certificate()], identity.private_key())
        .map_err(|_| "invalid_local_identity".to_string())?;
    config.alpn_protocols = vec![ALPN.to_vec()];
    config.max_early_data_size = 0;
    config.send_tls13_tickets = 0;
    config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    Ok(config)
}

fn client_config(identity: &MeshIdentity, peer: &Peer) -> Result<ClientConfig, String> {
    let mut roots = RootCertStore::empty();
    roots
        .add(peer.certificate())
        .map_err(|_| "invalid_peer_certificate".to_string())?;
    let mut config = ClientConfig::builder_with_provider(crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| "tls_configuration_failed".to_string())?
        .with_root_certificates(roots)
        .with_client_auth_cert(vec![identity.certificate()], identity.private_key())
        .map_err(|_| "invalid_local_identity".to_string())?;
    config.alpn_protocols = vec![ALPN.to_vec()];
    config.enable_early_data = false;
    config.resumption = rustls::client::Resumption::disabled();
    Ok(config)
}

async fn read_frame<T: for<'de> Deserialize<'de>>(
    stream: &mut (impl AsyncRead + Unpin),
) -> Result<T, String> {
    let size = stream
        .read_u32()
        .await
        .map_err(|_| "frame_header_failed".to_string())? as usize;
    if size == 0 || size > MAX_FRAME_BYTES {
        return Err("frame_size_invalid".into());
    }
    let mut bytes = vec![0; size];
    stream
        .read_exact(&mut bytes)
        .await
        .map_err(|_| "frame_body_failed".to_string())?;
    serde_json::from_slice(&bytes).map_err(|_| "frame_json_invalid".into())
}

async fn write_frame(stream: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > MAX_FRAME_BYTES {
        return Err("frame_size_invalid".into());
    }
    stream
        .write_u32(bytes.len() as u32)
        .await
        .map_err(|_| "frame_write_failed".to_string())?;
    stream
        .write_all(bytes)
        .await
        .map_err(|_| "frame_write_failed".to_string())?;
    stream
        .flush()
        .await
        .map_err(|_| "frame_write_failed".to_string())
}

/// One completed request per peer per second; bounded token bucket also caps bytes.
struct PeerBudget {
    last_request: Instant,
    updated: Instant,
    tokens: f64,
}

impl PeerBudget {
    fn new(now: Instant) -> Self {
        Self {
            last_request: now - MIN_REQUEST_INTERVAL,
            updated: now,
            tokens: TRAFFIC_BYTES_PER_SECOND,
        }
    }

    fn charge(&mut self, now: Instant, bytes: usize) -> bool {
        self.tokens = (self.tokens
            + now.duration_since(self.updated).as_secs_f64() * TRAFFIC_BYTES_PER_SECOND)
            .min((MAX_FRAME_BYTES + 4) as f64);
        self.updated = now;
        if bytes as f64 > self.tokens {
            return false;
        }
        self.tokens -= bytes as f64;
        true
    }

    fn begin_request(&mut self, now: Instant, bytes: usize) -> bool {
        if now.duration_since(self.last_request) < MIN_REQUEST_INTERVAL || !self.charge(now, bytes)
        {
            return false;
        }
        self.last_request = now;
        true
    }
}

fn response_for(
    identity: &MeshIdentity,
    peer: &Peer,
    request: &Request,
    snapshot: Option<LocalSnapshot>,
) -> Result<Response, String> {
    if request.version != PROTOCOL_VERSION
        || request.observer_id != peer.id
        || !valid_nonce(&request.request_id)
    {
        return Err("request_identity_or_version_invalid".into());
    }
    validate_checks(&request.check_ids)?;
    if request
        .check_ids
        .iter()
        .any(|id| !peer.inbound_checks.contains(id))
    {
        return Err("check_not_authorized".into());
    }
    let mut observations = Vec::new();
    let boot_id = snapshot
        .as_ref()
        .map_or("not_ready", |value| value.boot_id.as_str())
        .to_string();
    if let Some(snapshot) = snapshot {
        if !valid_check_id(&snapshot.boot_id) || snapshot.observations.len() > MAX_CHECKS {
            return Err("local_snapshot_invalid".into());
        }
        let now = Instant::now();
        let mut seen = BTreeSet::new();
        for check in snapshot.observations {
            if !valid_check_id(&check.check_id)
                || !seen.insert(check.check_id.clone())
                || !validate_reason(&check.reason_code)
                || check.observed_at > now
            {
                return Err("local_snapshot_invalid".into());
            }
            if request.check_ids.contains(&check.check_id) {
                observations.push(PeerObservation {
                    observer_id: identity.observer_id().into(),
                    boot_id: snapshot.boot_id.clone(),
                    check_id: check.check_id,
                    sequence: check.sequence,
                    config_revision: check.config_revision,
                    observed_unix_ms: check.observed_unix_ms,
                    duration_ms: check.duration_ms,
                    state: check.state,
                    reason_code: check.reason_code,
                    age_ms: millis(now.duration_since(check.observed_at)),
                });
            }
        }
    }
    for check_id in &request.check_ids {
        if !observations
            .iter()
            .any(|result| &result.check_id == check_id)
        {
            observations.push(PeerObservation {
                observer_id: identity.observer_id().into(),
                boot_id: boot_id.clone(),
                check_id: check_id.clone(),
                sequence: 0,
                config_revision: 0,
                observed_unix_ms: state::unix_ms()?,
                duration_ms: 0,
                state: ObservationState::Unknown,
                reason_code: "check_not_ready".into(),
                age_ms: 0,
            });
        }
    }
    Ok(Response {
        version: PROTOCOL_VERSION,
        request_id: request.request_id.clone(),
        observer_id: identity.observer_id().into(),
        observations,
    })
}

fn validate_response(
    peer: &Peer,
    request: &Request,
    mut response: Response,
    round_trip: Duration,
    freshness: Duration,
) -> Result<Vec<PeerObservation>, String> {
    if response.version != PROTOCOL_VERSION
        || response.request_id != request.request_id
        || response.observer_id != peer.id
        || response.observations.len() > MAX_CHECKS
    {
        return Err("response_binding_invalid".into());
    }
    let mut seen = BTreeSet::new();
    let boot_id = response
        .observations
        .first()
        .map(|result| result.boot_id.clone());
    for result in &mut response.observations {
        if result.observer_id != peer.id
            || !valid_check_id(&result.boot_id)
            || Some(&result.boot_id) != boot_id.as_ref()
            || !request.check_ids.contains(&result.check_id)
            || !peer.outbound_checks.contains(&result.check_id)
            || !seen.insert(result.check_id.clone())
            || !validate_reason(&result.reason_code)
        {
            return Err("response_observation_invalid".into());
        }
        result.age_ms = result.age_ms.saturating_add(millis(round_trip));
        if result.age_ms >= millis(freshness) {
            result.state = ObservationState::Stale;
            result.reason_code = "observation_expired".into();
        }
    }
    Ok(response.observations)
}

/// Binds are supplied by the operator; unspecified/wildcard IPs require explicit
/// CLI validation. This function never opens the dashboard or performs discovery.
pub(crate) async fn serve(
    listener: TcpListener,
    identity: Arc<MeshIdentity>,
    store: MeshStore,
    snapshots: watch::Receiver<Option<LocalSnapshot>>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), String> {
    validate_endpoint(
        listener
            .local_addr()
            .map_err(|_| "peer_listener_address_failed".to_string())?,
    )?;
    let permits = Arc::new(Semaphore::new(MAX_SESSIONS));
    let budgets: Arc<Mutex<HashMap<String, PeerBudget>>> = Arc::new(Mutex::new(HashMap::new()));
    let mut sessions = JoinSet::new();
    let rejected = Arc::new(AtomicU64::new(0));
    loop {
        if *shutdown.borrow() {
            break;
        }
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() { break; }
            }
            finished = sessions.join_next(), if !sessions.is_empty() => {
                if let Some(Err(error)) = finished {
                    eprintln!("tinytop: PackWatch peer task failed: {error}");
                }
            }
            accepted = listener.accept() => {
                let (stream, _) = accepted.map_err(|_| "peer_listener_accept_failed".to_string())?;
                let Ok(permit) = permits.clone().try_acquire_owned() else { continue; };
                let identity = identity.clone();
                let store = store.clone();
                let snapshots = snapshots.clone();
                let budgets = budgets.clone();
                let rejected = rejected.clone();
                sessions.spawn(async move {
                    let _permit = permit;
                    // All network work, including handshake and response, shares this deadline.
                    let result = tokio::time::timeout(REQUEST_TIMEOUT,
                        serve_one(stream, &identity, &store, snapshots, budgets)).await;
                    let reason = match result {
                        Ok(Ok(())) => return,
                        Ok(Err(reason)) => reason,
                        Err(_) => "peer_request_timeout".into(),
                    };
                    let count = rejected.fetch_add(1, Ordering::Relaxed).saturating_add(1);
                    // Exponentially sampled logs remain bounded under hostile traffic.
                    if count.is_power_of_two() {
                        eprintln!("tinytop: PackWatch peer request rejected ({reason}); total={count}");
                    }
                });
            }
        }
    }
    sessions.abort_all();
    while sessions.join_next().await.is_some() {}
    Ok(())
}

async fn serve_one(
    stream: TcpStream,
    identity: &MeshIdentity,
    store: &MeshStore,
    snapshots: watch::Receiver<Option<LocalSnapshot>>,
    budgets: Arc<Mutex<HashMap<String, PeerBudget>>>,
) -> Result<(), String> {
    let peers = store.peers()?;
    if peers.is_empty() {
        return Err("no_paired_peers".into());
    }
    let acceptor = TlsAcceptor::from(Arc::new(server_config(identity, &peers)?));
    let mut stream = acceptor
        .accept(stream)
        .await
        .map_err(|_| "peer_tls_rejected".to_string())?;
    let certificates = stream
        .get_ref()
        .1
        .peer_certificates()
        .ok_or("peer_certificate_missing")?;
    if certificates.len() != 1 || stream.get_ref().1.alpn_protocol() != Some(ALPN) {
        return Err("peer_certificate_or_protocol_invalid".into());
    }
    let peer = store.peer_by_certificate(certificates[0].as_ref())?;
    let size = stream
        .read_u32()
        .await
        .map_err(|_| "frame_header_failed".to_string())? as usize;
    if size == 0 || size > MAX_FRAME_BYTES {
        return Err("frame_size_invalid".into());
    }
    {
        let mut budgets = budgets.lock().await;
        let current = store.peers()?;
        budgets.retain(|id, _| current.iter().any(|peer| &peer.id == id));
        let now = Instant::now();
        let budget = budgets
            .entry(peer.id.clone())
            .or_insert_with(|| PeerBudget::new(now));
        if !budget.begin_request(now, size + 4) {
            return Err("peer_rate_limited".into());
        }
    }
    let mut body = vec![0; size];
    stream
        .read_exact(&mut body)
        .await
        .map_err(|_| "frame_body_failed".to_string())?;
    let request: Request =
        serde_json::from_slice(&body).map_err(|_| "frame_json_invalid".to_string())?;
    store.require_current(&peer)?;
    let response = response_for(identity, &peer, &request, snapshots.borrow().clone())?;
    let bytes =
        serde_json::to_vec(&response).map_err(|_| "response_encoding_failed".to_string())?;
    {
        let mut budgets = budgets.lock().await;
        // Removed peers do not leave unbounded entries behind after repeated re-pairing.
        let current = store.peers()?;
        budgets.retain(|id, _| current.iter().any(|peer| &peer.id == id));
        let now = Instant::now();
        let budget = budgets
            .entry(peer.id.clone())
            .or_insert_with(|| PeerBudget::new(now));
        if !budget.charge(now, bytes.len() + 4) {
            return Err("peer_rate_limited".into());
        }
    }
    store.require_current(&peer)?;
    write_frame(&mut stream, &bytes).await?;
    stream
        .shutdown()
        .await
        .map_err(|_| "peer_shutdown_failed".to_string())
}

/// Fetches observations from one configured IP address. A new TLS connection and
/// random request binding are used every time. Callers evaluate each sequence once.
pub(crate) async fn fetch(
    identity: &MeshIdentity,
    store: &MeshStore,
    peer_id: &str,
    check_ids: &[String],
    freshness: Duration,
) -> Result<PeerBatch, String> {
    validate_checks(check_ids)?;
    if freshness.is_zero() || freshness > MAX_FRESHNESS {
        return Err("freshness_invalid".into());
    }
    let peer = store.peer(peer_id)?;
    if check_ids
        .iter()
        .any(|id| !peer.outbound_checks.contains(id))
    {
        return Err("check_not_authorized".into());
    }
    let request = Request {
        version: PROTOCOL_VERSION,
        request_id: random_nonce()?,
        observer_id: identity.observer_id().into(),
        check_ids: check_ids.to_vec(),
    };
    let started = Instant::now();
    let response = tokio::time::timeout(REQUEST_TIMEOUT, async {
        let connector = TlsConnector::from(Arc::new(client_config(identity, &peer)?));
        let stream = TcpStream::connect(peer.endpoint)
            .await
            .map_err(|_| "peer_connect_failed".to_string())?;
        let name =
            ServerName::try_from(CERTIFICATE_NAME).map_err(|_| "tls_name_invalid".to_string())?;
        let mut stream = connector
            .connect(name, stream)
            .await
            .map_err(|_| "peer_tls_rejected".to_string())?;
        let certificates = stream
            .get_ref()
            .1
            .peer_certificates()
            .ok_or("peer_certificate_missing")?;
        if certificates.len() != 1
            || certificates[0].as_ref() != peer.certificate().as_ref()
            || stream.get_ref().1.alpn_protocol() != Some(ALPN)
        {
            return Err("peer_certificate_or_protocol_invalid".into());
        }
        let bytes =
            serde_json::to_vec(&request).map_err(|_| "request_encoding_failed".to_string())?;
        write_frame(&mut stream, &bytes).await?;
        read_frame::<Response>(&mut stream).await
    })
    .await
    .map_err(|_| "peer_request_timeout".to_string())??;
    let received_at = Instant::now();
    let round_trip = received_at.duration_since(started);
    store.require_current(&peer)?;
    let observations = validate_response(&peer, &request, response, round_trip, freshness)?;
    Ok(PeerBatch {
        peer_id: peer.id,
        received_at,
        round_trip,
        observations,
        grant_id: peer.grant_id,
    })
}

/// Rejects invalid configured destinations; no DNS, multicast or broadcast probes.
pub(crate) fn validate_endpoint(endpoint: SocketAddr) -> Result<(), String> {
    let private = match endpoint.ip() {
        std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_loopback(),
        std::net::IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    };
    if endpoint.port() == 0 || !private {
        return Err("peer_endpoint_invalid".into());
    }
    Ok(())
}
