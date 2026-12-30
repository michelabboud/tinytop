//! Private identity and trust sidecars. Mutations serialize through a file lock.

use std::{
    fs::{self, File},
    io::{Read, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[cfg(not(windows))]
use std::fs::OpenOptions;

use rcgen::{CertificateParams, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use super::{
    CERTIFICATE_NAME, MAX_FRAME_BYTES, MAX_PEERS, PROTOCOL_VERSION, random_nonce, valid_nonce,
    validate_checks, validate_endpoint,
};

const MAX_STATE_BYTES: usize = 1024 * 1024;
const MAX_CERTIFICATE_BYTES: usize = 8 * 1024;
const MAX_PENDING_OFFERS: usize = 32;
const MAX_CONSUMED_OFFERS: usize = 256;
const MAX_OFFER_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_PAIRING_CLOCK_SKEW_MS: u64 = 60 * 1000;
const CERTIFICATE_LIFETIME_DAYS: i64 = 365;
const CERTIFICATE_CLOCK_SKEW_MINUTES: i64 = 5;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityFile {
    version: u32,
    certificate_der: Vec<u8>,
    private_key_der: Vec<u8>,
}

/// Deliberately has no Debug or Serialize implementation: contains a private key.
pub(crate) struct MeshIdentity {
    certificate_der: Vec<u8>,
    private_key_der: PrivatePkcs8KeyDer<'static>,
    observer_id: String,
}

impl MeshIdentity {
    pub(crate) fn load_or_create(private_dir: &Path) -> Result<Self, String> {
        ensure_directory(private_dir)?;
        let _lock = mutation_lock(private_dir)?;
        let path = private_dir.join("identity.json");
        let data = if path_exists(&path)? {
            #[cfg(unix)]
            recover_identity_publication(&path)?;
            read_private::<IdentityFile>(&path)?
        } else {
            let key = KeyPair::generate().map_err(|_| "identity_generation_failed".to_string())?;
            let mut params = CertificateParams::new(vec![CERTIFICATE_NAME.into()])
                .map_err(|_| "identity_generation_failed".to_string())?;
            let now = time::OffsetDateTime::now_utc();
            params.not_before = now - time::Duration::minutes(CERTIFICATE_CLOCK_SKEW_MINUTES);
            params.not_after = now + time::Duration::days(CERTIFICATE_LIFETIME_DAYS);
            params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
            params.extended_key_usages = vec![
                ExtendedKeyUsagePurpose::ServerAuth,
                ExtendedKeyUsagePurpose::ClientAuth,
            ];
            let cert = params
                .self_signed(&key)
                .map_err(|_| "identity_generation_failed".to_string())?;
            let data = IdentityFile {
                version: PROTOCOL_VERSION,
                certificate_der: cert.der().to_vec(),
                private_key_der: key.serialize_der(),
            };
            // The mutation lock and no-replace publication preserve an existing identity.
            write_private(&path, &data, false)?;
            data
        };
        if data.version != PROTOCOL_VERSION
            || data.certificate_der.len() > MAX_CERTIFICATE_BYTES
            || data.private_key_der.is_empty()
            || data.private_key_der.len() > MAX_CERTIFICATE_BYTES
        {
            return Err("identity_file_invalid".into());
        }
        let observer_id = fingerprint(&data.certificate_der);
        let identity = Self {
            certificate_der: data.certificate_der,
            private_key_der: PrivatePkcs8KeyDer::from(data.private_key_der),
            observer_id,
        };
        // Standard rustls validation checks that the private key matches the certificate.
        rustls::ServerConfig::builder_with_provider(super::crypto_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|_| "tls_configuration_failed".to_string())?
            .with_no_client_auth()
            .with_single_cert(vec![identity.certificate()], identity.private_key())
            .map_err(|_| "identity_key_mismatch".to_string())?;
        Ok(identity)
    }

    pub(crate) fn observer_id(&self) -> &str {
        &self.observer_id
    }
    pub(crate) fn fingerprint(&self) -> String {
        self.observer_id.clone()
    }
    pub(super) fn certificate(&self) -> CertificateDer<'static> {
        self.certificate_der.clone().into()
    }
    pub(super) fn private_key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(self.private_key_der.clone_key())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PairingOffer {
    pub version: u32,
    pub id: String,
    pub observer_id: String,
    pub fingerprint: String,
    pub endpoint: SocketAddr,
    pub allowed_checks: Vec<String>,
    pub created_unix_ms: u64,
    pub expires_unix_ms: u64,
    pub certificate_der: Vec<u8>,
}

impl PairingOffer {
    fn validate(&self, now: u64) -> Result<(), String> {
        if self.version != PROTOCOL_VERSION
            || !valid_nonce(&self.id)
            || self.certificate_der.is_empty()
            || self.certificate_der.len() > MAX_CERTIFICATE_BYTES
            || self.observer_id != fingerprint(&self.certificate_der)
            || self.fingerprint != self.observer_id
            || self.expires_unix_ms <= now
            || self.created_unix_ms > now.saturating_add(MAX_PAIRING_CLOCK_SKEW_MS)
            || self.expires_unix_ms <= self.created_unix_ms
            || self.expires_unix_ms - self.created_unix_ms > super::millis(MAX_OFFER_TTL)
        {
            return Err("pairing_offer_invalid_or_expired".into());
        }
        validate_endpoint(self.endpoint)?;
        validate_checks(&self.allowed_checks)?;
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from(self.certificate_der.clone()))
            .map_err(|_| "pairing_certificate_invalid".to_string())?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Peer {
    pub id: String,
    pub endpoint: SocketAddr,
    pub fingerprint: String,
    /// Our local IDs that this peer may request.
    pub inbound_checks: Vec<String>,
    /// The remote IDs that this peer advertised to us.
    pub outbound_checks: Vec<String>,
    certificate_der: Vec<u8>,
    /// Changes on every pairing, including re-pairing the same identity.
    pub(in crate::packwatch) grant_id: String,
}

impl Peer {
    pub(super) fn certificate(&self) -> CertificateDer<'static> {
        self.certificate_der.clone().into()
    }

    fn validate(&self) -> Result<(), String> {
        if self.certificate_der.is_empty()
            || self.certificate_der.len() > MAX_CERTIFICATE_BYTES
            || self.id != fingerprint(&self.certificate_der)
            || self.fingerprint != self.id
            || !valid_nonce(&self.grant_id)
        {
            return Err("peer_record_invalid".into());
        }
        validate_endpoint(self.endpoint)?;
        validate_checks(&self.inbound_checks)?;
        validate_checks(&self.outbound_checks)?;
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(self.certificate())
            .map_err(|_| "peer_certificate_invalid".to_string())
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrustFile {
    version: u32,
    peers: Vec<Peer>,
    pending: Vec<PairingOffer>,
    consumed: Vec<ConsumedOffer>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsumedOffer {
    id: String,
    expires_unix_ms: u64,
}

#[derive(Clone)]
pub(crate) struct MeshStore {
    private_dir: PathBuf,
}

impl MeshStore {
    pub(crate) fn new(private_dir: PathBuf) -> Self {
        Self { private_dir }
    }

    fn load(&self) -> Result<TrustFile, String> {
        ensure_directory(&self.private_dir)?;
        let path = self.private_dir.join("trust.json");
        if !path_exists(&path)? {
            return Ok(TrustFile {
                version: PROTOCOL_VERSION,
                ..Default::default()
            });
        }
        let file: TrustFile = read_private(&path)?;
        if file.version != PROTOCOL_VERSION
            || file.peers.len() > MAX_PEERS
            || file.pending.len() > MAX_PENDING_OFFERS
            || file.consumed.len() > MAX_CONSUMED_OFFERS
        {
            return Err("trust_file_invalid".into());
        }
        let mut ids = std::collections::BTreeSet::new();
        for peer in &file.peers {
            peer.validate()?;
            if !ids.insert(&peer.id) {
                return Err("duplicate_peer_identity".into());
            }
        }
        Ok(file)
    }

    pub(crate) fn peers(&self) -> Result<Vec<Peer>, String> {
        Ok(self.load()?.peers)
    }

    /// Configuration edits invalidate unconsumed offers before changing targets,
    /// listener addresses or sharing. Existing trusted peer grants stay explicit.
    pub(crate) fn invalidate_offers(&self) -> Result<(), String> {
        let path = self.private_dir.join("trust.json");
        if !path_exists(&path)? {
            return Ok(());
        }
        ensure_directory(&self.private_dir)?;
        let _lock = mutation_lock(&self.private_dir)?;
        let mut file = self.load()?;
        if file.pending.is_empty() {
            return Ok(());
        }
        file.pending.clear();
        write_private(&path, &file, true)
    }

    pub(super) fn peer(&self, peer_id: &str) -> Result<Peer, String> {
        self.peers()?
            .into_iter()
            .find(|peer| peer.id == peer_id)
            .ok_or("peer_not_paired".into())
    }

    pub(super) fn peer_by_certificate(&self, certificate: &[u8]) -> Result<Peer, String> {
        self.peers()?
            .into_iter()
            .find(|peer| peer.certificate_der == certificate)
            .ok_or("peer_not_paired".into())
    }

    pub(super) fn require_current(&self, peer: &Peer) -> Result<(), String> {
        if self.peer(&peer.id)? == *peer {
            Ok(())
        } else {
            Err("peer_grant_changed".into())
        }
    }

    pub(crate) fn create_offer(
        &self,
        identity: &MeshIdentity,
        endpoint: SocketAddr,
        allowed_checks: Vec<String>,
        ttl: Duration,
    ) -> Result<PairingOffer, String> {
        validate_checks(&allowed_checks)?;
        validate_endpoint(endpoint)?;
        if ttl.is_zero() || ttl > MAX_OFFER_TTL {
            return Err("pairing_expiry_invalid".into());
        }
        ensure_directory(&self.private_dir)?;
        let _lock = mutation_lock(&self.private_dir)?;
        let now = unix_ms()?;
        let mut file = self.load()?;
        file.pending.retain(|offer| offer.expires_unix_ms > now);
        file.consumed.retain(|offer| offer.expires_unix_ms > now);
        if file.pending.len() >= MAX_PENDING_OFFERS {
            return Err("too_many_pending_offers".into());
        }
        let offer = PairingOffer {
            version: PROTOCOL_VERSION,
            id: random_nonce()?,
            observer_id: identity.observer_id().into(),
            fingerprint: identity.fingerprint(),
            endpoint,
            allowed_checks,
            created_unix_ms: now,
            expires_unix_ms: now.saturating_add(super::millis(ttl)),
            certificate_der: identity.certificate_der.clone(),
        };
        file.pending.push(offer.clone());
        write_private(&self.private_dir.join("trust.json"), &file, true)?;
        Ok(offer)
    }

    /// Both operators must do this independently. Offers alone grant no network access.
    pub(crate) fn pair(
        &self,
        identity: &MeshIdentity,
        local_offer_id: &str,
        remote_json: &str,
        confirmed_fingerprint: &str,
    ) -> Result<Peer, String> {
        if remote_json.len() > MAX_FRAME_BYTES {
            return Err("pairing_offer_too_large".into());
        }
        let remote: PairingOffer =
            serde_json::from_str(remote_json).map_err(|_| "pairing_json_invalid".to_string())?;
        let now = unix_ms()?;
        remote.validate(now)?;
        if confirmed_fingerprint != remote.fingerprint {
            return Err("pairing_fingerprint_mismatch".into());
        }
        if remote.observer_id == identity.observer_id() {
            return Err("cannot_pair_self".into());
        }
        ensure_directory(&self.private_dir)?;
        let _lock = mutation_lock(&self.private_dir)?;
        let mut file = self.load()?;
        file.consumed.retain(|offer| offer.expires_unix_ms > now);
        if file.peers.len() >= MAX_PEERS {
            return Err("peer_limit_reached".into());
        }
        if file.peers.iter().any(|peer| peer.id == remote.observer_id) {
            return Err("peer_already_paired_revoke_first".into());
        }
        if file.consumed.iter().any(|offer| offer.id == remote.id) {
            return Err("pairing_offer_already_used".into());
        }
        let index = file
            .pending
            .iter()
            .position(|offer| offer.id == local_offer_id)
            .ok_or("local_pairing_offer_missing_or_used")?;
        let local = &file.pending[index];
        local.validate(now)?;
        if local.observer_id != identity.observer_id() {
            return Err("local_pairing_identity_changed".into());
        }
        if file.consumed.len() >= MAX_CONSUMED_OFFERS {
            return Err("pairing_receipt_limit_reached".into());
        }
        let peer = Peer {
            id: remote.observer_id,
            endpoint: remote.endpoint,
            fingerprint: remote.fingerprint,
            inbound_checks: local.allowed_checks.clone(),
            outbound_checks: remote.allowed_checks,
            certificate_der: remote.certificate_der,
            grant_id: random_nonce()?,
        };
        file.pending.remove(index);
        file.consumed.push(ConsumedOffer {
            id: remote.id,
            expires_unix_ms: remote.expires_unix_ms,
        });
        file.peers.push(peer.clone());
        write_private(&self.private_dir.join("trust.json"), &file, true)?;
        Ok(peer)
    }

    pub(crate) fn revoke(&self, peer_id: &str) -> Result<bool, String> {
        ensure_directory(&self.private_dir)?;
        let _lock = mutation_lock(&self.private_dir)?;
        let mut file = self.load()?;
        let count = file.peers.len();
        file.peers.retain(|peer| peer.id != peer_id);
        if count == file.peers.len() {
            return Ok(false);
        }
        write_private(&self.private_dir.join("trust.json"), &file, true)?;
        Ok(true)
    }
}

fn fingerprint(certificate: &[u8]) -> String {
    Sha256::digest(certificate)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn unix_ms() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(super::millis)
        .map_err(|_| "system_clock_before_epoch".into())
}

fn path_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(error)),
    }
}

fn io_error(error: std::io::Error) -> String {
    format!("private_mesh_state_io: {error}")
}

fn ensure_directory(directory: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory).map_err(io_error)?;
    let metadata = fs::symlink_metadata(directory).map_err(io_error)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("mesh_directory_not_regular".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err("mesh_directory_not_private".into());
        }
        // A freshly created owner-only file identifies the effective process
        // owner without an unsafe platform call or another dependency. This
        // also refuses a foreign directory when a privileged service can read it.
        let probe = directory.join(format!(".mesh-owner-{}.tmp", random_nonce()?));
        let file = private_create(&probe)?;
        let owner = file.metadata().map_err(io_error).map(|value| value.uid());
        drop(file);
        fs::remove_file(&probe).map_err(io_error)?;
        if owner? != metadata.uid() {
            return Err("mesh_directory_owner_mismatch".into());
        }
    }
    Ok(())
}

fn private_create(path: &Path) -> Result<File, String> {
    #[cfg(windows)]
    let result = tinytop_link::windows_private::create(path);
    #[cfg(not(windows))]
    let result = {
        let mut options = OpenOptions::new();
        options.write(true).read(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)
    };
    result.map_err(io_error)
}

fn private_open(path: &Path) -> Result<File, String> {
    let metadata = fs::symlink_metadata(path).map_err(io_error)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("mesh_file_not_regular".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let directory =
            fs::symlink_metadata(path.parent().ok_or("mesh_parent_missing")?).map_err(io_error)?;
        if metadata.permissions().mode() & 0o077 != 0
            || metadata.uid() != directory.uid()
            || metadata.nlink() != 1
        {
            return Err("mesh_file_not_private".into());
        }
    }
    #[cfg(windows)]
    let file = tinytop_link::windows_private::read(path).map_err(io_error)?;
    #[cfg(not(windows))]
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(io_error)?;
    // Verify the opened inode is the one inspected, before reading any secrets.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata().map_err(io_error)?;
        if opened.dev() != metadata.dev() || opened.ino() != metadata.ino() {
            return Err("mesh_file_changed_during_open".into());
        }
    }
    Ok(file)
}

#[cfg(unix)]
fn recover_identity_publication(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let metadata = fs::symlink_metadata(path).map_err(io_error)?;
    let directory = path.parent().ok_or("mesh_parent_missing")?;
    let owner = fs::symlink_metadata(directory).map_err(io_error)?.uid();
    // Initial publication creates exactly two names in this private directory.
    // Preserve all other states for private_open's strict validation; in
    // particular, never accept or remove an unknown or external hard link.
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.nlink() != 2
        || metadata.permissions().mode() & 0o077 != 0
        || metadata.uid() != owner
    {
        return Ok(());
    }
    for entry in fs::read_dir(directory).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let name = entry.file_name();
        let is_temporary = name
            .to_str()
            .and_then(|name| name.strip_prefix(".mesh-"))
            .and_then(|name| name.strip_suffix(".tmp"))
            .is_some_and(valid_nonce);
        if !is_temporary {
            continue;
        }
        let temporary = entry.path();
        let alias = fs::symlink_metadata(&temporary).map_err(io_error)?;
        if alias.is_file()
            && !alias.file_type().is_symlink()
            && alias.dev() == metadata.dev()
            && alias.ino() == metadata.ino()
            && alias.nlink() == 2
        {
            // The mutation lock excludes another publisher. Removing only the
            // proven temporary alias preserves every byte of the identity and
            // restores the single-link invariant before any secret is read.
            fs::remove_file(temporary).map_err(io_error)?;
            File::open(directory)
                .map_err(io_error)?
                .sync_all()
                .map_err(io_error)?;
            return Ok(());
        }
    }
    Ok(())
}

fn mutation_lock(directory: &Path) -> Result<File, String> {
    let path = directory.join(".mesh.lock");
    let file = if path_exists(&path)? {
        private_open(&path)?
    } else {
        // If another process creates it concurrently, safely open its complete file.
        match private_create(&path) {
            Ok(file) => file,
            Err(_error) if path_exists(&path)? => private_open(&path)?,
            Err(error) => return Err(error),
        }
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata().map_err(io_error)?.uid()
            != fs::metadata(directory).map_err(io_error)?.uid()
        {
            return Err("mesh_directory_owner_mismatch".into());
        }
    }
    file.try_lock()
        .map_err(|_| "mesh_state_busy_retry".to_string())?;
    Ok(file)
}

pub(in crate::packwatch) fn read_private<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let file = private_open(path)?;
    let mut bytes = Vec::new();
    file.take((MAX_STATE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() > MAX_STATE_BYTES {
        return Err("mesh_state_too_large".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "mesh_state_json_invalid".into())
}

pub(in crate::packwatch) fn write_private<T: Serialize>(
    path: &Path,
    value: &T,
    replace: bool,
) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|_| "mesh_state_encoding_failed".to_string())?;
    if bytes.len() > MAX_STATE_BYTES {
        return Err("mesh_state_too_large".into());
    }
    if path_exists(path)? {
        if !replace {
            return Err("mesh_identity_already_exists".into());
        }
        // Refuse links, public state and unexpected owners before replacement.
        drop(private_open(path)?);
    }
    let temporary = path.with_file_name(format!(".mesh-{}.tmp", random_nonce()?));
    let mut file = private_create(&temporary)?;
    let result = (|| {
        file.write_all(&bytes).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        drop(file);
        if replace {
            fs::rename(&temporary, path).map_err(io_error)?;
        } else {
            fs::hard_link(&temporary, path).map_err(io_error)?;
        }
        #[cfg(unix)]
        File::open(path.parent().ok_or("mesh_parent_missing")?)
            .map_err(io_error)?
            .sync_all()
            .map_err(io_error)?;
        Ok(())
    })();
    // Only this run's disposable temporary is removed. The published sidecar is preserved.
    match fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(io_error(error)),
    }
    #[cfg(unix)]
    if result.is_ok() {
        File::open(path.parent().ok_or("mesh_parent_missing")?)
            .map_err(io_error)?
            .sync_all()
            .map_err(io_error)?;
    }
    result
}
