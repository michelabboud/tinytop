//! `Host` and `Origin` checks for the HTTP listener (ADR 0044).
//!
//! The daemon listens on loopback and answers reads without a login, so it has
//! to be sure a browser was really pointed at this machine. A request must name
//! a loopback host, or one the operator listed, in `Host`; a request that
//! changes something and carries an `Origin` must come from one too.

use std::net::IpAddr;

use axum::http::{HeaderMap, HeaderName, Method, header};

#[derive(Debug, Clone, Default)]
pub(crate) struct HostGuard {
    allow_any: bool,
    allowed_hosts: Vec<String>,
}

impl HostGuard {
    pub(crate) fn new(allow_remote: bool, allowed_hosts: Vec<String>) -> Self {
        Self {
            allow_any: allow_remote,
            allowed_hosts,
        }
    }

    pub(crate) fn permits(&self, method: &Method, headers: &HeaderMap) -> bool {
        if self.allow_any {
            return true;
        }
        if !all_values(headers, header::HOST, |value| self.is_allowed_host(value)) {
            return false;
        }
        matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
            || all_values(headers, header::ORIGIN, |value| {
                self.is_allowed_origin(value)
            })
    }

    fn is_allowed_host(&self, authority: &str) -> bool {
        host_name(authority).is_some_and(|name| self.is_allowed_name(name))
    }

    fn is_allowed_origin(&self, origin: &str) -> bool {
        let origin = origin.trim();
        origin
            .strip_prefix("http://")
            .or_else(|| origin.strip_prefix("https://"))
            .is_some_and(|authority| self.is_allowed_host(authority))
    }

    fn is_allowed_name(&self, name: &str) -> bool {
        name.eq_ignore_ascii_case("localhost")
            || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
            || self
                .allowed_hosts
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(name))
    }
}

/// True when every value of `name` passes. A header that is absent passes:
/// browsers always send `Host`, and send `Origin` with any cross-site write.
fn all_values(headers: &HeaderMap, name: HeaderName, check: impl Fn(&str) -> bool) -> bool {
    headers
        .get_all(name)
        .iter()
        .all(|value| value.to_str().is_ok_and(&check))
}

/// The name part of `name`, `name:port`, `[v6]` or `[v6]:port`.
fn host_name(authority: &str) -> Option<&str> {
    let authority = authority.trim();
    let (name, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (name, suffix) = rest.split_once(']')?;
        (
            name,
            suffix
                .strip_prefix(':')
                .or(suffix.is_empty().then_some("0")),
        )
    } else {
        match authority.split_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (authority, Some("0")),
        }
    };
    let port = port?;
    (!name.is_empty() && !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(name)
}

/// Parses the comma-separated `TINYTOP_ALLOWED_HOSTS` value or one
/// `--allowed-host` argument into host names.
pub(crate) fn parse_allowed_hosts(source: &str, raw: &str) -> Result<Vec<String>, String> {
    raw.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let valid = entry.parse::<IpAddr>().is_ok()
                || entry
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));
            if valid {
                Ok(entry.to_ascii_lowercase())
            } else {
                Err(format!(
                    "{source} takes host names without a scheme, port or wildcard (got {entry:?})"
                ))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(host: Option<&str>, origin: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in [(header::HOST, host), (header::ORIGIN, origin)] {
            if let Some(value) = value {
                headers.insert(name, HeaderValue::from_str(value).expect("header value"));
            }
        }
        headers
    }

    #[test]
    fn loopback_hosts_pass_and_every_other_host_is_refused() {
        let guard = HostGuard::default();
        for host in [
            "localhost",
            "localhost:4274",
            "LOCALHOST:1",
            "127.0.0.1:4274",
            "127.0.0.2",
            "[::1]:4274",
            "[::1]",
        ] {
            assert!(
                guard.permits(&Method::GET, &headers(Some(host), None)),
                "{host} should pass"
            );
        }
        for host in [
            "dashboard.example:4274",
            "dashboard.example",
            "localhost.dashboard.example",
            "0.0.0.0:4274",
            "[::]:4274",
            "10.0.0.5",
            "127.0.0.1:abc",
            "[::1]x",
            "localhost:",
            "",
        ] {
            assert!(
                !guard.permits(&Method::GET, &headers(Some(host), None)),
                "{host:?} should be refused"
            );
        }
        assert!(guard.permits(&Method::GET, &headers(None, None)));
    }

    #[test]
    fn a_second_host_header_cannot_hide_behind_a_loopback_one() {
        let mut headers = headers(Some("localhost"), None);
        headers.append(header::HOST, HeaderValue::from_static("dashboard.example"));
        assert!(!HostGuard::default().permits(&Method::GET, &headers));
    }

    #[test]
    fn origin_is_checked_on_writes_only() {
        let guard = HostGuard::default();
        let foreign = headers(Some("localhost:4274"), Some("https://dashboard.example"));
        assert!(guard.permits(&Method::GET, &foreign));
        for method in [Method::PUT, Method::POST, Method::DELETE] {
            assert!(!guard.permits(&method, &foreign), "{method}");
            for origin in [
                "http://localhost:4274",
                "http://127.0.0.1:4274",
                "http://[::1]:4274",
            ] {
                assert!(
                    guard.permits(&method, &headers(Some("localhost:4274"), Some(origin))),
                    "{method} {origin}"
                );
            }
            assert!(!guard.permits(&method, &headers(Some("localhost:4274"), Some("null"))));
        }
    }

    #[test]
    fn listed_hosts_pass_for_host_and_origin() {
        let guard = HostGuard::new(
            false,
            parse_allowed_hosts("TINYTOP_ALLOWED_HOSTS", " Mon.Example , fd7a::1 ").expect("hosts"),
        );
        for (host, origin) in [
            ("mon.example", "https://mon.example"),
            ("MON.example:8443", "https://mon.example:8443"),
            ("[fd7a::1]:4274", "http://[fd7a::1]:4274"),
        ] {
            assert!(
                guard.permits(&Method::PUT, &headers(Some(host), Some(origin))),
                "{host}"
            );
        }
        assert!(!guard.permits(&Method::GET, &headers(Some("other.example"), None)));
    }

    #[test]
    fn allow_remote_skips_both_checks() {
        let guard = HostGuard::new(true, Vec::new());
        let request = headers(Some("nas.example:4274"), Some("http://nas.example:4274"));
        assert!(guard.permits(&Method::PUT, &request));
    }

    #[test]
    fn allowed_hosts_refuse_urls_ports_and_wildcards() {
        for raw in ["https://mon.example", "mon.example:443", "*.example", "a b"] {
            let error = parse_allowed_hosts("--allowed-host", raw).expect_err(raw);
            assert!(
                error.starts_with("--allowed-host takes host names"),
                "{error}"
            );
        }
        assert!(
            parse_allowed_hosts("--allowed-host", "")
                .expect("empty")
                .is_empty()
        );
    }
}
