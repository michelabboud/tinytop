//! One request at a time to one hub.

use std::{fmt, io::Write, net::SocketAddr, time::Duration};

use flate2::{Compression, write::GzEncoder};
use reqwest::{
    Certificate, Client, ClientBuilder, StatusCode,
    header::{CONTENT_ENCODING, CONTENT_TYPE, RETRY_AFTER},
    redirect::Policy,
};
use serde::{Serialize, de::DeserializeOwned};

use crate::{
    Batch, BatchReply, ErrorReply, IdentityReply, JoinLine, JoinReply, JoinRequest, PATH_BATCH,
    PATH_IDENTITY, PATH_JOIN, PINNED_HUB_NAME, PROTOCOL_VERSION, Trust, error_code, fitting,
    from_hex, is_deceptive,
    limits::{MAX_BODY_BYTES, MAX_TEXT_BYTES},
    sha256,
    state::{LinkState, protocol_floor},
    to_hex,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// A reply is a few hundred bytes. More than this is not a hub.
const MAX_REPLY_BYTES: usize = 64 * 1024;
const MAX_MESSAGE_CHARS: usize = 200;
const SALT_BYTES: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// No connection, or it broke. Trying again makes sense.
    Unreachable(String),
    /// The hub, or a proxy in front of it, was reached but did not finish this
    /// request. A smaller one may work.
    TooSlow(String),
    /// Something answered, but it is not the hub this machine trusts.
    NotTrusted(String),
    /// The hub answered with an error code from [`crate::error_code`].
    Refused { code: String, message: String },
    /// The hub asks to slow down.
    TooMany { retry_after: Option<Duration> },
    /// The answer makes no sense.
    BadReply(String),
    /// A problem on this machine.
    Local(String),
}

impl fmt::Display for LinkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(reason) => write!(formatter, "the hub can't be reached: {reason}"),
            Self::TooSlow(reason) => {
                write!(formatter, "the hub did not finish the request: {reason}")
            }
            Self::NotTrusted(reason) => write!(
                formatter,
                "the server at this address is not your hub, so nothing was sent: {reason}"
            ),
            Self::Refused { message, .. } => write!(formatter, "the hub refused: {message}"),
            Self::TooMany { .. } => formatter.write_str("the hub asks to slow down"),
            Self::BadReply(reason) => {
                write!(formatter, "the hub's answer can't be read: {reason}")
            }
            Self::Local(reason) => formatter.write_str(reason),
        }
    }
}

impl std::error::Error for LinkError {}

/// Text from the other side, made safe to print.
fn printable(text: &str) -> String {
    text.chars()
        .map(|character| {
            if is_deceptive(character) {
                ' '
            } else {
                character
            }
        })
        .take(MAX_MESSAGE_CHARS)
        .collect()
}

fn from_reqwest(error: &reqwest::Error) -> LinkError {
    // The innermost cause says what happened. The outer ones repeat the address.
    let mut cause: &dyn std::error::Error = error;
    while let Some(next) = cause.source() {
        cause = next;
    }
    let reason = printable(&cause.to_string());
    if error.is_timeout() && error.is_connect() {
        LinkError::Unreachable("no answer in time".to_string())
    } else if error.is_timeout() {
        LinkError::TooSlow("no answer in time".to_string())
    } else if reason.contains("certificate") {
        LinkError::NotTrusted(reason)
    } else {
        LinkError::Unreachable(reason)
    }
}

fn base_builder(agent_version: &str) -> ClientBuilder {
    Client::builder()
        .user_agent(format!("tinytop/{agent_version}"))
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .https_only(true)
        // The token must never follow a redirect to another server.
        .redirect(Policy::none())
}

async fn resolve(host: &str, port: u16) -> Result<Vec<SocketAddr>, LinkError> {
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| LinkError::Unreachable(format!("the name {host} has no address")))?
        .collect();
    if addresses.is_empty() {
        return Err(LinkError::Unreachable(format!(
            "the name {host} has no address"
        )));
    }
    Ok(addresses)
}

fn certificates(authorities: &[String]) -> Result<Vec<Certificate>, LinkError> {
    authorities
        .iter()
        .map(|authority| {
            from_hex(authority)
                .and_then(|der| Certificate::from_der(&der).ok())
                .ok_or_else(|| LinkError::Local("the saved hub certificate is damaged".to_string()))
        })
        .collect()
}

/// Whether a connection can be checked against these authorities.
/// `Certificate::from_der` only copies the bytes: they are read when a client is
/// built, so this builds one.
pub(crate) fn check_authorities(authorities: &[String]) -> Result<(), LinkError> {
    Client::builder()
        .tls_certs_only(certificates(authorities)?)
        .build()
        .map(drop)
        .map_err(|error| from_reqwest(&error))
}

fn url_host(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// An HTTP client that trusts exactly the right hub, and the address to call.
async fn trusted_client(
    host: &str,
    port: u16,
    authorities: &[String],
    agent_version: &str,
) -> Result<(Client, String), LinkError> {
    if authorities.is_empty() {
        let client = base_builder(agent_version)
            .build()
            .map_err(|error| from_reqwest(&error))?;
        return Ok((client, format!("https://{}:{port}", url_host(host))));
    }
    let client = base_builder(agent_version)
        .tls_certs_only(certificates(authorities)?)
        // A proxy can't reach a private name, and must not see this traffic.
        .no_proxy()
        .resolve_to_addrs(PINNED_HUB_NAME, &resolve(host, port).await?)
        .build()
        .map_err(|error| from_reqwest(&error))?;
    Ok((client, format!("https://{PINNED_HUB_NAME}:{port}")))
}

async fn read_reply<T: DeserializeOwned>(mut response: reqwest::Response) -> Result<T, LinkError> {
    let status = response.status();
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok()?.parse().ok())
        .map(Duration::from_secs);
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| from_reqwest(&error))?
    {
        if body.len() + chunk.len() > MAX_REPLY_BYTES {
            return Err(LinkError::BadReply("it is too long".to_string()));
        }
        body.extend_from_slice(&chunk);
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(LinkError::TooMany { retry_after });
    }
    if !status.is_success() {
        return Err(match serde_json::from_slice::<ErrorReply>(&body) {
            Ok(reply) => LinkError::Refused {
                code: reply.error,
                message: printable(&reply.message),
            },
            // A proxy in front of the hub answers with its own error pages.
            Err(_) if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT => {
                LinkError::TooSlow(format!("HTTP {}", status.as_u16()))
            }
            Err(_) if status == StatusCode::PAYLOAD_TOO_LARGE => LinkError::Refused {
                code: error_code::TOO_LARGE.to_string(),
                message: "the report is too large for a server in front of it".to_string(),
            },
            Err(_) => LinkError::BadReply(format!("HTTP {}", status.as_u16())),
        });
    }
    serde_json::from_slice(&body)
        .map_err(|_| LinkError::BadReply("it is not what a hub sends".to_string()))
}

fn json_body(value: &impl Serialize) -> Result<Vec<u8>, LinkError> {
    serde_json::to_vec(value).map_err(|error| LinkError::Local(error.to_string()))
}

/// Gzipped JSON, ready to send.
pub fn pack(batch: &Batch) -> Result<Vec<u8>, LinkError> {
    let local = |error: std::io::Error| LinkError::Local(error.to_string());
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&json_body(batch)?).map_err(local)?;
    encoder.finish().map_err(local)
}

/// Asks the server who it is, without trusting it and without telling it
/// anything, and returns its authority if the fingerprint is the expected one.
async fn fetch_pinned_authority(
    line: &JoinLine,
    pin: &[u8; 32],
    agent_version: &str,
) -> Result<String, LinkError> {
    let client = base_builder(agent_version)
        .tls_danger_accept_invalid_certs(true)
        .no_proxy()
        .resolve_to_addrs(PINNED_HUB_NAME, &resolve(&line.host, line.port).await?)
        .build()
        .map_err(|error| from_reqwest(&error))?;
    let response = client
        .get(format!(
            "https://{PINNED_HUB_NAME}:{}{PATH_IDENTITY}",
            line.port
        ))
        .send()
        .await
        .map_err(|error| from_reqwest(&error))?;
    let identity: IdentityReply = read_reply(response).await?;
    if !identity.protocols.contains(&PROTOCOL_VERSION) {
        return Err(LinkError::BadReply(
            "it speaks another protocol version, so update tinytop or the hub".to_string(),
        ));
    }
    let authority = identity.authority.unwrap_or_default();
    let matches = from_hex(&authority).is_some_and(|der| &sha256(&der) == pin);
    if !matches {
        return Err(LinkError::NotTrusted(
            "its certificate doesn't match the join line".to_string(),
        ));
    }
    Ok(authority)
}

/// Joins the hub that `line` describes. The code is sent only after the hub has
/// proved who it is.
pub async fn join(
    line: &JoinLine,
    hostname: &str,
    agent_version: &str,
) -> Result<LinkState, LinkError> {
    let authorities = match &line.trust {
        Trust::Pinned(pin) => vec![fetch_pinned_authority(line, pin, agent_version).await?],
        Trust::Public => Vec::new(),
    };
    let (client, base) = trusted_client(&line.host, line.port, &authorities, agent_version).await?;
    let request = JoinRequest {
        code: line.code.clone(),
        agent_version: agent_version.to_string(),
        hostname: fitting(hostname.to_string(), MAX_TEXT_BYTES),
    };
    let response = client
        .post(format!("{base}{PATH_JOIN}"))
        .header(CONTENT_TYPE, "application/json")
        .body(json_body(&request)?)
        .send()
        .await
        .map_err(|error| from_reqwest(&error))?;
    let reply: JoinReply = read_reply(response).await?;
    let mut salt = [0_u8; SALT_BYTES];
    getrandom::fill(&mut salt).map_err(|error| LinkError::Local(error.to_string()))?;
    Ok(LinkState {
        host: line.host.clone(),
        port: line.port,
        authorities,
        proven_authorities: Vec::new(),
        machine_id: reply.machine_id,
        machine_name: printable(&reply.machine_name),
        token: reply.token,
        send_processes: false,
        hide_mounts: false,
        name_salt: to_hex(&salt),
        floor: protocol_floor(),
        pending_replay: None,
    })
}

/// A connection to a hub this machine has joined.
pub struct HubClient {
    http: Client,
    url: String,
    token: String,
}

impl HubClient {
    pub async fn connect(state: &LinkState, agent_version: &str) -> Result<Self, LinkError> {
        let (http, base) =
            trusted_client(&state.host, state.port, &state.authorities, agent_version).await?;
        Ok(Self {
            http,
            url: format!("{base}{PATH_BATCH}"),
            token: state.token.clone(),
        })
    }

    fn endpoint(&self, path: &str) -> String {
        format!(
            "{}{path}",
            self.url
                .strip_suffix(PATH_BATCH)
                .expect("HubClient batch URL")
        )
    }

    /// Request an authenticated, short-lived upload window. A successful
    /// telemetry connection alone is never a grant for local health data.
    pub async fn packwatch_window(&self) -> Result<crate::packwatch::Capabilities, LinkError> {
        use crate::packwatch::{CAPABILITIES_PATH, CAPABILITY, Capabilities};
        let response = self
            .http
            .get(self.endpoint(CAPABILITIES_PATH))
            .bearer_auth(&self.token)
            .header("cache-control", "no-store")
            .send()
            .await
            .map_err(|e| from_reqwest(&e))?;
        if response.status() != StatusCode::OK {
            return Err(packwatch_error(response.status()));
        }
        let reply: Capabilities = read_reply(response).await?;
        if reply.watermark > crate::packwatch::MAX_NUMBER
            || reply.capability != CAPABILITY
            || reply.window.len() != 64
            || !reply.window.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(LinkError::BadReply(
                "unsupported PackWatch capability".into(),
            ));
        }
        Ok(reply)
    }

    /// Upload only a validated, uncompressed snapshot. No batch cursor is
    /// read or advanced by this operation.
    pub async fn send_packwatch(
        &self,
        snapshot: &crate::packwatch::Snapshot,
    ) -> Result<(), LinkError> {
        use crate::packwatch::{MAX_BYTES, SNAPSHOT_PATH};
        snapshot
            .validate()
            .map_err(|e| LinkError::Local(e.into()))?;
        let body = json_body(snapshot)?;
        if body.len() > MAX_BYTES {
            return Err(LinkError::Local("PackWatch snapshot too large".into()));
        }
        let response = self
            .http
            .post(self.endpoint(SNAPSHOT_PATH))
            .bearer_auth(&self.token)
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|e| from_reqwest(&e))?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(()),
            status => Err(packwatch_error(status)),
        }
    }

    /// Sends a body made by [`pack`].
    pub async fn send(&self, body: Vec<u8>) -> Result<BatchReply, LinkError> {
        debug_assert!(body.len() <= MAX_BODY_BYTES);
        let response = self
            .http
            .post(&self.url)
            .bearer_auth(&self.token)
            .header(CONTENT_TYPE, "application/json")
            .header(CONTENT_ENCODING, "gzip")
            .body(body)
            .send()
            .await
            .map_err(|error| from_reqwest(&error))?;
        read_reply(response).await
    }
}

fn packwatch_error(status: StatusCode) -> LinkError {
    match status {
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => {
            LinkError::BadReply("PackWatch unsupported".into())
        }
        StatusCode::TOO_MANY_REQUESTS => LinkError::TooMany { retry_after: None },
        status if status.is_server_error() => LinkError::TooSlow("PackWatch unavailable".into()),
        _ => LinkError::Refused {
            code: status.as_u16().to_string(),
            message: "PackWatch request refused".into(),
        },
    }
}
