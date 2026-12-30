use super::*;
use std::{fs, path::PathBuf};
use tempfile::TempDir;

struct Node {
    _directory: TempDir,
    identity: Arc<MeshIdentity>,
    store: MeshStore,
}

impl Node {
    fn new() -> Self {
        let mut builder = tempfile::Builder::new();
        builder.prefix("tinytop-mesh-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let directory = builder.tempdir().unwrap();
        let identity = Arc::new(MeshIdentity::load_or_create(directory.path()).unwrap());
        let store = MeshStore::new(directory.path().to_path_buf());
        Self {
            _directory: directory,
            identity,
            store,
        }
    }

    fn path(&self) -> PathBuf {
        self._directory.path().to_path_buf()
    }

    fn offer(&self, endpoint: SocketAddr, checks: &[&str]) -> PairingOffer {
        self.store
            .create_offer(
                &self.identity,
                endpoint,
                checks.iter().map(|id| (*id).into()).collect(),
                Duration::from_secs(60),
            )
            .unwrap()
    }
}

fn pair_nodes(a: &Node, b: &Node, a_endpoint: SocketAddr, b_endpoint: SocketAddr) -> (Peer, Peer) {
    let a_offer = a.offer(a_endpoint, &["local-a"]);
    let b_offer = b.offer(b_endpoint, &["local-b"]);
    let a_peer = a
        .store
        .pair(
            &a.identity,
            &a_offer.id,
            &serde_json::to_string(&b_offer).unwrap(),
            &b_offer.fingerprint,
        )
        .unwrap();
    let b_peer = b
        .store
        .pair(
            &b.identity,
            &b_offer.id,
            &serde_json::to_string(&a_offer).unwrap(),
            &a_offer.fingerprint,
        )
        .unwrap();
    (a_peer, b_peer)
}

fn request(a: &Node, checks: &[&str]) -> Request {
    Request {
        version: PROTOCOL_VERSION,
        request_id: "a".repeat(64),
        observer_id: a.identity.observer_id().into(),
        check_ids: checks.iter().map(|id| (*id).into()).collect(),
    }
}

fn observation(check_id: &str, sequence: u64) -> LocalObservation {
    LocalObservation {
        check_id: check_id.into(),
        sequence,
        config_revision: 2,
        observed_at: Instant::now(),
        observed_unix_ms: 1000,
        duration_ms: 4,
        state: ObservationState::Healthy,
        reason_code: "ready".into(),
    }
}

fn batch(a: &Node, b: &Node, peer: &Peer, boot: &str, sequence: u64) -> PeerBatch {
    let result = PeerObservation {
        observer_id: b.identity.observer_id().into(),
        boot_id: boot.into(),
        check_id: "local-b".into(),
        sequence,
        config_revision: 2,
        observed_unix_ms: 1000,
        duration_ms: 4,
        state: ObservationState::Healthy,
        reason_code: "ready".into(),
        age_ms: 0,
    };
    assert_eq!(peer.id, b.identity.observer_id());
    assert_ne!(a.identity.observer_id(), b.identity.observer_id());
    PeerBatch {
        peer_id: peer.id.clone(),
        received_at: Instant::now(),
        round_trip: Duration::ZERO,
        observations: vec![result],
        grant_id: peer.grant_id.clone(),
    }
}

#[test]
fn identity_survives_reload_and_preserves_other_files() {
    let node = Node::new();
    fs::write(node.path().join("existing-data"), b"preserve me").unwrap();
    let identity = MeshIdentity::load_or_create(&node.path()).unwrap();
    assert_eq!(identity.observer_id(), node.identity.observer_id());
    assert_eq!(
        fs::read(node.path().join("existing-data")).unwrap(),
        b"preserve me"
    );
    assert!(node.path().join("identity.json").is_file());
}

#[cfg(unix)]
#[test]
fn identity_recovers_an_interrupted_initial_publication() {
    use std::os::unix::fs::MetadataExt;

    let node = Node::new();
    let path = node.path().join("identity.json");
    let original = fs::read(&path).unwrap();
    let temporary = node
        .path()
        .join(format!(".mesh-{}.tmp", random_nonce().unwrap()));
    let unrelated = node
        .path()
        .join(format!(".mesh-{}.tmp", random_nonce().unwrap()));
    fs::write(&unrelated, b"preserve unrelated temporary").unwrap();
    // A crash between the no-replace hard link and temporary unlink leaves
    // these two names for the same fully written and synced identity.
    fs::hard_link(&path, &temporary).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().nlink(), 2);

    let identity = MeshIdentity::load_or_create(&node.path()).unwrap();

    assert_eq!(identity.observer_id(), node.identity.observer_id());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::metadata(&path).unwrap().nlink(), 1);
    assert!(!temporary.exists());
    assert_eq!(
        fs::read(unrelated).unwrap(),
        b"preserve unrelated temporary"
    );
    assert_eq!(
        MeshIdentity::load_or_create(&node.path())
            .unwrap()
            .observer_id(),
        node.identity.observer_id()
    );
}

#[cfg(unix)]
#[test]
fn identity_recovery_preserves_unrecognized_and_external_hard_links() {
    let external = tempfile::tempdir().unwrap();
    for name in ["identity-copy", ".mesh-not-a-nonce.tmp"] {
        let node = Node::new();
        let path = node.path().join("identity.json");
        let original = fs::read(&path).unwrap();
        let alias = node.path().join(name);
        fs::hard_link(&path, &alias).unwrap();

        assert!(MeshIdentity::load_or_create(&node.path()).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(alias).unwrap(), original);
    }

    let node = Node::new();
    let path = node.path().join("identity.json");
    let original = fs::read(&path).unwrap();
    let alias = external
        .path()
        .join(format!(".mesh-{}.tmp", random_nonce().unwrap()));
    fs::hard_link(&path, &alias).unwrap();

    assert!(MeshIdentity::load_or_create(&node.path()).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read(alias).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn identity_recovery_rejects_additional_or_public_links() {
    use std::os::unix::fs::PermissionsExt;

    let node = Node::new();
    let path = node.path().join("identity.json");
    let temporary = node
        .path()
        .join(format!(".mesh-{}.tmp", random_nonce().unwrap()));
    let extra = node.path().join("identity-copy");
    fs::hard_link(&path, &temporary).unwrap();
    fs::hard_link(&path, &extra).unwrap();

    assert!(MeshIdentity::load_or_create(&node.path()).is_err());
    assert!(temporary.exists());
    assert!(extra.exists());

    let node = Node::new();
    let path = node.path().join("identity.json");
    let temporary = node
        .path()
        .join(format!(".mesh-{}.tmp", random_nonce().unwrap()));
    fs::hard_link(&path, &temporary).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

    assert!(MeshIdentity::load_or_create(&node.path()).is_err());
    assert!(temporary.exists());
}

#[test]
fn pairing_is_explicit_scoped_and_one_use() {
    let (a, b) = (Node::new(), Node::new());
    let local = a.offer("127.0.0.1:4290".parse().unwrap(), &["private-check"]);
    let remote = b.offer("127.0.0.1:4291".parse().unwrap(), &["public-check"]);
    let json = serde_json::to_string(&remote).unwrap();
    assert!(
        a.store
            .pair(&a.identity, &local.id, &json, &"0".repeat(64))
            .is_err()
    );
    assert!(a.store.peers().unwrap().is_empty());
    let peer = a
        .store
        .pair(&a.identity, &local.id, &json, &remote.fingerprint)
        .unwrap();
    assert_eq!(peer.inbound_checks, ["private-check"]);
    assert_eq!(peer.outbound_checks, ["public-check"]);
    assert!(a.store.revoke(&peer.id).unwrap());
    assert!(!a.store.revoke(&peer.id).unwrap());
    assert!(
        a.store
            .pair(&a.identity, &local.id, &json, &remote.fingerprint)
            .is_err()
    );
    let fresh_local = a.offer("127.0.0.1:4290".parse().unwrap(), &[]);
    assert!(
        a.store
            .pair(&a.identity, &fresh_local.id, &json, &remote.fingerprint)
            .is_err()
    );
}

#[test]
fn stale_altered_self_and_oversized_pairing_offers_fail() {
    let (a, b) = (Node::new(), Node::new());
    let local = a.offer("127.0.0.1:4290".parse().unwrap(), &[]);
    let remote = b.offer("127.0.0.1:4291".parse().unwrap(), &[]);
    let mut expired = remote.clone();
    expired.expires_unix_ms = 1;
    assert!(
        a.store
            .pair(
                &a.identity,
                &local.id,
                &serde_json::to_string(&expired).unwrap(),
                &remote.fingerprint
            )
            .is_err()
    );
    let mut altered = remote.clone();
    altered.certificate_der.push(0);
    assert!(
        a.store
            .pair(
                &a.identity,
                &local.id,
                &serde_json::to_string(&altered).unwrap(),
                &remote.fingerprint
            )
            .is_err()
    );
    assert!(
        a.store
            .pair(
                &a.identity,
                &local.id,
                &serde_json::to_string(&local).unwrap(),
                &local.fingerprint
            )
            .is_err()
    );
    assert!(
        a.store
            .pair(
                &a.identity,
                &local.id,
                &" ".repeat(MAX_FRAME_BYTES + 1),
                &remote.fingerprint
            )
            .is_err()
    );
}

#[test]
fn changing_config_invalidates_pending_offers() {
    let (a, b) = (Node::new(), Node::new());
    a.store.invalidate_offers().unwrap();
    assert!(!a.path().join("trust.json").exists());
    let local = a.offer("127.0.0.1:4290".parse().unwrap(), &["old-target"]);
    let remote = b.offer("127.0.0.1:4291".parse().unwrap(), &[]);
    a.store.invalidate_offers().unwrap();
    assert!(
        a.store
            .pair(
                &a.identity,
                &local.id,
                &serde_json::to_string(&remote).unwrap(),
                &remote.fingerprint
            )
            .is_err()
    );
}

#[test]
fn public_wildcard_multicast_and_zero_port_endpoints_fail() {
    for address in [
        "0.0.0.0:4290",
        "8.8.8.8:4290",
        "224.0.0.1:4290",
        "127.0.0.1:0",
        "[::]:4290",
        "[2001:4860:4860::8888]:4290",
        "[::ffff:8.8.8.8]:4290",
    ] {
        assert!(
            validate_endpoint(address.parse().unwrap()).is_err(),
            "{address}"
        );
    }
    for address in [
        "10.1.2.3:4290",
        "192.168.1.10:4290",
        "172.16.3.1:4290",
        "127.0.0.1:4290",
        "[::1]:4290",
        "[fd00::1]:4290",
    ] {
        validate_endpoint(address.parse().unwrap()).unwrap();
    }
}

#[test]
fn scope_nonce_identity_and_protocol_bind_requests() {
    let (a, b) = (Node::new(), Node::new());
    let (_, b_peer) = pair_nodes(
        &a,
        &b,
        "127.0.0.1:4290".parse().unwrap(),
        "127.0.0.1:4291".parse().unwrap(),
    );
    assert!(response_for(&b.identity, &b_peer, &request(&a, &["secret"]), None).is_err());
    let mut wrong = request(&a, &["local-b"]);
    wrong.version = 2;
    assert!(response_for(&b.identity, &b_peer, &wrong, None).is_err());
    wrong.version = 1;
    wrong.request_id = "old".into();
    assert!(response_for(&b.identity, &b_peer, &wrong, None).is_err());
    wrong.request_id = "a".repeat(64);
    wrong.observer_id = b.identity.observer_id().into();
    assert!(response_for(&b.identity, &b_peer, &wrong, None).is_err());
}

#[test]
fn missing_check_is_unknown_and_cached_age_cannot_be_laundered() {
    let (a, b) = (Node::new(), Node::new());
    let (a_peer, b_peer) = pair_nodes(
        &a,
        &b,
        "127.0.0.1:4290".parse().unwrap(),
        "127.0.0.1:4291".parse().unwrap(),
    );
    let request = request(&a, &["local-b"]);
    let response = response_for(&b.identity, &b_peer, &request, None).unwrap();
    assert_eq!(response.observations[0].state, ObservationState::Unknown);
    assert_eq!(response.observations[0].reason_code, "check_not_ready");
    let mut check = observation("local-b", 9);
    check.observed_at -= Duration::from_secs(20);
    let snapshot = LocalSnapshot {
        boot_id: "boot-b".into(),
        observations: vec![check],
    };
    let response = response_for(&b.identity, &b_peer, &request, Some(snapshot)).unwrap();
    let results = validate_response(
        &a_peer,
        &request,
        response,
        Duration::from_millis(300),
        Duration::from_secs(15),
    )
    .unwrap();
    assert_eq!(results[0].state, ObservationState::Stale);
    assert!(results[0].age_ms >= 20_300);
}

#[test]
fn replayed_response_and_duplicate_observations_fail() {
    let (a, b) = (Node::new(), Node::new());
    let (a_peer, b_peer) = pair_nodes(
        &a,
        &b,
        "127.0.0.1:4290".parse().unwrap(),
        "127.0.0.1:4291".parse().unwrap(),
    );
    let request = request(&a, &["local-b"]);
    let mut response = response_for(&b.identity, &b_peer, &request, None).unwrap();
    response.request_id = "b".repeat(64);
    assert!(
        validate_response(
            &a_peer,
            &request,
            response,
            Duration::ZERO,
            Duration::from_secs(15)
        )
        .is_err()
    );
    let mut response = response_for(&b.identity, &b_peer, &request, None).unwrap();
    response.observations.push(response.observations[0].clone());
    assert!(
        validate_response(
            &a_peer,
            &request,
            response,
            Duration::ZERO,
            Duration::from_secs(15)
        )
        .is_err()
    );
}

#[test]
fn cursors_deduplicate_order_revisions_boots_and_receipt_age() {
    let (a, b) = (Node::new(), Node::new());
    let (a_peer, _) = pair_nodes(
        &a,
        &b,
        "127.0.0.1:4290".parse().unwrap(),
        "127.0.0.1:4291".parse().unwrap(),
    );
    let mut cursor = ObservationCursor::default();
    let freshness = Duration::from_secs(15);
    let original = batch(&a, &b, &a_peer, "boot-1", 10);
    assert_eq!(
        cursor.accept(&a.store, &original, freshness).unwrap().len(),
        1
    );
    assert!(
        cursor
            .accept(&a.store, &original, freshness)
            .unwrap()
            .is_empty()
    );
    let old_sequence = batch(&a, &b, &a_peer, "boot-1", 9);
    assert!(
        cursor
            .accept(&a.store, &old_sequence, freshness)
            .unwrap()
            .is_empty()
    );
    let mut old_revision = batch(&a, &b, &a_peer, "boot-2", 11);
    old_revision.observations[0].config_revision = 1;
    assert!(
        cursor
            .accept(&a.store, &old_revision, freshness)
            .unwrap()
            .is_empty()
    );
    let new_boot = batch(&a, &b, &a_peer, "boot-2", 1);
    assert_eq!(
        cursor.accept(&a.store, &new_boot, freshness).unwrap().len(),
        1
    );
    let delayed_old_boot = batch(&a, &b, &a_peer, "boot-1", 100);
    assert!(
        cursor
            .accept(&a.store, &delayed_old_boot, freshness)
            .unwrap()
            .is_empty()
    );
    let mut delayed_receipt = batch(&a, &b, &a_peer, "boot-2", 2);
    delayed_receipt.received_at -= Duration::from_secs(20);
    assert!(
        cursor
            .accept(&a.store, &delayed_receipt, freshness)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn revocation_and_repair_invalidate_old_batches_and_reset_cursors() {
    let (a, b) = (Node::new(), Node::new());
    let (old_peer, _) = pair_nodes(
        &a,
        &b,
        "127.0.0.1:4290".parse().unwrap(),
        "127.0.0.1:4291".parse().unwrap(),
    );
    let old_batch = batch(&a, &b, &old_peer, "boot-1", 20);
    let mut cursor = ObservationCursor::default();
    let freshness = Duration::from_secs(15);
    assert_eq!(
        cursor
            .accept(&a.store, &old_batch, freshness)
            .unwrap()
            .len(),
        1
    );
    a.store.revoke(&old_peer.id).unwrap();
    assert!(cursor.accept(&a.store, &old_batch, freshness).is_err());
    let local = a.offer("127.0.0.1:4290".parse().unwrap(), &[]);
    let remote = b.offer("127.0.0.1:4291".parse().unwrap(), &["local-b"]);
    let new_peer = a
        .store
        .pair(
            &a.identity,
            &local.id,
            &serde_json::to_string(&remote).unwrap(),
            &remote.fingerprint,
        )
        .unwrap();
    assert!(cursor.accept(&a.store, &old_batch, freshness).is_err());
    let fresh = batch(&a, &b, &new_peer, "boot-1", 1);
    assert_eq!(cursor.accept(&a.store, &fresh, freshness).unwrap().len(), 1);
}

#[test]
fn traffic_budget_counts_both_directions_and_limits_request_rate() {
    let now = Instant::now();
    let mut budget = PeerBudget::new(now);
    assert!(budget.begin_request(now, 100));
    assert!(!budget.begin_request(now, 100));
    assert!(budget.charge(now, 4000));
    assert!(!budget.charge(now, 2000));
    assert!(budget.begin_request(now + Duration::from_secs(1), 2000));
}

#[cfg(unix)]
#[test]
fn private_state_rejects_public_files_and_symlinks() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let a = Node::new();
    let path = a.path().join("identity.json");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(MeshIdentity::load_or_create(&a.path()).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let b = Node::new();
    symlink(b.path().join("identity.json"), a.path().join("trust.json")).unwrap();
    assert!(a.store.peers().is_err());
    assert!(MeshIdentity::load_or_create(&b.path()).is_ok());
}

#[tokio::test]
async fn oversized_frame_is_rejected_before_body_allocation() {
    let (mut sender, mut receiver) = tokio::io::duplex(32);
    sender
        .write_u32((MAX_FRAME_BYTES + 1) as u32)
        .await
        .unwrap();
    let error = read_frame::<Request>(&mut receiver).await.unwrap_err();
    assert_eq!(error, "frame_size_invalid");
}

#[tokio::test]
async fn mutual_tls_loopback_exchanges_only_authorized_local_checks() {
    let (a, b) = (Node::new(), Node::new());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (a_peer, _) = pair_nodes(&a, &b, "127.0.0.1:4290".parse().unwrap(), address);
    let snapshot = LocalSnapshot {
        boot_id: "server-boot".into(),
        observations: vec![observation("local-b", 4), observation("secret", 5)],
    };
    let (_snapshots, snapshot_receiver) = watch::channel(Some(snapshot));
    let (stop, stop_receiver) = watch::channel(false);
    let server = tokio::spawn(serve(
        listener,
        b.identity.clone(),
        b.store.clone(),
        snapshot_receiver,
        stop_receiver,
    ));
    let batch = fetch(
        &a.identity,
        &a.store,
        &a_peer.id,
        &["local-b".into()],
        Duration::from_secs(15),
    )
    .await
    .unwrap();
    assert_eq!(batch.observations.len(), 1);
    assert_eq!(batch.observations[0].check_id, "local-b");
    assert_eq!(batch.observations[0].state, ObservationState::Healthy);
    assert_eq!(batch.observations[0].sequence, 4);
    assert!(
        fetch(
            &a.identity,
            &a.store,
            &a_peer.id,
            &["secret".into()],
            Duration::from_secs(15)
        )
        .await
        .is_err()
    );
    b.store.revoke(a.identity.observer_id()).unwrap();
    assert!(
        fetch(
            &a.identity,
            &a.store,
            &a_peer.id,
            &["local-b".into()],
            Duration::from_secs(15)
        )
        .await
        .is_err()
    );
    stop.send(true).unwrap();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_wrong_server_certificate_cannot_impersonate_a_paired_peer() {
    let (a, b, c) = (Node::new(), Node::new(), Node::new());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (a_peer, _) = pair_nodes(&a, &b, "127.0.0.1:4290".parse().unwrap(), address);
    // C legitimately knows A, but A's endpoint is pinned to B's different certificate.
    let local = c.offer(address, &["local-b"]);
    let remote = a.offer("127.0.0.1:4290".parse().unwrap(), &[]);
    c.store
        .pair(
            &c.identity,
            &local.id,
            &serde_json::to_string(&remote).unwrap(),
            &remote.fingerprint,
        )
        .unwrap();
    let (_snapshot_sender, snapshots) = watch::channel(None);
    let (stop, stop_receiver) = watch::channel(false);
    let server = tokio::spawn(serve(
        listener,
        c.identity.clone(),
        c.store.clone(),
        snapshots,
        stop_receiver,
    ));
    assert!(
        fetch(
            &a.identity,
            &a.store,
            &a_peer.id,
            &["local-b".into()],
            Duration::from_secs(15)
        )
        .await
        .is_err()
    );
    stop.send(true).unwrap();
    server.await.unwrap().unwrap();
}

#[cfg(unix)]
#[test]
fn broken_symlinks_are_preserved_and_never_treated_as_missing_state() {
    use std::os::unix::fs::symlink;
    let node = Node::new();
    let link = node.path().join("trust.json");
    symlink(node.path().join("missing-state"), &link).unwrap();
    assert!(node.store.peers().is_err());
    assert!(node.store.invalidate_offers().is_err());
    assert!(
        node.store
            .create_offer(
                &node.identity,
                "127.0.0.1:4290".parse().unwrap(),
                vec![],
                Duration::from_secs(60)
            )
            .is_err()
    );
    assert!(fs::symlink_metadata(link).unwrap().file_type().is_symlink());
}

#[tokio::test]
async fn unpaired_client_certificate_is_rejected_even_if_client_trusts_server() {
    let (a, b, c) = (Node::new(), Node::new(), Node::new());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    pair_nodes(&a, &b, "127.0.0.1:4290".parse().unwrap(), address);
    // One-sided import lets C authenticate B; it never grants C access at B.
    let local = c.offer("127.0.0.1:4292".parse().unwrap(), &[]);
    let remote = b.offer(address, &["local-b"]);
    let c_peer = c
        .store
        .pair(
            &c.identity,
            &local.id,
            &serde_json::to_string(&remote).unwrap(),
            &remote.fingerprint,
        )
        .unwrap();
    let (_snapshot_sender, snapshots) = watch::channel(None);
    let (stop, stop_receiver) = watch::channel(false);
    let server = tokio::spawn(serve(
        listener,
        b.identity.clone(),
        b.store.clone(),
        snapshots,
        stop_receiver,
    ));
    assert!(
        fetch(
            &c.identity,
            &c.store,
            &c_peer.id,
            &["local-b".into()],
            Duration::from_secs(15)
        )
        .await
        .is_err()
    );
    stop.send(true).unwrap();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn peer_certificate_clock_skew_fails_closed_and_fresh_session_recovers() {
    use rustls::{CertificateError, Error, pki_types::UnixTime, time_provider::TimeProvider};

    // Change only the verifier's wall clock. Host time and Tokio deadlines stay real.
    #[derive(Debug)]
    struct At(UnixTime);
    impl TimeProvider for At {
        fn current_time(&self) -> Option<UnixTime> {
            Some(self.0)
        }
    }

    let a = Node::new();
    let b = Node::new();
    let (peer_b, peer_a) = pair_nodes(
        &a,
        &b,
        "127.0.0.1:4290".parse().unwrap(),
        "127.0.0.1:4291".parse().unwrap(),
    );
    let now = UnixTime::now().as_secs();
    let day = Duration::from_hours(24).as_secs();
    // Exercise each side independently, then require a successful new handshake.
    for skew_client in [true, false] {
        for seconds in [now - day, now + 366 * day, now] {
            let mut client = client_config(&a.identity, &peer_b).unwrap();
            let mut server = server_config(&b.identity, std::slice::from_ref(&peer_a)).unwrap();
            let clock = Arc::new(At(UnixTime::since_unix_epoch(Duration::from_secs(seconds))));
            if skew_client {
                client.time_provider = clock;
            } else {
                server.time_provider = clock;
            }
            let (left, right) = tokio::io::duplex(MAX_FRAME_BYTES);
            let name = ServerName::try_from(CERTIFICATE_NAME).unwrap();
            let connector = TlsConnector::from(Arc::new(client));
            let acceptor = TlsAcceptor::from(Arc::new(server));
            let (connected, accepted) = tokio::time::timeout(REQUEST_TIMEOUT, async {
                tokio::join!(connector.connect(name, left), acceptor.accept(right))
            })
            .await
            .expect("clock test handshake stalled");
            if seconds == now {
                connected.unwrap();
                accepted.unwrap();
                continue;
            }
            let failure = if skew_client {
                connected.err()
            } else {
                accepted.err()
            }
            .expect("out-of-window certificate accepted");
            let reason = failure.get_ref().and_then(|e| e.downcast_ref::<Error>());
            if seconds < now {
                assert!(matches!(
                    reason,
                    Some(Error::InvalidCertificate(
                        CertificateError::NotValidYetContext { .. }
                    ))
                ));
            } else {
                assert!(matches!(
                    reason,
                    Some(Error::InvalidCertificate(
                        CertificateError::ExpiredContext { .. }
                    ))
                ));
            }
        }
    }
}
