//! How a machine running tinytop and a tinytop hub talk to each other.
//!
//! The machine always calls the hub, never the other way round. It joins once
//! with a [`JoinLine`], receives a token, and from then on posts a [`Batch`]
//! every few seconds. The hub's [`BatchReply`] says how often to send and which
//! minute of history it wants next. It can ask for nothing else.
//!
//! Telemetry types ignore unknown fields so either side can be newer.
//! The opt-in [PackWatch](packwatch) protocol negotiates a closed schema.
//! None of them has a field for a command line, a file path of tinytop, or a
//! setting: data that must stay on the machine has nowhere to go.

#![cfg_attr(not(windows), forbid(unsafe_code))]
#![deny(unsafe_code)]

pub mod join_line;
pub mod limits;
pub mod packwatch;
pub mod wire;

#[cfg(feature = "client")]
pub mod client;
#[cfg(feature = "discover")]
mod discover;
#[cfg(feature = "client")]
pub mod sender;
#[cfg(feature = "client")]
pub mod state;
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "Win32 credential access requires native handles and security descriptors"
)]
pub mod windows_private;

pub use join_line::{JoinLine, JoinLineError, Trust};
pub use wire::*;

/// What a hub announces itself as on the local network, if its owner wants that.
pub const DISCOVERY_SERVICE: &str = "_tinytop-hub._tcp.local.";
/// Holds [`discovery_pin`].
pub const DISCOVERY_PIN: &str = "pin";

/// The first part of a hub's fingerprint: enough to tell hubs apart. It proves
/// nothing, so the certificate is still checked in full.
pub fn discovery_pin(pin: &str) -> &str {
    pin.get(..16).unwrap_or(pin)
}

/// SHA-256 of some bytes.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).into()
}

/// Lower-case hexadecimal.
pub fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

/// Digits of the hash that marks a shortened text.
#[cfg(feature = "client")]
const FITTING_MARK_CHARS: usize = 12;

/// The text itself, or a shorter one that is still different for every long text.
/// The hub refuses a whole report over one text that is too long.
#[cfg(feature = "client")]
pub(crate) fn fitting(text: String, most_bytes: usize) -> String {
    if text.len() <= most_bytes && !text.chars().any(is_deceptive) {
        return text;
    }
    let mut mark = to_hex(&sha256(text.as_bytes()));
    mark.truncate(FITTING_MARK_CHARS);
    let mut short: String = text.chars().filter(|char| !is_deceptive(*char)).collect();
    let mut end = short.len().min(most_bytes.saturating_sub(mark.len() + 1));
    while !short.is_char_boundary(end) {
        end -= 1;
    }
    short.truncate(end);
    format!("{short}~{mark}")
}

/// Bytes from hexadecimal digits, or `None` if the text is anything else.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[high, low]| {
            let high = char::from(high).to_digit(16)?;
            let low = char::from(low).to_digit(16)?;
            u8::try_from(high * 16 + low).ok()
        })
        .collect()
}

/// Exactly 32 bytes from 64 hexadecimal digits, or `None`.
pub fn hex_to_32(text: &str) -> Option<[u8; 32]> {
    from_hex(text)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips_and_refuses_anything_else() {
        let digest = sha256(b"tinytop");
        assert_eq!(hex_to_32(&to_hex(&digest)), Some(digest));
        assert_eq!(hex_to_32(""), None);
        assert_eq!(hex_to_32(&"g".repeat(64)), None);
        assert_eq!(hex_to_32(&"a".repeat(63)), None);
        // A multi-byte character must be refused, not split.
        assert_eq!(hex_to_32(&"é".repeat(32)), None);
    }
}
