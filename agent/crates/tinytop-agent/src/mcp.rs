//! Model Context Protocol (MCP) server for TinyTop.
//!
//! Implements the stateless MCP `2026-07-28` specification (per-request `_meta`
//! protocol version, `MCP-Protocol-Version` / `Mcp-Method` / `Mcp-Name`
//! routing headers, `ETag` caching on list endpoints, `structuredContent`, and
//! zero session state) while remaining backwards-compatible with `2025-11-25`,
//! `2025-06-18`, `2025-03-26`, and `2024-11-05` (`initialize` handshake)
//! over both:
//!
//! - **Streamable HTTP** (`POST /mcp`, `GET /mcp`, `DELETE /mcp`) built directly
//!   into `tinytop-agent serve`, with `Origin` DNS-rebinding protection.
//! - **Stdio** (`tinytop-agent mcp`) newline-delimited JSON-RPC 2.0 transport
//!   for local AI assistants (Claude Code, Codex, Cursor, Antigravity, etc.).
//!   When a local TinyTop daemon is running it forwards to `POST <url>/mcp`
//!   (with `MCP-Protocol-Version`, `Mcp-Method`, and `Mcp-Name` headers);
//!   otherwise it falls back cleanly to a direct local collector + SQLite reader.

use std::{
    collections::BTreeMap,
    io::{BufRead, Write},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value as JsonValue, json};
use tinytop_collectors::NativeCollector;
use tinytop_store::{
    HistoryPointMode, HistoryPointsQuery, HistoryQuery, SqliteHistoryStore, SystemSnapshot,
    resolve_history_point_source_with_poll,
};

use crate::redact::redact_snapshot;
use crate::writer::{AppState, product_version};

pub const LATEST_PROTOCOL_VERSION: &str = "2026-07-28";
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
    "2026-07-28",
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];

const MCP_PROTOCOL_VERSION_HEADER: &str = "mcp-protocol-version";
const MCP_METHOD_HEADER: &str = "mcp-method";
const MCP_NAME_HEADER: &str = "mcp-name";
const META_PROTOCOL_VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const META_SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";
const SERVER_NAME: &str = "tinytop";
const SERVER_TITLE: &str = "TinyTop Workstation Monitor";
const SERVER_INSTRUCTIONS: &str = "Read-only local workstation telemetry and SQLite history server. Use get_system_snapshot or get_health first for an overview, then drill into get_top_processes, get_filesystems, get_gpu_status, get_history_points, get_history_sensors, or get_history_markers.";

const JSONRPC_PARSE_ERROR: i64 = -32700;
const JSONRPC_INVALID_REQUEST: i64 = -32600;
const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
const JSONRPC_INVALID_PARAMS: i64 = -32602;
const JSONRPC_INTERNAL_ERROR: i64 = -32603;

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    jsonrpc: String,
    #[serde(default)]
    id: Option<JsonValue>,
    method: String,
    #[serde(default)]
    params: Option<JsonValue>,
}

/// Validates the HTTP `Origin` header on `/mcp` per the MCP Streamable HTTP
/// security specification to prevent DNS-rebinding attacks from arbitrary sites.
pub fn is_origin_allowed(origin: &str, allow_remote: bool) -> bool {
    if allow_remote {
        return true;
    }
    let trimmed = origin.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
        return false;
    }
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"));
    let Some(authority) = rest else {
        return false;
    };
    // Strip any path (Origin should not have one, fail closed if unexpected chars appear).
    if authority.contains('/') || authority.contains('@') || authority.contains('?') {
        return false;
    }
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((ipv6, suffix)) = bracketed.split_once(']') else {
            return false;
        };
        if !suffix.is_empty() && !suffix.starts_with(':') {
            return false;
        }
        ipv6
    } else {
        authority.split(':').next().unwrap_or("")
    };

    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

fn negotiate_protocol_version(requested: Option<&str>) -> &'static str {
    if let Some(req) = requested {
        for supported in SUPPORTED_PROTOCOL_VERSIONS {
            if *supported == req {
                return supported;
            }
        }
    }
    LATEST_PROTOCOL_VERSION
}

fn validate_protocol_version_header(headers: &HeaderMap) -> Result<&'static str, String> {
    let Some(raw) = headers.get(MCP_PROTOCOL_VERSION_HEADER) else {
        return Ok(LATEST_PROTOCOL_VERSION);
    };
    let value = raw
        .to_str()
        .map_err(|_| "MCP-Protocol-Version header must be valid UTF-8".to_string())?
        .trim();
    for supported in SUPPORTED_PROTOCOL_VERSIONS {
        if *supported == value {
            return Ok(supported);
        }
    }
    Err(format!(
        "Unsupported MCP-Protocol-Version {value:?}; supported versions: {}",
        SUPPORTED_PROTOCOL_VERSIONS.join(", ")
    ))
}

fn mcp_json_response(
    status: StatusCode,
    body: JsonValue,
    protocol_version: &'static str,
    etag: Option<String>,
) -> Response {
    let mut response = (status, Json(body)).into_response();
    response.headers_mut().insert(
        MCP_PROTOCOL_VERSION_HEADER,
        HeaderValue::from_static(protocol_version),
    );
    response.headers_mut().insert(
        header::VARY,
        HeaderValue::from_static("MCP-Protocol-Version"),
    );
    if let Some(tag) = etag.and_then(|t| HeaderValue::from_str(&t).ok()) {
        response.headers_mut().insert(header::ETAG, tag);
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=60"),
        );
    } else {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

fn static_list_etag(method: &str, protocol_version: &str) -> Option<String> {
    if matches!(method, "tools/list" | "resources/list" | "prompts/list") {
        Some(format!(
            "\"tinytop-{}-{}-{}\"",
            product_version(),
            protocol_version,
            method.replace('/', "-")
        ))
    } else {
        None
    }
}

fn validate_routing_headers(headers: &HeaderMap, req: &JsonValue) -> Result<(), String> {
    if let Some(method_hdr) = headers.get(MCP_METHOD_HEADER) {
        let hdr_val = method_hdr
            .to_str()
            .map_err(|_| "Mcp-Method header must be valid UTF-8".to_string())?
            .trim();
        let body_method = req.get("method").and_then(JsonValue::as_str).unwrap_or("");
        if !hdr_val.is_empty() && hdr_val != body_method {
            return Err(format!(
                "Mcp-Method header {hdr_val:?} does not match JSON-RPC method {body_method:?}"
            ));
        }
    }
    if let Some(name_hdr) = headers.get(MCP_NAME_HEADER) {
        let hdr_val = name_hdr
            .to_str()
            .map_err(|_| "Mcp-Name header must be valid UTF-8".to_string())?
            .trim();
        let body_name = req
            .pointer("/params/name")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        if !hdr_val.is_empty() && !body_name.is_empty() && hdr_val != body_name {
            return Err(format!(
                "Mcp-Name header {hdr_val:?} does not match params.name {body_name:?}"
            ));
        }
    }
    Ok(())
}

fn jsonrpc_result(id: JsonValue, result: JsonValue) -> JsonValue {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: JsonValue, code: i64, message: impl Into<String>) -> JsonValue {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

/// `POST /mcp` — Stateless Streamable HTTP JSON-RPC 2.0 endpoint (`2026-07-28`
/// + legacy `2025-11-25`/`2025-06-18`/`2025-03-26` compatibility).
pub(crate) async fn handle_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.is_mcp_enabled() {
        return mcp_json_response(
            StatusCode::FORBIDDEN,
            jsonrpc_error(
                JsonValue::Null,
                -32000,
                "MCP endpoint is disabled in TinyTop settings (or by --no-mcp).",
            ),
            LATEST_PROTOCOL_VERSION,
            None,
        );
    }

    if let Some(origin) = headers.get(header::ORIGIN) {
        let origin_str = origin.to_str().unwrap_or("");
        if !is_origin_allowed(origin_str, state.allow_remote) {
            return mcp_json_response(
                StatusCode::FORBIDDEN,
                jsonrpc_error(
                    JsonValue::Null,
                    JSONRPC_INVALID_REQUEST,
                    format!("Origin {origin_str:?} is not allowed on loopback MCP endpoint"),
                ),
                LATEST_PROTOCOL_VERSION,
                None,
            );
        }
    }

    let protocol_version = match validate_protocol_version_header(&headers) {
        Ok(version) => version,
        Err(message) => {
            return mcp_json_response(
                StatusCode::BAD_REQUEST,
                jsonrpc_error(JsonValue::Null, JSONRPC_INVALID_REQUEST, message),
                LATEST_PROTOCOL_VERSION,
                None,
            );
        }
    };

    let raw_value: JsonValue = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => {
            return mcp_json_response(
                StatusCode::BAD_REQUEST,
                jsonrpc_error(
                    JsonValue::Null,
                    JSONRPC_PARSE_ERROR,
                    format!("Parse error: {error}"),
                ),
                protocol_version,
                None,
            );
        }
    };

    if let Err(message) = validate_routing_headers(&headers, &raw_value) {
        return mcp_json_response(
            StatusCode::BAD_REQUEST,
            jsonrpc_error(
                raw_value.get("id").cloned().unwrap_or(JsonValue::Null),
                JSONRPC_INVALID_REQUEST,
                message,
            ),
            protocol_version,
            None,
        );
    }

    // `2026-07-28` ETag caching for deterministic list operations.
    let method_name = raw_value
        .get("method")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_string();
    let candidate_etag = static_list_etag(&method_name, protocol_version);
    if let (Some(etag), Some(if_none_match)) = (&candidate_etag, headers.get(header::IF_NONE_MATCH))
        && if_none_match
            .to_str()
            .is_ok_and(|val| val.trim() == etag.as_str())
    {
        let mut not_modified = StatusCode::NOT_MODIFIED.into_response();
        if let Ok(tag_hdr) = HeaderValue::from_str(etag) {
            not_modified.headers_mut().insert(header::ETAG, tag_hdr);
        }
        not_modified.headers_mut().insert(
            MCP_PROTOCOL_VERSION_HEADER,
            HeaderValue::from_static(protocol_version),
        );
        return not_modified;
    }

    let backend = McpBackend::Daemon(Box::new(state));
    match dispatch_json_value(&backend, raw_value, Some(protocol_version)).await {
        DispatchOutcome::Response(response_json, negotiated) => {
            let ver = negotiated.unwrap_or(protocol_version);
            let etag = if response_json.get("error").is_none() {
                static_list_etag(&method_name, ver)
            } else {
                None
            };
            mcp_json_response(StatusCode::OK, response_json, ver, etag)
        }
        DispatchOutcome::Accepted => {
            let mut response = StatusCode::ACCEPTED.into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response.headers_mut().insert(
                MCP_PROTOCOL_VERSION_HEADER,
                HeaderValue::from_static(protocol_version),
            );
            response
        }
    }
}

/// `GET /mcp` — Stateless Streamable HTTP servers return 405 Method Not Allowed
/// when no server-initiated SSE stream is offered (or 403 when MCP is disabled).
pub(crate) async fn handle_get(State(state): State<AppState>) -> Response {
    if !state.is_mcp_enabled() {
        return mcp_json_response(
            StatusCode::FORBIDDEN,
            jsonrpc_error(
                JsonValue::Null,
                -32000,
                "MCP endpoint is disabled in TinyTop settings (or by --no-mcp).",
            ),
            LATEST_PROTOCOL_VERSION,
            None,
        );
    }
    let mut response = (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({
            "error": "Stateless MCP endpoint accepts POST JSON-RPC requests; server-initiated GET SSE streams are not enabled."
        })),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST, DELETE"));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// `DELETE /mcp` — Stateless session teardown acknowledgment (or 403 when disabled).
pub(crate) async fn handle_delete(State(state): State<AppState>) -> Response {
    if !state.is_mcp_enabled() {
        return mcp_json_response(
            StatusCode::FORBIDDEN,
            jsonrpc_error(
                JsonValue::Null,
                -32000,
                "MCP endpoint is disabled in TinyTop settings (or by --no-mcp).",
            ),
            LATEST_PROTOCOL_VERSION,
            None,
        );
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

enum DispatchOutcome {
    Response(JsonValue, Option<&'static str>),
    Accepted,
}

enum McpBackend {
    Daemon(Box<AppState>),
    Standalone {
        collector: Box<tokio::sync::Mutex<NativeCollector>>,
        store: Option<SqliteHistoryStore>,
    },
}

fn attach_stateless_meta(mut result: JsonValue, protocol_version: &'static str) -> JsonValue {
    if protocol_version == "2026-07-28"
        && let Some(obj) = result.as_object_mut()
    {
        obj.insert(
            "_meta".to_string(),
            json!({
                META_PROTOCOL_VERSION_KEY: protocol_version,
                META_SERVER_INFO_KEY: {
                    "name": SERVER_NAME,
                    "title": SERVER_TITLE,
                    "version": product_version()
                }
            }),
        );
    }
    result
}

async fn dispatch_json_value(
    backend: &McpBackend,
    value: JsonValue,
    header_protocol_version: Option<&'static str>,
) -> DispatchOutcome {
    let request: JsonRpcRequest = match serde_json::from_value(value) {
        Ok(req) => req,
        Err(error) => {
            return DispatchOutcome::Response(
                jsonrpc_error(
                    JsonValue::Null,
                    JSONRPC_INVALID_REQUEST,
                    format!("Invalid JSON-RPC request: {error}"),
                ),
                None,
            );
        }
    };

    if request.jsonrpc != "2.0" {
        return DispatchOutcome::Response(
            jsonrpc_error(
                request.id.unwrap_or(JsonValue::Null),
                JSONRPC_INVALID_REQUEST,
                "jsonrpc must be \"2.0\"",
            ),
            None,
        );
    }

    // Notifications omit `id` and expect no JSON-RPC response payload.
    let Some(id) = request.id else {
        return DispatchOutcome::Accepted;
    };

    let params = request.params.unwrap_or_else(|| json!({}));

    // Validate stateless `2026-07-28` per-request `_meta["io.modelcontextprotocol/protocolVersion"]`
    // whenever supplied by the caller.
    let effective_version = if let Some(meta_ver) = params
        .get("_meta")
        .and_then(|m| m.get(META_PROTOCOL_VERSION_KEY))
        .and_then(JsonValue::as_str)
    {
        let Some(matched) = SUPPORTED_PROTOCOL_VERSIONS
            .iter()
            .copied()
            .find(|v| *v == meta_ver)
        else {
            return DispatchOutcome::Response(
                jsonrpc_error(
                    id,
                    JSONRPC_INVALID_PARAMS,
                    format!(
                        "Unsupported protocolVersion {meta_ver:?} in _meta; supported: {}",
                        SUPPORTED_PROTOCOL_VERSIONS.join(", ")
                    ),
                ),
                None,
            );
        };
        matched
    } else {
        header_protocol_version.unwrap_or(LATEST_PROTOCOL_VERSION)
    };

    match request.method.as_str() {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(JsonValue::as_str);
            let negotiated = negotiate_protocol_version(requested);
            let result = json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                    "prompts": { "listChanged": false }
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "title": SERVER_TITLE,
                    "version": product_version()
                },
                "instructions": SERVER_INSTRUCTIONS
            });
            DispatchOutcome::Response(jsonrpc_result(id, result), Some(negotiated))
        }
        "ping" => DispatchOutcome::Response(
            jsonrpc_result(id, attach_stateless_meta(json!({}), effective_version)),
            Some(effective_version),
        ),
        "tools/list" => DispatchOutcome::Response(
            jsonrpc_result(
                id,
                attach_stateless_meta(json!({ "tools": tool_definitions() }), effective_version),
            ),
            Some(effective_version),
        ),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(JsonValue::as_str) else {
                return DispatchOutcome::Response(
                    jsonrpc_error(
                        id,
                        JSONRPC_INVALID_PARAMS,
                        "tools/call requires a string 'name'",
                    ),
                    Some(effective_version),
                );
            };
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let outcome = attach_stateless_meta(
                call_tool(backend, name, &arguments).await,
                effective_version,
            );
            DispatchOutcome::Response(jsonrpc_result(id, outcome), Some(effective_version))
        }
        "resources/list" => DispatchOutcome::Response(
            jsonrpc_result(
                id,
                attach_stateless_meta(
                    json!({ "resources": resource_definitions() }),
                    effective_version,
                ),
            ),
            Some(effective_version),
        ),
        "resources/read" => {
            let Some(uri) = params.get("uri").and_then(JsonValue::as_str) else {
                return DispatchOutcome::Response(
                    jsonrpc_error(
                        id,
                        JSONRPC_INVALID_PARAMS,
                        "resources/read requires a string 'uri'",
                    ),
                    Some(effective_version),
                );
            };
            match read_resource(backend, uri).await {
                Ok(content) => DispatchOutcome::Response(
                    jsonrpc_result(
                        id,
                        attach_stateless_meta(json!({ "contents": [content] }), effective_version),
                    ),
                    Some(effective_version),
                ),
                Err(message) => DispatchOutcome::Response(
                    jsonrpc_error(id, JSONRPC_INVALID_PARAMS, message),
                    Some(effective_version),
                ),
            }
        }
        "prompts/list" => DispatchOutcome::Response(
            jsonrpc_result(
                id,
                attach_stateless_meta(
                    json!({ "prompts": prompt_definitions() }),
                    effective_version,
                ),
            ),
            Some(effective_version),
        ),
        "prompts/get" => {
            let Some(name) = params.get("name").and_then(JsonValue::as_str) else {
                return DispatchOutcome::Response(
                    jsonrpc_error(
                        id,
                        JSONRPC_INVALID_PARAMS,
                        "prompts/get requires a string 'name'",
                    ),
                    Some(effective_version),
                );
            };
            match get_prompt(name) {
                Ok(prompt) => DispatchOutcome::Response(
                    jsonrpc_result(id, attach_stateless_meta(prompt, effective_version)),
                    Some(effective_version),
                ),
                Err(message) => DispatchOutcome::Response(
                    jsonrpc_error(id, JSONRPC_INVALID_PARAMS, message),
                    Some(effective_version),
                ),
            }
        }
        unknown => DispatchOutcome::Response(
            jsonrpc_error(
                id,
                JSONRPC_METHOD_NOT_FOUND,
                format!("Method not found: {unknown}"),
            ),
            Some(effective_version),
        ),
    }
}

fn read_only_annotations() -> JsonValue {
    json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

fn tool_definitions() -> Vec<JsonValue> {
    vec![
        json!({
            "name": "get_system_snapshot",
            "title": "Get Live System Snapshot",
            "description": "Return the latest live workstation telemetry snapshot: host identity, CPU, RAM, swap, load, Disk I/O, Network I/O, GPUs, Linux PSI pressure, thermals, filesystems, top processes, and sampler health.",
            "annotations": read_only_annotations(),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "includeProcesses": {
                        "type": "boolean",
                        "description": "Include top processes list (default: true)"
                    },
                    "includeFilesystems": {
                        "type": "boolean",
                        "description": "Include mounted filesystems list (default: true)"
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_top_processes",
            "title": "Get Top Processes",
            "description": "Return top running processes sorted by CPU or memory (RSS + swap), with optional substring filtering and application-level grouping.",
            "annotations": read_only_annotations(),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sortBy": {
                        "type": "string",
                        "enum": ["cpu", "memory"],
                        "description": "Sort criterion: 'cpu' (default) or 'memory'"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "description": "Maximum rows to return (default: 12)"
                    },
                    "filter": {
                        "type": "string",
                        "description": "Optional case-insensitive command substring filter"
                    },
                    "grouped": {
                        "type": "boolean",
                        "description": "Group multi-process apps by executable name (default: false)"
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_filesystems",
            "title": "Get Filesystems",
            "description": "Return mounted filesystems with capacity, used/available bytes, usage %, and inode usage.",
            "annotations": read_only_annotations(),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "includeSystemMounts": {
                        "type": "boolean",
                        "description": "Include read-only/internal system mounts like /proc, /sys, /snap (default: false)"
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_gpu_status",
            "title": "Get GPU Status",
            "description": "Return detected GPU adapters (busy %, VRAM used/total, temperature, and per-PID GPU usage when available).",
            "annotations": read_only_annotations(),
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_history_points",
            "title": "Get Historical Metrics",
            "description": "Query multi-tier SQLite history points (CPU, RAM, swap, load, Disk/Network I/O) over a recent window.",
            "annotations": read_only_annotations(),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "windowMinutes": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 525600,
                        "description": "Lookback window in minutes (default: 60)"
                    },
                    "source": {
                        "type": "string",
                        "enum": ["auto", "raw", "rollup", "5m", "1h", "archive"],
                        "description": "History tier selector (default: 'auto')"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 2000,
                        "description": "Maximum data points to return (default: 240)"
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_history_sensors",
            "title": "Get Temperature History",
            "description": "Return stored hardware sensor readings (temperatures in °C) over a recent window, oldest first. Empty unless thermals are enabled in Settings. When truncated is true, only the newest readings in the window are returned.",
            "annotations": read_only_annotations(),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "windowMinutes": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 525600,
                        "description": "Lookback window in minutes (default: 60)"
                    },
                    "sensor": {
                        "type": "string",
                        "description": "Exact stableId of one sensor, as listed under sensors in get_system_snapshot"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 2000,
                        "description": "Maximum readings to return (default: 240)"
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_history_markers",
            "title": "Get Timeline Markers",
            "description": "Return timeline events (daemon starts, settings changes, disk pressure/recovery, migrations, and coverage gaps).",
            "annotations": read_only_annotations(),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "windowHours": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 8760,
                        "description": "Lookback window in hours (default: 24)"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 500,
                        "description": "Maximum markers to return (default: 100)"
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_health",
            "title": "Get TinyTop Daemon Health",
            "description": "Return TinyTop version, OS/arch, SQLite coverage, retention tiers, disk-budget pressure, sampler health, alerts, and OpenTelemetry status.",
            "annotations": read_only_annotations(),
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
    ]
}

fn resource_definitions() -> Vec<JsonValue> {
    vec![
        json!({
            "uri": "tinytop://snapshot",
            "name": "live-snapshot",
            "title": "Live Workstation Snapshot",
            "description": "Current live CPU, memory, swap, load, I/O, GPU, filesystem, and process telemetry.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "tinytop://health",
            "name": "daemon-health",
            "title": "TinyTop Daemon Health & Coverage",
            "description": "Runtime identity, sampler health, SQLite schema coverage, disk pressure, alerts, and OTel status.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "tinytop://settings",
            "name": "daemon-settings",
            "title": "Active Daemon Settings",
            "description": "Current secret-free TinyTop daemon configuration (thresholds, retention ladder, thermals, alerts, OTel).",
            "mimeType": "application/json"
        }),
    ]
}

fn prompt_definitions() -> Vec<JsonValue> {
    vec![
        json!({
            "name": "diagnose_performance",
            "title": "Diagnose Workstation Performance",
            "description": "Walk through CPU, RAM, swap, I/O, GPU, top processes, and recent history to explain current system slowdowns."
        }),
        json!({
            "name": "check_disk_health",
            "title": "Check Disk & Storage Health",
            "description": "Inspect mounted filesystems, inode usage, TinyTop DB disk-budget status, and recent disk-pressure markers."
        }),
    ]
}

fn get_prompt(name: &str) -> Result<JsonValue, String> {
    match name {
        "diagnose_performance" => Ok(json!({
            "description": "Diagnose current workstation CPU, memory, swap, I/O, and GPU performance.",
            "messages": [
                {
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": "Use TinyTop tools to diagnose this workstation's current performance: call get_system_snapshot, get_top_processes (by cpu and by memory, grouped=true), get_gpu_status, and get_history_points (windowMinutes=60). Summarize any CPU, RAM/swap, I/O, or GPU bottlenecks and name the top offending apps."
                    }
                }
            ]
        })),
        "check_disk_health" => Ok(json!({
            "description": "Audit filesystem utilization, inodes, and TinyTop storage health.",
            "messages": [
                {
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": "Use TinyTop tools to check disk health: call get_filesystems, get_health, and get_history_markers (windowHours=168). Highlight any volumes above 80% used, high inode utilization, or recent diskPressure events."
                    }
                }
            ]
        })),
        other => Err(format!("Unknown prompt: {other}")),
    }
}

fn tool_ok(summary: String, structured: JsonValue) -> JsonValue {
    let text = if summary.is_empty() {
        serde_json::to_string_pretty(&structured).unwrap_or_else(|_| "{}".to_string())
    } else {
        format!(
            "{summary}\n\n{}",
            serde_json::to_string_pretty(&structured).unwrap_or_else(|_| "{}".to_string())
        )
    };
    json!({
        "content": [
            {
                "type": "text",
                "text": text
            }
        ],
        "structuredContent": structured,
        "isError": false
    })
}

fn tool_err(message: impl Into<String>) -> JsonValue {
    let msg = message.into();
    json!({
        "content": [
            {
                "type": "text",
                "text": msg
            }
        ],
        "isError": true
    })
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// The live snapshot as MCP clients see it. Redacting here, before a tool filters
/// processes by text, keeps a filter from matching what the result hides.
async fn current_snapshot(backend: &McpBackend) -> Result<SystemSnapshot, String> {
    let mut snapshot = live_snapshot(backend).await?;
    if redacts_commands(backend).await? {
        redact_snapshot(&mut snapshot);
    }
    Ok(snapshot)
}

async fn redacts_commands(backend: &McpBackend) -> Result<bool, String> {
    match backend {
        McpBackend::Daemon(state) => Ok(state.interfaces.redacts_commands()),
        McpBackend::Standalone {
            store: Some(store), ..
        } => store
            .get_settings()
            .await
            .map(|settings| settings.redaction_default)
            .map_err(|e| format!("failed to read settings: {e}")),
        McpBackend::Standalone { store: None, .. } => Ok(false),
    }
}

async fn live_snapshot(backend: &McpBackend) -> Result<SystemSnapshot, String> {
    match backend {
        McpBackend::Daemon(state) => {
            if let Some(snap) = state.latest_snapshot.borrow().clone() {
                return Ok((*snap).clone());
            }
            let mut collector = state.collector.lock().await;
            collector
                .collect()
                .map_err(|e| format!("collection failed: {e}"))
        }
        McpBackend::Standalone { collector, .. } => {
            let mut guard = collector.lock().await;
            guard
                .collect()
                .map_err(|e| format!("collection failed: {e}"))
        }
    }
}

async fn current_health(backend: &McpBackend) -> Result<JsonValue, String> {
    match backend {
        McpBackend::Daemon(state) => {
            let settings = state
                .store
                .get_settings()
                .await
                .map_err(|e| format!("failed to read settings: {e}"))?;
            let mut coverage = state
                .store
                .history_coverage(&settings)
                .await
                .map_err(|e| format!("failed to read coverage: {e}"))?;
            let otel = state.otel.lock().await.clone();
            coverage.otel = Some(tinytop_store::HistoryOtelCoverage {
                enabled: otel.enabled,
                endpoint: otel.endpoint,
                interval_sec: otel.interval_sec,
                last_success_ms: otel.last_success_ms,
                last_failure_ms: otel.last_failure_ms,
                failures: otel.failures,
                last_error: otel.last_error,
            });
            coverage.alerts = Some(state.alerts.coverage(&settings.alerts));
            Ok(json!({
                "status": "ok",
                "version": product_version(),
                "runtime": "rust",
                "mode": "daemon",
                "daemon": state.daemon,
                "sampler": state.sampler_health_snapshot(),
                "coverage": coverage,
            }))
        }
        McpBackend::Standalone { store, .. } => {
            let coverage = if let Some(store) = store {
                let settings = store
                    .get_settings()
                    .await
                    .map_err(|e| format!("failed to read settings: {e}"))?;
                Some(
                    store
                        .history_coverage(&settings)
                        .await
                        .map_err(|e| format!("failed to read coverage: {e}"))?,
                )
            } else {
                None
            };
            Ok(json!({
                "status": "ok",
                "version": product_version(),
                "runtime": "rust",
                "mode": "standalone",
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "coverage": coverage,
            }))
        }
    }
}

async fn current_settings(backend: &McpBackend) -> Result<JsonValue, String> {
    let store = match backend {
        McpBackend::Daemon(state) => Some(&state.store),
        McpBackend::Standalone { store, .. } => store.as_ref(),
    };
    let Some(store) = store else {
        return Ok(json!({
            "mode": "standalone",
            "note": "No SQLite database configured; using default collector settings."
        }));
    };
    let settings = store
        .get_settings()
        .await
        .map_err(|e| format!("failed to read settings: {e}"))?;
    serde_json::to_value(settings).map_err(|e| format!("serialization error: {e}"))
}

fn is_system_mount(mount: &str, fs_type: &str) -> bool {
    matches!(
        fs_type,
        "tmpfs"
            | "devtmpfs"
            | "squashfs"
            | "overlay"
            | "proc"
            | "sysfs"
            | "cgroup"
            | "cgroup2"
            | "devpts"
            | "mqueue"
            | "hugetlbfs"
            | "debugfs"
            | "tracefs"
            | "securityfs"
            | "pstore"
            | "autofs"
            | "9p"
    ) || mount.starts_with("/snap/")
        || mount.starts_with("/usr/lib/wsl")
        || mount.starts_with("/mnt/wsl")
        || mount.starts_with("/System/Volumes/VM")
        || mount.starts_with("/System/Volumes/Preboot")
        || mount.starts_with("/System/Volumes/Update")
}

#[derive(Default)]
struct ProcessGroupAccum {
    count: usize,
    cpu_percent: f64,
    memory_percent: f64,
    rss_bytes: u64,
    swap_bytes: u64,
    pids: Vec<u32>,
}

fn process_group_key(command: &str) -> String {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return "unknown".to_string();
    }
    let first = trimmed.split_whitespace().next().unwrap_or(trimmed);
    let base = first.rsplit(['/', '\\']).next().unwrap_or(first);
    base.trim_matches('"').to_string()
}

async fn call_tool(backend: &McpBackend, name: &str, args: &JsonValue) -> JsonValue {
    match name {
        "get_system_snapshot" => {
            let include_processes = args
                .get("includeProcesses")
                .and_then(JsonValue::as_bool)
                .unwrap_or(true);
            let include_filesystems = args
                .get("includeFilesystems")
                .and_then(JsonValue::as_bool)
                .unwrap_or(true);

            let snap = match current_snapshot(backend).await {
                Ok(s) => s,
                Err(err) => return tool_err(err),
            };
            let summary = format!(
                "{} ({}) — CPU {:.1}% ({} cores), RAM {:.1}%, Swap {:.1}%, Load {:.2}",
                snap.identity.hostname,
                snap.identity.platform,
                snap.cpu.usage_percent,
                snap.cpu.cores,
                snap.memory.used_percent,
                snap.swap.used_percent,
                snap.load.one,
            );
            let mut value = match serde_json::to_value(&snap) {
                Ok(v) => v,
                Err(err) => return tool_err(format!("serialization error: {err}")),
            };
            if let Some(obj) = value.as_object_mut() {
                if !include_processes {
                    obj.remove("processes");
                }
                if !include_filesystems {
                    obj.remove("filesystems");
                }
            }
            tool_ok(summary, value)
        }
        "get_top_processes" => {
            let sort_by = args
                .get("sortBy")
                .and_then(JsonValue::as_str)
                .unwrap_or("cpu");
            if !matches!(sort_by, "cpu" | "memory") {
                return tool_err(format!(
                    "sortBy must be 'cpu' or 'memory' (got {sort_by:?})"
                ));
            }
            let limit = args
                .get("limit")
                .and_then(JsonValue::as_u64)
                .unwrap_or(12)
                .clamp(1, 50) as usize;
            let filter = args
                .get("filter")
                .and_then(JsonValue::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty());
            let grouped = args
                .get("grouped")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false);

            let snap = match current_snapshot(backend).await {
                Ok(s) => s,
                Err(err) => return tool_err(err),
            };

            let mut procs: Vec<_> = snap
                .processes
                .into_iter()
                .filter(|p| {
                    filter
                        .as_ref()
                        .is_none_or(|needle| p.command.to_ascii_lowercase().contains(needle))
                })
                .collect();

            if grouped {
                let mut groups: BTreeMap<String, ProcessGroupAccum> = BTreeMap::new();
                for p in procs {
                    let key = process_group_key(&p.command);
                    let entry = groups.entry(key).or_default();
                    entry.count += 1;
                    entry.cpu_percent += p.cpu_percent;
                    entry.memory_percent += p.memory_percent;
                    entry.rss_bytes = entry.rss_bytes.saturating_add(p.rss_bytes);
                    entry.swap_bytes = entry.swap_bytes.saturating_add(p.swap_bytes.unwrap_or(0));
                    entry.pids.push(p.pid);
                }
                let mut rows: Vec<_> = groups
                    .into_iter()
                    .map(|(app, g)| {
                        json!({
                            "app": app,
                            "processCount": g.count,
                            "cpuPercent": (g.cpu_percent * 10.0).round() / 10.0,
                            "memoryPercent": (g.memory_percent * 10.0).round() / 10.0,
                            "rssBytes": g.rss_bytes,
                            "swapBytes": g.swap_bytes,
                            "pids": g.pids,
                        })
                    })
                    .collect();
                rows.sort_by(|a, b| {
                    let key = if sort_by == "memory" {
                        "memoryPercent"
                    } else {
                        "cpuPercent"
                    };
                    let av = a.get(key).and_then(JsonValue::as_f64).unwrap_or(0.0);
                    let bv = b.get(key).and_then(JsonValue::as_f64).unwrap_or(0.0);
                    bv.total_cmp(&av)
                });
                rows.truncate(limit);
                let summary = format!("Top {} grouped apps by {sort_by}", rows.len());
                tool_ok(
                    summary,
                    json!({ "sortBy": sort_by, "grouped": true, "groups": rows }),
                )
            } else {
                procs.sort_by(|a, b| {
                    if sort_by == "memory" {
                        b.rss_bytes
                            .saturating_add(b.swap_bytes.unwrap_or(0))
                            .cmp(&a.rss_bytes.saturating_add(a.swap_bytes.unwrap_or(0)))
                            .then_with(|| b.memory_percent.total_cmp(&a.memory_percent))
                    } else {
                        b.cpu_percent.total_cmp(&a.cpu_percent)
                    }
                });
                procs.truncate(limit);
                let summary = format!("Top {} processes by {sort_by}", procs.len());
                tool_ok(
                    summary,
                    json!({ "sortBy": sort_by, "grouped": false, "processes": procs }),
                )
            }
        }
        "get_filesystems" => {
            let include_system = args
                .get("includeSystemMounts")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false);
            let snap = match current_snapshot(backend).await {
                Ok(s) => s,
                Err(err) => return tool_err(err),
            };
            let total_count = snap.filesystems.len();
            let filtered: Vec<_> = snap
                .filesystems
                .into_iter()
                .filter(|fs| include_system || !is_system_mount(&fs.mount, &fs.fs_type))
                .collect();
            let summary = format!(
                "{} filesystem(s) shown ({} total mounted)",
                filtered.len(),
                total_count
            );
            tool_ok(
                summary,
                json!({
                    "includeSystemMounts": include_system,
                    "totalMounted": total_count,
                    "filesystems": filtered,
                }),
            )
        }
        "get_gpu_status" => {
            let snap = match current_snapshot(backend).await {
                Ok(s) => s,
                Err(err) => return tool_err(err),
            };
            let gpus = snap.gpus;
            let summary = if gpus.is_empty() {
                "No GPU adapters detected on this host.".to_string()
            } else {
                format!("{} GPU adapter(s) detected.", gpus.len())
            };
            tool_ok(summary, json!({ "gpus": gpus }))
        }
        "get_history_points" => {
            let store = match backend {
                McpBackend::Daemon(state) => Some(&state.store),
                McpBackend::Standalone { store, .. } => store.as_ref(),
            };
            let Some(store) = store else {
                return tool_err(
                    "No SQLite history database is open in standalone mode; pass --sqlite <path> or connect to a running TinyTop daemon.",
                );
            };
            let window_minutes = args
                .get("windowMinutes")
                .and_then(JsonValue::as_i64)
                .unwrap_or(60)
                .clamp(1, 525_600);
            let limit = args
                .get("limit")
                .and_then(JsonValue::as_i64)
                .unwrap_or(240)
                .clamp(1, 2000);
            let mode = match args
                .get("source")
                .and_then(JsonValue::as_str)
                .unwrap_or("auto")
            {
                "auto" => HistoryPointMode::Auto,
                "raw" => HistoryPointMode::Raw,
                "rollup" | "1m" => HistoryPointMode::Rollup,
                "5m" => HistoryPointMode::Rollup5m,
                "1h" => HistoryPointMode::Rollup1h,
                "archive" => HistoryPointMode::Archive,
                other => {
                    return tool_err(format!(
                        "Invalid source {other:?}; expected auto, raw, rollup, 5m, 1h, or archive"
                    ));
                }
            };
            let now = now_epoch_ms();
            let since_ms = now.saturating_sub(window_minutes.saturating_mul(60_000));
            let query = HistoryPointsQuery {
                since_ms: Some(since_ms),
                until_ms: Some(now),
                limit: Some(limit),
                source: mode,
            };
            let settings = match store.get_settings().await {
                Ok(s) => s,
                Err(err) => return tool_err(format!("failed to read settings: {err}")),
            };
            let resolved = resolve_history_point_source_with_poll(
                &settings.retention_ladder,
                settings.poll_interval_ms,
                now,
                query,
            );
            let points = match store
                .read_history_points(HistoryPointsQuery {
                    source: resolved,
                    ..query
                })
                .await
            {
                Ok(p) => p,
                Err(err) => return tool_err(format!("failed to read history points: {err}")),
            };
            let summary = format!(
                "Returned {} history point(s) over {}m from tier '{}'",
                points.len(),
                window_minutes,
                resolved.as_str()
            );
            tool_ok(
                summary,
                json!({
                    "windowMinutes": window_minutes,
                    "source": resolved.as_str(),
                    "resolutionMs": resolved.resolution_ms(settings.poll_interval_ms),
                    "pointCount": points.len(),
                    "points": points,
                }),
            )
        }
        "get_history_sensors" => {
            let store = match backend {
                McpBackend::Daemon(state) => Some(&state.store),
                McpBackend::Standalone { store, .. } => store.as_ref(),
            };
            let Some(store) = store else {
                return tool_err("No SQLite history database is open in standalone mode.");
            };
            let window_minutes = args
                .get("windowMinutes")
                .and_then(JsonValue::as_i64)
                .unwrap_or(60)
                .clamp(1, 525_600);
            let limit = args
                .get("limit")
                .and_then(JsonValue::as_i64)
                .unwrap_or(240)
                .clamp(1, 2000);
            let sensor = args.get("sensor").and_then(JsonValue::as_str);
            let now = now_epoch_ms();
            // One reading past the limit tells whether the window held more.
            let query = HistoryQuery {
                since_ms: Some(now.saturating_sub(window_minutes.saturating_mul(60_000))),
                until_ms: Some(now),
                limit: Some(limit.saturating_add(1)),
            };
            let mut readings = match store.read_history_sensors(query, sensor).await {
                Ok(readings) => readings,
                Err(err) => return tool_err(format!("failed to read sensor history: {err}")),
            };
            let truncated = i64::try_from(readings.len()).unwrap_or(i64::MAX) > limit;
            if truncated {
                readings.remove(0);
            }
            let summary = format!(
                "Returned {} sensor reading(s) over {window_minutes}m",
                readings.len()
            );
            tool_ok(
                summary,
                json!({
                    "windowMinutes": window_minutes,
                    "readingCount": readings.len(),
                    "truncated": truncated,
                    "readings": readings,
                }),
            )
        }
        "get_history_markers" => {
            let store = match backend {
                McpBackend::Daemon(state) => Some(&state.store),
                McpBackend::Standalone { store, .. } => store.as_ref(),
            };
            let Some(store) = store else {
                return tool_err("No SQLite history database is open in standalone mode.");
            };
            let window_hours = args
                .get("windowHours")
                .and_then(JsonValue::as_i64)
                .unwrap_or(24)
                .clamp(1, 8760);
            let limit = args
                .get("limit")
                .and_then(JsonValue::as_i64)
                .unwrap_or(100)
                .clamp(1, 500);
            let now = now_epoch_ms();
            let since_ms = now.saturating_sub(window_hours.saturating_mul(3_600_000));
            let markers = match store
                .read_history_markers(
                    HistoryQuery {
                        since_ms: Some(since_ms),
                        until_ms: Some(now),
                        limit: Some(limit),
                    },
                    60_000,
                )
                .await
            {
                Ok(m) => m,
                Err(err) => return tool_err(format!("failed to read history markers: {err}")),
            };
            let summary = format!(
                "Returned {} timeline marker(s) over the last {}h",
                markers.len(),
                window_hours
            );
            tool_ok(
                summary,
                json!({
                    "windowHours": window_hours,
                    "markers": markers,
                }),
            )
        }
        "get_health" => match current_health(backend).await {
            Ok(health) => tool_ok(format!("TinyTop v{} healthy", product_version()), health),
            Err(err) => tool_err(err),
        },
        unknown => tool_err(format!("Unknown tool: {unknown}")),
    }
}

async fn read_resource(backend: &McpBackend, uri: &str) -> Result<JsonValue, String> {
    let payload = match uri {
        "tinytop://snapshot" => {
            let snap = current_snapshot(backend).await?;
            serde_json::to_value(snap).map_err(|e| format!("serialization error: {e}"))?
        }
        "tinytop://health" => current_health(backend).await?,
        "tinytop://settings" => current_settings(backend).await?,
        other => return Err(format!("Unknown resource URI: {other}")),
    };
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string());
    Ok(json!({
        "uri": uri,
        "mimeType": "application/json",
        "text": text,
    }))
}

#[derive(Debug, Clone)]
pub struct StdioOptions {
    pub daemon_url: Option<String>,
    pub sqlite_url: Option<String>,
    pub standalone: bool,
}

/// Runs the newline-delimited JSON-RPC 2.0 MCP server over stdin/stdout.
pub async fn run_stdio(options: StdioOptions) -> Result<(), Box<dyn std::error::Error>> {
    let http_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;

    let live_mcp_url = if options.standalone {
        None
    } else if let Some(base) = options.daemon_url.as_deref() {
        let base_trimmed = base.trim_end_matches('/');
        if probe_tinytop_daemon(&http_client, base_trimmed).await {
            Some(format!("{base_trimmed}/mcp"))
        } else {
            eprintln!(
                "tinytop mcp: daemon at {base_trimmed} is unreachable; falling back to standalone local collector"
            );
            None
        }
    } else {
        None
    };

    let standalone_backend = if live_mcp_url.is_none() {
        let store = match options.sqlite_url.as_deref() {
            Some(url) => match SqliteHistoryStore::connect(url).await {
                Ok(store) => Some(store),
                Err(error) => {
                    eprintln!(
                        "tinytop mcp: could not open SQLite store ({error}); history tools unavailable"
                    );
                    None
                }
            },
            None => None,
        };
        Some(McpBackend::Standalone {
            collector: Box::new(tokio::sync::Mutex::new(NativeCollector::default())),
            store,
        })
    } else {
        None
    };

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut line = String::new();

    loop {
        line.clear();
        let bytes = reader.read_line(&mut line)?;
        if bytes == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let response_opt = if let Some(mcp_url) = live_mcp_url.as_deref() {
            forward_stdio_line(&http_client, mcp_url, trimmed).await
        } else if let Some(backend) = standalone_backend.as_ref() {
            match serde_json::from_str::<JsonValue>(trimmed) {
                Ok(value) => match dispatch_json_value(backend, value, None).await {
                    DispatchOutcome::Response(resp, _) => Some(resp),
                    DispatchOutcome::Accepted => None,
                },
                Err(error) => Some(jsonrpc_error(
                    JsonValue::Null,
                    JSONRPC_PARSE_ERROR,
                    format!("Parse error: {error}"),
                )),
            }
        } else {
            None
        };

        if let Some(response) = response_opt {
            serde_json::to_writer(&mut writer, &response)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }

    if let Some(McpBackend::Standalone {
        store: Some(store), ..
    }) = standalone_backend
    {
        let _ = store.close().await;
    }

    Ok(())
}

async fn probe_tinytop_daemon(client: &reqwest::Client, base_url: &str) -> bool {
    let url = format!("{base_url}/api/version");
    let Ok(resp) = client
        .get(&url)
        .timeout(Duration::from_millis(800))
        .send()
        .await
    else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let Ok(bytes) = resp.bytes().await else {
        return false;
    };
    let Ok(body) = serde_json::from_slice::<JsonValue>(&bytes) else {
        return false;
    };
    body.get("app").and_then(JsonValue::as_str) == Some("tinytop")
}

async fn forward_stdio_line(
    client: &reqwest::Client,
    mcp_url: &str,
    line: &str,
) -> Option<JsonValue> {
    let parsed: JsonValue = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(error) => {
            return Some(jsonrpc_error(
                JsonValue::Null,
                JSONRPC_PARSE_ERROR,
                format!("Parse error: {error}"),
            ));
        }
    };
    let request_id = parsed.get("id").cloned();
    let method_hdr = parsed.get("method").and_then(JsonValue::as_str);
    let name_hdr = parsed.pointer("/params/name").and_then(JsonValue::as_str);
    let proto_ver = parsed
        .pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion")
        .and_then(JsonValue::as_str)
        .unwrap_or(LATEST_PROTOCOL_VERSION);

    let mut req_builder = client
        .post(mcp_url)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header(MCP_PROTOCOL_VERSION_HEADER, proto_ver);
    if let Some(m) = method_hdr {
        req_builder = req_builder.header(MCP_METHOD_HEADER, m);
    }
    if let Some(n) = name_hdr {
        req_builder = req_builder.header(MCP_NAME_HEADER, n);
    }

    let resp = match req_builder.body(line.to_string()).send().await {
        Ok(r) => r,
        Err(error) => {
            return request_id.map(|id| {
                jsonrpc_error(
                    id,
                    JSONRPC_INTERNAL_ERROR,
                    format!("Failed to reach TinyTop daemon at {mcp_url}: {error}"),
                )
            });
        }
    };

    if resp.status() == StatusCode::ACCEPTED {
        return None;
    }

    match resp.bytes().await {
        Ok(bytes) => match serde_json::from_slice::<JsonValue>(&bytes) {
            Ok(json_body) => Some(json_body),
            Err(error) => request_id.map(|id| {
                jsonrpc_error(
                    id,
                    JSONRPC_INTERNAL_ERROR,
                    format!("Invalid JSON response from TinyTop daemon: {error}"),
                )
            }),
        },
        Err(error) => request_id.map(|id| {
            jsonrpc_error(
                id,
                JSONRPC_INTERNAL_ERROR,
                format!("Failed to read response from TinyTop daemon: {error}"),
            )
        }),
    }
}

/// Ensures every tool schema has an object `inputSchema` (used by tests).
#[cfg(test)]
fn _schema_is_object(tool: &JsonValue) -> bool {
    tool.get("inputSchema")
        .and_then(JsonValue::as_object)
        .and_then(|o| o.get("type"))
        .and_then(JsonValue::as_str)
        == Some("object")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_guard_allows_only_loopback_unless_remote_enabled() {
        assert!(is_origin_allowed("http://127.0.0.1:4274", false));
        assert!(is_origin_allowed("http://localhost:3000", false));
        assert!(is_origin_allowed("https://localhost", false));
        assert!(is_origin_allowed("http://[::1]:4274", false));
        assert!(!is_origin_allowed("https://evil.example", false));
        assert!(!is_origin_allowed("http://127.0.0.1.evil.example", false));
        assert!(!is_origin_allowed("http://localhost@evil.example", false));
        assert!(!is_origin_allowed("null", false));
        assert!(!is_origin_allowed("", false));
        assert!(is_origin_allowed("https://dashboard.internal", true));
    }

    #[test]
    fn protocol_version_negotiation_supports_latest_and_prior_specs() {
        assert_eq!(negotiate_protocol_version(Some("2026-07-28")), "2026-07-28");
        assert_eq!(negotiate_protocol_version(Some("2025-11-25")), "2025-11-25");
        assert_eq!(negotiate_protocol_version(Some("2025-06-18")), "2025-06-18");
        assert_eq!(negotiate_protocol_version(Some("2025-03-26")), "2025-03-26");
        assert_eq!(negotiate_protocol_version(Some("2024-11-05")), "2024-11-05");
        assert_eq!(
            negotiate_protocol_version(Some("2099-01-01")),
            LATEST_PROTOCOL_VERSION
        );
        assert_eq!(negotiate_protocol_version(None), LATEST_PROTOCOL_VERSION);
    }

    #[tokio::test]
    async fn stateless_2026_07_28_works_without_initialize_and_validates_meta_version() {
        let backend = McpBackend::Standalone {
            collector: Box::new(tokio::sync::Mutex::new(NativeCollector::default())),
            store: None,
        };

        // Direct stateless tools/list with 2026-07-28 _meta (no initialize handshake needed)
        let list = dispatch_json_value(
            &backend,
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/list",
                "params": {
                    "_meta": {
                        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1.0" }
                    }
                }
            }),
            Some("2026-07-28"),
        )
        .await;
        let DispatchOutcome::Response(list_body, ver) = list else {
            panic!("expected tools/list response");
        };
        assert_eq!(ver, Some("2026-07-28"));
        assert_eq!(
            list_body
                .pointer("/result/_meta/io.modelcontextprotocol~1protocolVersion")
                .and_then(JsonValue::as_str),
            Some("2026-07-28")
        );
        assert_eq!(
            list_body
                .pointer("/result/_meta/io.modelcontextprotocol~1serverInfo/name")
                .and_then(JsonValue::as_str),
            Some("tinytop")
        );

        // Unsupported protocolVersion in _meta is rejected cleanly
        let bad = dispatch_json_value(
            &backend,
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/list",
                "params": {
                    "_meta": {
                        "io.modelcontextprotocol/protocolVersion": "1999-01-01"
                    }
                }
            }),
            Some("2026-07-28"),
        )
        .await;
        let DispatchOutcome::Response(bad_body, _) = bad else {
            panic!("expected error response");
        };
        assert_eq!(
            bad_body.pointer("/error/code").and_then(JsonValue::as_i64),
            Some(JSONRPC_INVALID_PARAMS)
        );
    }

    #[test]
    fn all_tool_definitions_have_valid_schemas_and_read_only_annotations() {
        let tools = tool_definitions();
        assert_eq!(tools.len(), 8);
        for tool in &tools {
            assert!(_schema_is_object(tool), "invalid schema for {tool}");
            assert_eq!(
                tool.pointer("/annotations/readOnlyHint")
                    .and_then(JsonValue::as_bool),
                Some(true)
            );
            assert_eq!(
                tool.pointer("/annotations/destructiveHint")
                    .and_then(JsonValue::as_bool),
                Some(false)
            );
        }
    }

    #[tokio::test]
    async fn sensor_history_tool_returns_stored_readings_and_says_when_it_truncates() {
        // Break caught: stored temperatures are unreachable over MCP.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        let mut snapshot = NativeCollector::default().collect().expect("snapshot");
        let now = now_epoch_ms();
        for (age_ms, value) in [(3_000, 50.0), (2_000, 55.0), (1_000, 60.0)] {
            snapshot.sensors = vec![tinytop_types::SensorReading {
                stable_id: "hwmon-coretemp-0-temp1".to_string(),
                chip: "coretemp".to_string(),
                kind: tinytop_types::SensorKind::Temp,
                label: "Package id 0".to_string(),
                value,
                max: None,
                crit: None,
            }];
            store
                .insert_snapshot(now - age_ms, &snapshot)
                .await
                .expect("thermal sample");
        }
        let backend = McpBackend::Standalone {
            collector: Box::new(tokio::sync::Mutex::new(NativeCollector::default())),
            store: Some(store),
        };

        let all = call_tool(&backend, "get_history_sensors", &json!({})).await;
        assert_eq!(all["isError"], false, "{all}");
        let result = &all["structuredContent"];
        assert_eq!(result["readingCount"], 3);
        assert_eq!(result["truncated"], false);
        assert_eq!(result["readings"][0]["value"], 50.0);
        assert_eq!(result["readings"][2]["stableId"], "hwmon-coretemp-0-temp1");

        let newest = call_tool(&backend, "get_history_sensors", &json!({ "limit": 1 })).await;
        let result = &newest["structuredContent"];
        assert_eq!(result["readingCount"], 1);
        assert_eq!(result["truncated"], true);
        assert_eq!(result["readings"][0]["value"], 60.0);
    }

    #[tokio::test]
    async fn standalone_mcp_dispatcher_serves_initialize_tools_resources_and_prompts() {
        let backend = McpBackend::Standalone {
            collector: Box::new(tokio::sync::Mutex::new(NativeCollector::default())),
            store: None,
        };

        // initialize
        let init = dispatch_json_value(
            &backend,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "clientInfo": { "name": "test-client", "version": "1.0" },
                    "capabilities": {}
                }
            }),
            None,
        )
        .await;
        let DispatchOutcome::Response(init_body, negotiated) = init else {
            panic!("expected initialize response");
        };
        assert_eq!(negotiated, Some("2025-11-25"));
        assert_eq!(
            init_body
                .pointer("/result/protocolVersion")
                .and_then(JsonValue::as_str),
            Some("2025-11-25")
        );
        assert_eq!(
            init_body
                .pointer("/result/serverInfo/name")
                .and_then(JsonValue::as_str),
            Some("tinytop")
        );

        // notifications/initialized -> Accepted (no body)
        let notif = dispatch_json_value(
            &backend,
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }),
            None,
        )
        .await;
        assert!(matches!(notif, DispatchOutcome::Accepted));

        // tools/call get_system_snapshot -> structuredContent + content
        let call = dispatch_json_value(
            &backend,
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "get_system_snapshot",
                    "arguments": { "includeProcesses": false }
                }
            }),
            None,
        )
        .await;
        let DispatchOutcome::Response(call_body, _) = call else {
            panic!("expected tool call response");
        };
        assert_eq!(
            call_body
                .pointer("/result/isError")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        assert!(
            call_body
                .pointer("/result/structuredContent/cpu/cores")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0)
                >= 1
        );
        assert!(
            call_body
                .pointer("/result/structuredContent/processes")
                .is_none()
        );

        // resources/read tinytop://snapshot
        let res = dispatch_json_value(
            &backend,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "resources/read",
                "params": { "uri": "tinytop://snapshot" }
            }),
            None,
        )
        .await;
        let DispatchOutcome::Response(res_body, _) = res else {
            panic!("expected resource response");
        };
        assert_eq!(
            res_body
                .pointer("/result/contents/0/mimeType")
                .and_then(JsonValue::as_str),
            Some("application/json")
        );

        // prompts/get diagnose_performance
        let prompt = dispatch_json_value(
            &backend,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "prompts/get",
                "params": { "name": "diagnose_performance" }
            }),
            None,
        )
        .await;
        let DispatchOutcome::Response(prompt_body, _) = prompt else {
            panic!("expected prompt response");
        };
        assert!(
            prompt_body
                .pointer("/result/messages/0/content/text")
                .is_some()
        );
    }
}
