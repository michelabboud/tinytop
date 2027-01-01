use std::{
    fmt::Write as FmtWrite,
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use flate2::{Compression, write::GzEncoder};
use reqwest::Client;
use serde_json::{Value as JsonValue, json};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tinytop_store::{
    ExportSettings, HistorySample,
    private_files::{
        PrivateTempPath, create_private_dir, create_private_dir_all, create_private_file,
    },
};

const EXPORT_HTTP_TIMEOUT_SECS: u64 = 30;

#[derive(Debug, Clone)]
pub struct ExportPayload {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    pub content_encoding: Option<&'static str>,
    pub extension: &'static str,
    pub sample_count: usize,
}

#[derive(Debug, Clone)]
pub struct ExportReceipt {
    pub destination: String,
    pub location: String,
    pub bytes_written: usize,
    pub sample_count: usize,
}

/// Encode `samples` in the requested format (`jsonl`, `json`, `toml`, `csv`)
/// and optional compression (`none`, `gzip`).
pub fn encode_samples(
    samples: &[HistorySample],
    format: &str,
    compression: &str,
    exported_at_ms: i64,
) -> Result<ExportPayload, String> {
    let (raw, content_type, base_ext) = match format {
        "jsonl" => {
            let mut buf = String::new();
            for sample in samples {
                let line = serde_json::to_string(&sample.snapshot)
                    .map_err(|e| format!("failed to serialize jsonl sample: {e}"))?;
                buf.push_str(&line);
                buf.push('\n');
            }
            (buf.into_bytes(), "application/x-ndjson", "jsonl")
        }
        "json" => {
            let hostname = samples
                .last()
                .map(|s| s.snapshot.identity.hostname.clone())
                .unwrap_or_default();
            let snapshots: Vec<_> = samples.iter().map(|s| &s.snapshot).collect();
            let doc = json!({
                "exportedAtMs": exported_at_ms,
                "hostname": hostname,
                "count": snapshots.len(),
                "samples": snapshots,
            });
            let text = serde_json::to_string_pretty(&doc)
                .map_err(|e| format!("failed to serialize json export: {e}"))?;
            (format!("{text}\n").into_bytes(), "application/json", "json")
        }
        "toml" => {
            let hostname = samples
                .last()
                .map(|s| s.snapshot.identity.hostname.clone())
                .unwrap_or_default();
            let snapshots: Vec<_> = samples.iter().map(|s| &s.snapshot).collect();
            let doc = json!({
                "exportedAtMs": exported_at_ms,
                "hostname": hostname,
                "count": snapshots.len(),
                "samples": snapshots,
            });
            let text = json_to_toml(&doc)?;
            (text.into_bytes(), "application/toml", "toml")
        }
        "csv" => {
            let mut buf = String::from(
                "captured_at_ms,hostname,cpu_percent,ram_percent,swap_percent,load_1m,load_5m,load_15m,disk_read_bps,disk_write_bps,net_rx_bps,net_tx_bps\n",
            );
            for sample in samples {
                let s = &sample.snapshot;
                let disk_r = s
                    .disk_io
                    .as_ref()
                    .map(|d| d.read_bytes_per_sec)
                    .unwrap_or(0.0);
                let disk_w = s
                    .disk_io
                    .as_ref()
                    .map(|d| d.write_bytes_per_sec)
                    .unwrap_or(0.0);
                let net_rx = s
                    .network_io
                    .as_ref()
                    .map(|n| n.rx_bytes_per_sec)
                    .unwrap_or(0.0);
                let net_tx = s
                    .network_io
                    .as_ref()
                    .map(|n| n.tx_bytes_per_sec)
                    .unwrap_or(0.0);
                let _ = writeln!(
                    buf,
                    "{},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.1},{:.1},{:.1},{:.1}",
                    sample.captured_at_ms,
                    csv_escape(&s.identity.hostname),
                    s.cpu.usage_percent,
                    s.memory.used_percent,
                    s.swap.used_percent,
                    s.load.one,
                    s.load.five,
                    s.load.fifteen,
                    disk_r,
                    disk_w,
                    net_rx,
                    net_tx
                );
            }
            (buf.into_bytes(), "text/csv", "csv")
        }
        other => return Err(format!("unsupported export format: {other}")),
    };

    let (bytes, content_encoding, extension) = match compression {
        "none" => (raw, None, base_ext),
        "gzip" => {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            encoder
                .write_all(&raw)
                .map_err(|e| format!("gzip write failed: {e}"))?;
            let compressed = encoder
                .finish()
                .map_err(|e| format!("gzip finish failed: {e}"))?;
            let ext = match base_ext {
                "jsonl" => "jsonl.gz",
                "json" => "json.gz",
                "toml" => "toml.gz",
                "csv" => "csv.gz",
                _ => "gz",
            };
            (compressed, Some("gzip"), ext)
        }
        other => return Err(format!("unsupported compression: {other}")),
    };

    Ok(ExportPayload {
        bytes,
        content_type,
        content_encoding,
        extension,
        sample_count: samples.len(),
    })
}

/// Deterministic zero-dependency TOML 1.0 encoder for any `serde_json::Value` object.
/// Used for both `tinytop config show/export --format toml` and `tinytop export --format toml`.
pub fn json_to_toml(value: &JsonValue) -> Result<String, String> {
    let Some(map) = value.as_object() else {
        return Err("TOML top-level document must be a JSON object".to_string());
    };
    let mut out = String::new();
    write_toml_table(&mut out, &[], map);
    Ok(out)
}

fn write_toml_table(out: &mut String, path: &[String], map: &serde_json::Map<String, JsonValue>) {
    if !path.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        let header = path
            .iter()
            .map(|seg| toml_key(seg))
            .collect::<Vec<_>>()
            .join(".");
        let _ = writeln!(out, "[{header}]");
    }

    // Scalars and primitive arrays first (required by TOML before sub-tables).
    let mut nested_tables = Vec::new();
    let mut array_of_tables = Vec::new();
    for (k, v) in map {
        match v {
            JsonValue::Null => {}
            JsonValue::Object(child) => nested_tables.push((k, child)),
            JsonValue::Array(items) if !items.is_empty() && items.iter().all(|i| i.is_object()) => {
                array_of_tables.push((k, items));
            }
            _ => {
                if let Some(formatted) = toml_inline_value(v) {
                    let _ = writeln!(out, "{} = {}", toml_key(k), formatted);
                }
            }
        }
    }

    for (k, child) in nested_tables {
        let mut child_path = path.to_vec();
        child_path.push(k.clone());
        write_toml_table(out, &child_path, child);
    }

    for (k, items) in array_of_tables {
        let mut item_path = path.to_vec();
        item_path.push(k.clone());
        let header = item_path
            .iter()
            .map(|seg| toml_key(seg))
            .collect::<Vec<_>>()
            .join(".");
        for item in items {
            if let Some(obj) = item.as_object() {
                if !out.is_empty() {
                    out.push('\n');
                }
                let _ = writeln!(out, "[[{header}]]");
                write_toml_table_body_inline_nested(out, obj);
            }
        }
    }
}

fn write_toml_table_body_inline_nested(out: &mut String, map: &serde_json::Map<String, JsonValue>) {
    for (k, v) in map {
        if let Some(formatted) = toml_inline_value(v) {
            let _ = writeln!(out, "{} = {}", toml_key(k), formatted);
        }
    }
}

fn toml_inline_value(v: &JsonValue) -> Option<String> {
    match v {
        JsonValue::Null => None,
        JsonValue::Bool(b) => Some(if *b { "true" } else { "false" }.to_string()),
        JsonValue::Number(n) => Some(n.to_string()),
        JsonValue::String(s) => Some(toml_string(s)),
        JsonValue::Array(items) => {
            let encoded: Vec<String> = items.iter().filter_map(toml_inline_value).collect();
            Some(format!("[{}]", encoded.join(", ")))
        }
        JsonValue::Object(map) => {
            let pairs: Vec<String> = map
                .iter()
                .filter_map(|(k, val)| {
                    toml_inline_value(val).map(|f| format!("{} = {}", toml_key(k), f))
                })
                .collect();
            Some(format!("{{ {} }}", pairs.join(", ")))
        }
    }
}

fn toml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        key.to_string()
    } else {
        toml_string(key)
    }
}

fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub fn build_object_key(prefix: &str, hostname: &str, now_ms: i64, extension: &str) -> String {
    let safe_host: String = hostname
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe_host = if safe_host.is_empty() {
        "host".to_string()
    } else {
        safe_host
    };

    let dt = OffsetDateTime::from_unix_timestamp(now_ms.div_euclid(1_000))
        .unwrap_or(OffsetDateTime::UNIX_EPOCH);
    let date = format!(
        "{:04}-{:02}-{:02}",
        dt.year(),
        u8::from(dt.month()),
        dt.day()
    );
    let clock = format!("{:02}{:02}{:02}", dt.hour(), dt.minute(), dt.second());
    let trimmed_prefix = prefix.trim().trim_matches('/');
    if trimmed_prefix.is_empty() {
        format!("{safe_host}/{date}/tinytop-{clock}.{extension}")
    } else {
        format!("{trimmed_prefix}/{safe_host}/{date}/tinytop-{clock}.{extension}")
    }
}

/// Deliver an encoded payload to the configured destination (`local`, `s3`, `azure`, `scp`).
pub async fn push_export(
    settings: &ExportSettings,
    payload: &ExportPayload,
    hostname: &str,
    now_ms: i64,
) -> Result<ExportReceipt, String> {
    let key = build_object_key(&settings.prefix, hostname, now_ms, payload.extension);
    match settings.destination.as_str() {
        "local" => push_local(Path::new(&settings.local_dir), &key, payload),
        "s3" => push_s3(settings, &key, payload, now_ms).await,
        "azure" => push_azure(settings, &key, payload).await,
        "scp" => push_scp(settings, &key, payload),
        other => Err(format!("unsupported export destination: {other}")),
    }
}

pub fn push_local(
    base_dir: &Path,
    relative_key: &str,
    payload: &ExportPayload,
) -> Result<ExportReceipt, String> {
    if base_dir.as_os_str().is_empty() {
        return Err("export.localDir is empty".to_string());
    }
    let key = Path::new(relative_key);
    if key.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err("local export key must be relative and exclude parent traversal".to_string());
    }
    let target = base_dir.join(key);
    write_local_export(&target, &payload.bytes).map_err(|error| error.to_string())?;
    Ok(ExportReceipt {
        destination: "local".to_string(),
        location: target.display().to_string(),
        bytes_written: payload.bytes.len(),
        sample_count: payload.sample_count,
    })
}

/// Stage a history export privately, then publish it at the requested path.
pub fn write_local_export(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid local export path"))?;
    create_private_dir_all(parent).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("create export directory {}: {error}", parent.display()),
        )
    })?;
    let (temporary, mut file) = PrivateTempPath::create(parent).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("create temporary export in {}: {error}", parent.display()),
        )
    })?;
    let written = file.write_all(bytes);
    drop(file);
    written
        .and_then(|()| temporary.publish(target))
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("publish export {}: {error}", target.display()),
            )
        })
}

/// Pure RFC-2104 HMAC-SHA256 using workspace `sha2`.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut padded_key = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        padded_key[..32].copy_from_slice(&hashed);
    } else {
        padded_key[..key.len()].copy_from_slice(key);
    }
    let mut o_key_pad = [0x5cu8; BLOCK_SIZE];
    let mut i_key_pad = [0x36u8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        o_key_pad[i] ^= padded_key[i];
        i_key_pad[i] ^= padded_key[i];
    }
    let mut inner = Sha256::new();
    inner.update(i_key_pad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(o_key_pad);
    outer.update(inner_hash);
    outer.finalize().into()
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_lower(&digest)
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn uri_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub struct SigV4Headers {
    pub url: String,
    pub host: String,
    pub amz_date: String,
    pub payload_sha256: String,
    pub authorization: String,
}

pub struct S3PutSignRequest<'a> {
    pub endpoint: &'a str,
    pub region: &'a str,
    pub bucket: &'a str,
    pub key: &'a str,
    pub path_style: bool,
    pub access_key: &'a str,
    pub secret_key: &'a str,
    pub session_token: Option<&'a str>,
    pub payload: &'a [u8],
    pub now_ms: i64,
}

/// Build AWS SigV4 signed `PUT` headers for any S3-compatible store (AWS S3, R2, MinIO, B2).
pub fn sign_s3_put(req: &S3PutSignRequest<'_>) -> Result<SigV4Headers, String> {
    let endpoint = req.endpoint;
    let region = req.region;
    let bucket = req.bucket;
    let key = req.key;
    let path_style = req.path_style;
    let access_key = req.access_key;
    let secret_key = req.secret_key;
    let session_token = req.session_token;
    let payload = req.payload;
    let now_ms = req.now_ms;
    let trimmed = endpoint.trim().trim_end_matches('/');
    let (scheme, rest) = trimmed
        .split_once("://")
        .ok_or_else(|| format!("invalid S3 endpoint: {endpoint}"))?;
    let (base_host, base_path) = match rest.split_once('/') {
        Some((h, p)) => (h, format!("/{}", p.trim_matches('/'))),
        None => (rest, String::new()),
    };

    let key_clean = key.trim_start_matches('/');
    let (host, canonical_uri) = if path_style {
        let raw_path = if base_path.is_empty() {
            format!("/{bucket}/{key_clean}")
        } else {
            format!("{base_path}/{bucket}/{key_clean}")
        };
        (base_host.to_string(), uri_encode_path(&raw_path))
    } else {
        let raw_path = if base_path.is_empty() {
            format!("/{key_clean}")
        } else {
            format!("{base_path}/{key_clean}")
        };
        (format!("{bucket}.{base_host}"), uri_encode_path(&raw_path))
    };

    let dt = OffsetDateTime::from_unix_timestamp(now_ms.div_euclid(1_000))
        .unwrap_or(OffsetDateTime::UNIX_EPOCH);
    let date_stamp = format!("{:04}{:02}{:02}", dt.year(), u8::from(dt.month()), dt.day());
    let amz_date = format!(
        "{date_stamp}T{:02}{:02}{:02}Z",
        dt.hour(),
        dt.minute(),
        dt.second()
    );
    let payload_sha256 = sha256_hex(payload);

    let (canonical_headers, signed_headers) = if let Some(token) = session_token {
        (
            format!(
                "host:{host}\nx-amz-content-sha256:{payload_sha256}\nx-amz-date:{amz_date}\nx-amz-security-token:{token}\n"
            ),
            "host;x-amz-content-sha256;x-amz-date;x-amz-security-token",
        )
    } else {
        (
            format!("host:{host}\nx-amz-content-sha256:{payload_sha256}\nx-amz-date:{amz_date}\n"),
            "host;x-amz-content-sha256;x-amz-date",
        )
    };

    let canonical_request =
        format!("PUT\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_sha256}");
    let credential_scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let k_date = hmac_sha256(
        format!("AWS4{secret_key}").as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    let url = format!("{scheme}://{host}{canonical_uri}");

    Ok(SigV4Headers {
        url,
        host,
        amz_date,
        payload_sha256,
        authorization,
    })
}

async fn push_s3(
    settings: &ExportSettings,
    key: &str,
    payload: &ExportPayload,
    now_ms: i64,
) -> Result<ExportReceipt, String> {
    let access_key = std::env::var(&settings.s3_access_key_env).map_err(|_| {
        format!(
            "S3 access key environment variable {} is not set",
            settings.s3_access_key_env
        )
    })?;
    let secret_key = std::env::var(&settings.s3_signing_key_env).map_err(|_| {
        format!(
            "S3 signing key environment variable {} is not set",
            settings.s3_signing_key_env
        )
    })?;
    let session_token = std::env::var("TINYTOP_S3_SESSION_TOKEN")
        .ok()
        .filter(|v| !v.trim().is_empty());

    let signed = sign_s3_put(&S3PutSignRequest {
        endpoint: &settings.s3_endpoint,
        region: &settings.s3_region,
        bucket: &settings.s3_bucket,
        key,
        path_style: settings.s3_path_style,
        access_key: access_key.trim(),
        secret_key: secret_key.trim(),
        session_token: session_token.as_deref(),
        payload: &payload.bytes,
        now_ms,
    })?;

    let client = Client::builder()
        .timeout(Duration::from_secs(EXPORT_HTTP_TIMEOUT_SECS))
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))?;

    let mut req = client
        .put(&signed.url)
        .header("host", &signed.host)
        .header("x-amz-date", &signed.amz_date)
        .header("x-amz-content-sha256", &signed.payload_sha256)
        .header("authorization", &signed.authorization)
        .header("content-type", payload.content_type);
    if let Some(enc) = payload.content_encoding {
        req = req.header("content-encoding", enc);
    }
    if let Some(token) = session_token.as_deref() {
        req = req.header("x-amz-security-token", token);
    }

    let resp = req
        .body(payload.bytes.clone())
        .send()
        .await
        .map_err(|e| format!("S3 upload failed: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!(
            "S3 PUT returned HTTP {}: {}",
            status.as_u16(),
            body.chars().take(240).collect::<String>()
        ));
    }
    Ok(ExportReceipt {
        destination: "s3".to_string(),
        location: signed.url,
        bytes_written: payload.bytes.len(),
        sample_count: payload.sample_count,
    })
}

pub fn build_azure_blob_url(account: &str, container: &str, key: &str, sas: &str) -> String {
    let acct = account.trim().trim_end_matches('/');
    let base = if acct.starts_with("http://") || acct.starts_with("https://") {
        acct.to_string()
    } else {
        format!("https://{acct}.blob.core.windows.net")
    };
    let encoded_key = uri_encode_path(key.trim_start_matches('/'));
    let sas_clean = sas.trim().trim_start_matches('?');
    let container_clean = container.trim().trim_matches('/');
    if sas_clean.is_empty() {
        format!("{base}/{container_clean}/{encoded_key}")
    } else {
        format!("{base}/{container_clean}/{encoded_key}?{sas_clean}")
    }
}

async fn push_azure(
    settings: &ExportSettings,
    key: &str,
    payload: &ExportPayload,
) -> Result<ExportReceipt, String> {
    let sas = std::env::var(&settings.azure_sas_env).map_err(|_| {
        format!(
            "Azure Blob SAS environment variable {} is not set",
            settings.azure_sas_env
        )
    })?;
    let url = build_azure_blob_url(
        &settings.azure_account,
        &settings.azure_container,
        key,
        &sas,
    );
    let redacted = url.split('?').next().unwrap_or(&url).to_string();

    let client = Client::builder()
        .timeout(Duration::from_secs(EXPORT_HTTP_TIMEOUT_SECS))
        .build()
        .map_err(|e| format!("failed to build HTTP client: {e}"))?;

    let mut req = client
        .put(&url)
        .header("x-ms-blob-type", "BlockBlob")
        .header("content-type", payload.content_type);
    if let Some(enc) = payload.content_encoding {
        req = req.header("content-encoding", enc);
    }

    let resp = req
        .body(payload.bytes.clone())
        .send()
        .await
        .map_err(|e| format!("Azure Blob upload failed: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!(
            "Azure Blob PUT returned HTTP {}: {}",
            status.as_u16(),
            body.chars().take(240).collect::<String>()
        ));
    }
    Ok(ExportReceipt {
        destination: "azure".to_string(),
        location: redacted,
        bytes_written: payload.bytes.len(),
        sample_count: payload.sample_count,
    })
}

fn push_scp(
    settings: &ExportSettings,
    key: &str,
    payload: &ExportPayload,
) -> Result<ExportReceipt, String> {
    let filename = key.rsplit('/').next().unwrap_or("tinytop-export.dat");
    let stage_dir = std::env::temp_dir().join(format!(
        "tinytop-scp-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    create_private_dir(&stage_dir).map_err(|e| format!("failed to create SCP staging dir: {e}"))?;
    let stage_file: PathBuf = stage_dir.join(filename);
    if let Err(e) =
        create_private_file(&stage_file).and_then(|mut file| file.write_all(&payload.bytes))
    {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(format!("failed to stage SCP file: {e}"));
    }

    let target = settings.scp_target.trim();
    let remote_dest = if target.ends_with('/') || target.ends_with(':') {
        format!("{target}{filename}")
    } else {
        format!("{target}/{filename}")
    };

    let mut cmd = Command::new("scp");
    cmd.args(["-B", "-q", "-o", "BatchMode=yes", "-P"]);
    cmd.arg(settings.scp_port.to_string());
    if !settings.scp_identity_file.trim().is_empty() {
        cmd.arg("-i").arg(settings.scp_identity_file.trim());
    }
    cmd.arg("--").arg(&stage_file).arg(&remote_dest);

    let output = cmd.output();
    let _ = fs::remove_dir_all(&stage_dir);

    let output = output.map_err(|e| format!("failed to invoke native scp binary: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "scp exited with status {}: {}",
            output.status,
            stderr.trim()
        ));
    }
    Ok(ExportReceipt {
        destination: "scp".to_string(),
        location: remote_dest,
        bytes_written: payload.bytes.len(),
        sample_count: payload.sample_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Bytes, extract::Request, http::StatusCode, routing::put};
    use flate2::read::GzDecoder;
    use std::io::Read;
    use std::sync::{Arc, Mutex};
    use tinytop_store::SystemSnapshot;
    use tokio::net::TcpListener;

    fn sample_history_row() -> HistorySample {
        let snapshot: SystemSnapshot = serde_json::from_value(json!({
            "timestamp": "2026-12-06T12:00:00Z",
            "identity": {
                "hostname": "server-01",
                "platform": "linux",
                "arch": "x86_64",
                "kernel": "6.8.0",
                "distro": "Ubuntu 24.04",
                "uptimeSeconds": 3600,
                "runtime": { "kind": "Linux", "confidence": "high", "reason": "test" }
            },
            "cpu": { "usagePercent": 42.5, "cores": 8 },
            "memory": { "totalBytes": 16000000000u64, "availableBytes": 8000000000u64, "usedBytes": 8000000000u64, "usedPercent": 50.0 },
            "swap": { "totalBytes": 4000000000u64, "freeBytes": 3900000000u64, "usedBytes": 100000000u64, "usedPercent": 2.5 },
            "load": { "one": 1.2, "five": 1.1, "fifteen": 0.9, "runnable": 2, "totalThreads": 120 },
            "pressure": { "cpu": {}, "memory": {}, "io": {} },
            "filesystems": [],
            "processes": []
        }))
        .unwrap();
        HistorySample {
            process_cpu_unreliable: false,
            captured_at_ms: 1_796_558_400_000,
            snapshot,
        }
    }

    #[test]
    fn hmac_sha256_matches_rfc_4231_test_vector() {
        // RFC 4231 Test Case 2: Key = "Jefe", Data = "what do ya want for nothing?"
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex_lower(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn encodes_all_formats_and_round_trips_gzip() {
        let rows = vec![sample_history_row()];
        for fmt in ["jsonl", "json", "toml", "csv"] {
            let plain = encode_samples(&rows, fmt, "none", 1_796_558_400_000).unwrap();
            assert_eq!(plain.sample_count, 1);
            assert!(plain.content_encoding.is_none());
            assert_eq!(plain.extension, fmt);

            let gz = encode_samples(&rows, fmt, "gzip", 1_796_558_400_000).unwrap();
            assert_eq!(gz.content_encoding, Some("gzip"));
            assert_eq!(gz.extension, format!("{fmt}.gz"));
            let mut decoded = Vec::new();
            GzDecoder::new(gz.bytes.as_slice())
                .read_to_end(&mut decoded)
                .unwrap();
            assert_eq!(decoded, plain.bytes);
        }

        let toml_out = encode_samples(&rows, "toml", "none", 1_796_558_400_000).unwrap();
        let toml_text = String::from_utf8(toml_out.bytes).unwrap();
        assert!(toml_text.contains("hostname = \"server-01\""));
        assert!(toml_text.contains("[[samples]]"));
    }

    #[test]
    fn local_export_writes_partitioned_file_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let payload =
            encode_samples(&[sample_history_row()], "jsonl", "gzip", 1_796_558_400_000).unwrap();
        let key = build_object_key("fleet", "server-01", 1_796_558_400_000, payload.extension);
        assert!(push_local(dir.path(), "../outside", &payload).is_err());

        let output = dir.path().join("exports");
        let receipt = push_local(&output, &key, &payload).unwrap();
        assert_eq!(receipt.destination, "local");
        assert_eq!(fs::read(&receipt.location).unwrap(), payload.bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&output).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(receipt.location).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[tokio::test]
    async fn s3_and_azure_http_puts_deliver_signed_and_blockblob_requests() {
        let captured = Arc::new(Mutex::new(Vec::<(String, String, String, Vec<u8>)>::new()));
        let sink = captured.clone();
        let app = Router::new().fallback(put(move |req: Request| {
            let sink = sink.clone();
            async move {
                let uri = req.uri().to_string();
                let auth = req
                    .headers()
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let blob_type = req
                    .headers()
                    .get("x-ms-blob-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let body: Bytes = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                    .await
                    .unwrap();
                sink.lock()
                    .unwrap()
                    .push((uri, auth, blob_type, body.to_vec()));
                StatusCode::CREATED
            }
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let rows = vec![sample_history_row()];
        let payload = encode_samples(&rows, "jsonl", "gzip", 1_796_558_400_000).unwrap();

        // Test S3 SigV4 PUT
        let endpoint = format!("http://{addr}");
        let signed = sign_s3_put(&S3PutSignRequest {
            endpoint: &endpoint,
            region: "us-east-1",
            bucket: "tinytop-bucket",
            key: "tinytop/server-01/sample.jsonl.gz",
            path_style: true,
            access_key: "AKIAIOSFODNN7EXAMPLE",
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            session_token: None,
            payload: &payload.bytes,
            now_ms: 1_796_558_400_000,
        })
        .unwrap();
        let client = Client::new();
        let res = client
            .put(&signed.url)
            .header("host", &signed.host)
            .header("x-amz-date", &signed.amz_date)
            .header("x-amz-content-sha256", &signed.payload_sha256)
            .header("authorization", &signed.authorization)
            .body(payload.bytes.clone())
            .send()
            .await
            .unwrap();
        assert!(res.status().is_success());

        // Test Azure BlockBlob PUT
        let az_url = build_azure_blob_url(
            &format!("http://{addr}"),
            "metrics",
            "tinytop/server-01/sample.jsonl.gz",
            "sv=2024-01-01&sig=test",
        );
        let res2 = client
            .put(&az_url)
            .header("x-ms-blob-type", "BlockBlob")
            .body(payload.bytes.clone())
            .send()
            .await
            .unwrap();
        assert!(res2.status().is_success());

        let log = captured.lock().unwrap();
        assert_eq!(log.len(), 2);
        assert!(
            log[0]
                .0
                .contains("/tinytop-bucket/tinytop/server-01/sample.jsonl.gz")
        );
        assert!(
            log[0]
                .1
                .starts_with("AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/")
        );
        assert_eq!(log[0].3, payload.bytes);
        assert!(
            log[1]
                .0
                .contains("/metrics/tinytop/server-01/sample.jsonl.gz?sv=2024-01-01&sig=test")
        );
        assert_eq!(log[1].2, "BlockBlob");
        assert_eq!(log[1].3, payload.bytes);

        server.abort();
    }
}
