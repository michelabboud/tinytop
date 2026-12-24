//! What a joined machine remembers: one small file that only its owner can read.
//!
//! It is never stored in tinytop's database, so exporting or copying settings
//! can't carry the token along.

use std::{
    fmt, fs, io,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{Pace, from_hex, limits, sha256, to_hex};

const RANDOM_SUFFIX_BYTES: usize = 8;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkState {
    pub host: String,
    pub port: u16,
    /// Hub authorities to accept, as hexadecimal DER. Empty means an ordinary
    /// public certificate.
    pub authorities: Vec<String>,
    pub machine_id: String,
    pub machine_name: String,
    pub token: String,
    /// Send program names, CPU and memory. Off unless the owner turns it on.
    #[serde(default)]
    pub send_processes: bool,
    /// Replace mount paths by neutral names.
    #[serde(default)]
    pub hide_mounts: bool,
    /// Mixed into the neutral names, so they can't be guessed back.
    pub name_salt: String,
    /// The fastest this machine will send, whatever the hub suggests.
    #[serde(default = "protocol_floor")]
    pub floor: Pace,
}

pub(crate) fn protocol_floor() -> Pace {
    Pace {
        fast_seconds: limits::MIN_FAST_SECONDS,
        slow_seconds: limits::MIN_SLOW_SECONDS,
    }
}

/// Leaves the token and the salt out.
impl fmt::Debug for LinkState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LinkState")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("machine_name", &self.machine_name)
            .finish_non_exhaustive()
    }
}

impl LinkState {
    pub fn is_public(&self) -> bool {
        self.authorities.is_empty()
    }

    /// SHA-256 of every accepted authority, for [`crate::Batch::trusts`].
    pub fn pins(&self) -> Vec<String> {
        self.authorities
            .iter()
            .filter_map(|authority| from_hex(authority))
            .map(|der| to_hex(&sha256(&der)))
            .collect()
    }

    /// `None` when this machine has not joined a hub.
    pub fn load(path: &Path) -> io::Result<Option<Self>> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        // The parser's message can quote the file, and the file holds a token.
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the hub link file is damaged"))
    }

    /// Writes a new file next to the old one and swaps them, so a crash leaves
    /// one or the other and never half a file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let mut suffix = [0_u8; RANDOM_SUFFIX_BYTES];
        getrandom::fill(&mut suffix).map_err(io::Error::other)?;
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{}", to_hex(&suffix)));
        let temporary: PathBuf = path.with_file_name(name);
        let result = write_private(&temporary, &text).and_then(|()| fs::rename(&temporary, path));
        if result.is_err() {
            // Best effort: the first error is the one worth reporting.
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn example() -> LinkState {
        LinkState {
            host: "192.168.1.10".to_string(),
            port: 4280,
            authorities: vec!["3082".to_string()],
            machine_id: "m-1".to_string(),
            machine_name: "nas".to_string(),
            token: "secret-token".to_string(),
            send_processes: false,
            hide_mounts: false,
            name_salt: "salt".to_string(),
            floor: protocol_floor(),
        }
    }

    #[test]
    fn saves_loads_and_replaces() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("hub-link.json");
        assert!(LinkState::load(&path).expect("load").is_none());
        let mut state = example();
        state.save(&path).expect("save");
        state.machine_name = "other".to_string();
        state.save(&path).expect("save again");
        assert_eq!(LinkState::load(&path).expect("load"), Some(state));
        // No temporary file stays behind.
        assert_eq!(fs::read_dir(folder.path()).expect("list").count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("hub-link.json");
        example().save(&path).expect("save");
        let mode = fs::metadata(&path).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_damaged_file_is_an_error_that_does_not_quote_it() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("hub-link.json");
        fs::write(&path, "{\"token\": \"secret-token\", ").expect("write");
        let error = LinkState::load(&path).expect_err("damaged");
        assert!(!error.to_string().contains("secret"));
    }

    #[test]
    fn debug_output_leaves_the_token_out() {
        assert!(!format!("{:?}", example()).contains("secret-token"));
    }
}
