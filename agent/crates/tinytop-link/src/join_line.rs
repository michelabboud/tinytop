//! The one line a person copies from the hub to a machine.
//!
//! `tth1,<host>,<port>,<trust>,<code>`
//!
//! Commas instead of a URL, so it needs no quoting in any shell, and an IPv6
//! address needs no brackets. `<trust>` is the SHA-256 of the hub's certificate
//! authority, or `public` for a hub with an ordinary public certificate.

use std::{fmt, str::FromStr};

use crate::{hex_to_32, to_hex};

const PREFIX: &str = "tth1";
const PUBLIC: &str = "public";
const MAX_HOST_CHARS: usize = 253;
const MIN_CODE_CHARS: usize = 16;
const MAX_CODE_CHARS: usize = 128;

/// How a machine knows it is talking to the right hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// SHA-256 of the hub's own certificate authority.
    Pinned([u8; 32]),
    /// An ordinary certificate, checked against the web's authorities.
    Public,
}

#[derive(Clone, PartialEq, Eq)]
pub struct JoinLine {
    pub host: String,
    pub port: u16,
    pub trust: Trust,
    /// Works once, for a short time. Never log it.
    pub code: String,
}

/// Leaves the code out, so a stray `{:?}` can't put it in a log.
impl fmt::Debug for JoinLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("JoinLine")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("trust", &self.trust)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinLineError {
    NotAJoinLine,
    NewerVersion,
    WrongPartCount,
    BadHost,
    BadPort,
    BadTrust,
    BadCode,
}

impl fmt::Display for JoinLineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NotAJoinLine => "this is not a join line: it should start with tth1,",
            Self::NewerVersion => "this join line is from a newer hub: update tinytop first",
            Self::WrongPartCount => "the join line is incomplete: copy the whole line",
            Self::BadHost => "the join line's hub address is not valid",
            Self::BadPort => "the join line's port is not valid",
            Self::BadTrust => "the join line's certificate fingerprint is not valid",
            Self::BadCode => "the join line's code is not valid",
        })
    }
}

impl std::error::Error for JoinLineError {}

/// A host name or an IP address without brackets. Strict, because it ends up in
/// a URL.
pub fn is_valid_host(host: &str) -> bool {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    !host.is_empty()
        && host.len() <= MAX_HOST_CHARS
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        })
}

impl fmt::Display for JoinLine {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let trust = match &self.trust {
            Trust::Pinned(pin) => to_hex(pin),
            Trust::Public => PUBLIC.to_string(),
        };
        write!(
            formatter,
            "{PREFIX},{},{},{trust},{}",
            self.host, self.port, self.code
        )
    }
}

impl FromStr for JoinLine {
    type Err = JoinLineError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.trim().split(',');
        let prefix = parts.next().unwrap_or_default();
        if prefix != PREFIX {
            let is_other_version = prefix
                .strip_prefix("tth")
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
            return Err(if is_other_version {
                JoinLineError::NewerVersion
            } else {
                JoinLineError::NotAJoinLine
            });
        }
        let (Some(host), Some(port), Some(trust), Some(code), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return Err(JoinLineError::WrongPartCount);
        };
        if !is_valid_host(host) {
            return Err(JoinLineError::BadHost);
        }
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or(JoinLineError::BadPort)?;
        let trust = if trust == PUBLIC {
            Trust::Public
        } else {
            Trust::Pinned(hex_to_32(trust).ok_or(JoinLineError::BadTrust)?)
        };
        let code_ok = (MIN_CODE_CHARS..=MAX_CODE_CHARS).contains(&code.len())
            && code.bytes().all(|byte| byte.is_ascii_alphanumeric());
        if !code_ok {
            return Err(JoinLineError::BadCode);
        }
        Ok(Self {
            host: host.to_string(),
            port,
            trust,
            code: code.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(host: &str, trust: Trust) -> JoinLine {
        JoinLine {
            host: host.to_string(),
            port: 4280,
            trust,
            code: "0123456789abcdef0123456789abcdef".to_string(),
        }
    }

    #[test]
    fn round_trips_names_and_both_address_families() {
        for host in ["192.168.1.10", "fd00::1", "hub.example.com", "nas"] {
            for trust in [Trust::Public, Trust::Pinned([7; 32])] {
                let original = line(host, trust);
                assert_eq!(original.to_string().parse(), Ok(original));
            }
        }
    }

    #[test]
    fn needs_no_shell_quoting() {
        let text = line("fd00::1", Trust::Pinned([7; 32])).to_string();
        assert!(
            text.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b",.:-_".contains(&byte))
        );
    }

    #[test]
    fn a_pasted_line_may_carry_spaces_around_it() {
        let original = line("nas", Trust::Public);
        assert_eq!(format!("  {original}\n").parse(), Ok(original));
    }

    #[test]
    fn says_what_is_wrong() {
        let good = line("nas", Trust::Public).to_string();
        let code = "0123456789abcdef0123456789abcdef";
        for (text, expected) in [
            ("", JoinLineError::NotAJoinLine),
            ("hello", JoinLineError::NotAJoinLine),
            ("tth2,nas,4280,public,x", JoinLineError::NewerVersion),
            ("tth1,nas,4280,public", JoinLineError::WrongPartCount),
            (&format!("{good},more"), JoinLineError::WrongPartCount),
            (&format!("tth1,,4280,public,{code}"), JoinLineError::BadHost),
            (
                &format!("tth1,a/b,4280,public,{code}"),
                JoinLineError::BadHost,
            ),
            (
                &format!("tth1,a@b,4280,public,{code}"),
                JoinLineError::BadHost,
            ),
            (&format!("tth1,nas,0,public,{code}"), JoinLineError::BadPort),
            (
                &format!("tth1,nas,70000,public,{code}"),
                JoinLineError::BadPort,
            ),
            (
                &format!("tth1,nas,4280,abc,{code}"),
                JoinLineError::BadTrust,
            ),
            ("tth1,nas,4280,public,short", JoinLineError::BadCode),
        ] {
            assert_eq!(text.parse::<JoinLine>(), Err(expected), "{text}");
        }
    }

    #[test]
    fn debug_output_leaves_the_code_out() {
        let line = line("nas", Trust::Public);
        assert!(!format!("{line:?}").contains(&line.code));
    }
}
