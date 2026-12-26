//! What a joined machine remembers: one small file that only its owner can read.
//!
//! It is never stored in tinytop's database, so exporting or copying settings
//! can't carry the token along.

use std::{
    fmt, fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{Pace, from_hex, limits, sha256, to_hex};

const RANDOM_SUFFIX_BYTES: usize = 8;
#[cfg(unix)]
const PRIVATE_MODE: u32 = 0o600;
/// Everybody but the owner.
#[cfg(unix)]
const OTHERS_MODE: u32 = 0o077;

/// Half-open range of corrected minutes still owed to the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Replay {
    pub(crate) next_ms: i64,
    pub(crate) until_ms: i64,
}

impl Replay {
    fn valid(self) -> bool {
        self.next_ms >= 0
            && self.next_ms < self.until_ms
            && self.next_ms % limits::MINUTE_MS == 0
            && self.until_ms % limits::MINUTE_MS == 0
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkState {
    pub host: String,
    pub port: u16,
    /// Hub authorities to accept, as hexadecimal DER. Empty means an ordinary
    /// public certificate.
    pub authorities: Vec<String>,
    /// The authorities before `authorities`, kept until a connection has worked
    /// with the new ones. Empty the rest of the time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proven_authorities: Vec<String>,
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
    /// Local correction progress for this registration. Empty on join.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_replay: Option<Replay>,
}

pub(crate) fn pins_of(authorities: &[String]) -> Vec<String> {
    authorities
        .iter()
        .filter_map(|authority| from_hex(authority))
        .map(|der| to_hex(&sha256(&der)))
        .collect()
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
        pins_of(&self.authorities)
    }

    /// Waits until nobody else changes the file. Hold it from reading the file
    /// until the change is written, so that the daemon and a command don't undo
    /// what the other one did.
    pub fn lock(path: &Path) -> io::Result<LinkLock> {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".lock");
        let path = path.with_file_name(name);
        #[cfg(not(windows))]
        let file = {
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(false);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                // Whoever can open it could hold it forever.
                options.mode(PRIVATE_MODE);
            }
            options.open(path)?
        };
        #[cfg(windows)]
        let file = crate::windows_private::lock(&path)?;
        match file.lock() {
            // Some network file systems have no locks. Two changes in the same
            // moment are rare, so that is no reason to refuse to work.
            Err(error) if error.kind() != io::ErrorKind::Unsupported => Err(error),
            _ => Ok(LinkLock { _file: file }),
        }
    }

    /// `None` when this machine has not joined a hub.
    pub fn load(path: &Path) -> io::Result<Option<Self>> {
        match check_and_tighten(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            checked => checked?,
        }
        let read = || -> io::Result<String> {
            #[cfg(windows)]
            let mut file = crate::windows_private::read(path)?;
            #[cfg(not(windows))]
            let mut file = fs::File::open(path)?;
            let mut text = String::new();
            file.read_to_string(&mut text)?;
            Ok(text)
        };
        let text = match read() {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        // The parser's message can quote the file, and the file holds a token.
        serde_json::from_str::<Self>(&text)
            .ok()
            .filter(|link| link.pending_replay.is_none_or(Replay::valid))
            .map(Some)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "the hub link file is damaged")
            })
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        replace_file(
            path,
            &serde_json::to_vec_pretty(self).map_err(io::Error::other)?,
        )
    }
}

/// See [`LinkState::lock`]. Ends when it is dropped.
#[derive(Debug)]
pub struct LinkLock {
    _file: fs::File,
}

/// Writes a new file next to the old one and swaps them, so a crash leaves one or
/// the other and never half a file. Only its owner can read it.
pub fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut suffix = [0_u8; RANDOM_SUFFIX_BYTES];
    getrandom::fill(&mut suffix).map_err(io::Error::other)?;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}", to_hex(&suffix)));
    let temporary: PathBuf = path.with_file_name(name);
    let result = write_private(&temporary, bytes).and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        // Best effort: the first error is the one worth reporting.
        let _ = fs::remove_file(&temporary);
    }
    result?;
    keep_name(path);
    Ok(())
}

/// Without this a power cut can undo the swap, and a join line works only once.
/// Best effort: the file is already in place, and not every file system can do it.
#[cfg(unix)]
fn keep_name(path: &Path) {
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let _ = fs::File::open(folder).and_then(|folder| folder.sync_all());
}

#[cfg(not(unix))]
fn keep_name(_path: &Path) {}

/// Refuses a file that is not a plain one, and closes one that others can read.
/// Closing somebody else's file fails, so that one is refused too. Windows
/// protection is applied to the open handle before reading any bytes.
fn check_and_tighten(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the hub link file is not a regular file",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & OTHERS_MODE != 0 {
            fs::set_permissions(path, fs::Permissions::from_mode(PRIVATE_MODE)).map_err(
                |error| {
                    io::Error::new(
                        error.kind(),
                        format!(
                            "the hub link file is open to other users and can't be closed: {error}"
                        ),
                    )
                },
            )?;
        }
    }
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(not(windows))]
    let mut file = {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(PRIVATE_MODE);
        }
        options.open(path)?
    };
    #[cfg(windows)]
    let mut file = crate::windows_private::create(path)?;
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
            proven_authorities: Vec::new(),
            machine_id: "m-1".to_string(),
            machine_name: "nas".to_string(),
            token: "secret-token".to_string(),
            send_processes: false,
            hide_mounts: false,
            name_salt: "salt".to_string(),
            floor: protocol_floor(),
            pending_replay: None,
        }
    }

    #[test]
    fn invalid_replay_cannot_extend_the_clock_bound() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("hub-link.json");
        let minute = limits::MINUTE_MS;
        for (next_ms, until_ms) in [
            (-minute, minute),
            (1, minute),
            (0, minute + 1),
            (minute, minute),
            (minute, 0),
        ] {
            let mut state = example();
            state.pending_replay = Some(Replay { next_ms, until_ms });
            state.save(&path).expect("write malformed range");
            let error = LinkState::load(&path).expect_err("invalid replay");
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(!error.to_string().contains(&state.token));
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

    #[cfg(unix)]
    #[test]
    fn a_file_that_others_can_read_is_closed_and_a_link_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("hub-link.json");
        example().save(&path).expect("save");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("open it");
        assert!(LinkState::load(&path).expect("load").is_some());
        let mode = fs::metadata(&path).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        let link = folder.path().join("elsewhere.json");
        std::os::unix::fs::symlink(&path, &link).expect("symlink");
        LinkState::load(&link).expect_err("not a regular file");
    }

    #[test]
    fn two_changes_at_once_wait_for_each_other() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("hub-link.json");
        example().save(&path).expect("save");
        let count = |state: &LinkState| state.floor.fast_seconds;
        let before = count(&example());
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..25 {
                        let _lock = LinkState::lock(&path).expect("lock");
                        let mut state = LinkState::load(&path).expect("load").expect("a state");
                        state.floor.fast_seconds += 1;
                        state.save(&path).expect("save");
                    }
                });
            }
        });
        let after = LinkState::load(&path).expect("load").expect("a state");
        assert_eq!(count(&after), before + 100);
    }

    #[test]
    fn a_file_from_before_the_kept_authorities_still_loads() {
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("hub-link.json");
        example().save(&path).expect("save");
        let text = fs::read_to_string(&path).expect("read");
        assert!(!text.contains("provenAuthorities"));
        assert_eq!(LinkState::load(&path).expect("load"), Some(example()));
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
