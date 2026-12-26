//! The token that a request must carry to change settings (ADR 0046).
//!
//! It is created once, in a file beside the database that only its owner can
//! read, and stays the same across restarts. `tinytop token` prints it. Reading
//! that file is the proof that the caller may change this machine's settings.

use std::{
    fs,
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use axum::http::HeaderMap;
#[cfg(not(windows))]
use std::fs::{File, OpenOptions};
use tinytop_store::{database_path_from_url, inspect_database_path};

pub(crate) const SETTINGS_TOKEN_HEADER: &str = "X-TinyTop-Token";
const FILE_SUFFIX: &str = ".token";
const TOKEN_BYTES: usize = 32;
const MIN_TOKEN_CHARS: usize = 32;
const MAX_FILE_BYTES: u64 = 4 * 1024;

const NO_FILE_IN_MEMORY: &str = "a database in memory has no file to keep a settings token beside; start TinyTop with a database file (--sqlite PATH), then run `tinytop token`";

pub(crate) struct SettingsToken {
    value: String,
    pub(crate) path: PathBuf,
}

impl SettingsToken {
    /// The token stored for a database, created on first use. The error says
    /// why there is none, for whoever tries to change a setting.
    pub(crate) fn load_or_create(sqlite_url: &str) -> Result<Self, String> {
        let path = token_path(sqlite_url)?;
        if fs::symlink_metadata(&path).is_ok() {
            return Self::read(path);
        }
        let value = random_token();
        match create_token_file(&path, &value) {
            Ok(()) => Ok(Self { value, path }),
            // Another daemon that started at the same moment was first.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Self::read(path),
            Err(error) => Err(format!("cannot create {}: {error}", path.display())),
        }
    }

    /// The token stored for a database, without creating one.
    pub(crate) fn load(sqlite_url: &str) -> Result<Self, String> {
        let path = token_path(sqlite_url)?;
        if !path.exists() {
            return Err(format!(
                "{} does not exist; start the daemon once to create it",
                path.display()
            ));
        }
        Self::read(path)
    }

    #[cfg(test)]
    pub(crate) fn from_value(value: &str) -> Self {
        Self {
            value: value.to_string(),
            path: PathBuf::new(),
        }
    }

    fn read(path: PathBuf) -> Result<Self, String> {
        let describe = |error: io::Error| format!("cannot read {}: {error}", path.display());
        check_and_tighten(&path)?;
        let mut value = String::new();
        #[cfg(windows)]
        let file = tinytop_link::windows_private::read(&path);
        #[cfg(not(windows))]
        let file = File::open(&path);
        file.map_err(describe)?
            .take(MAX_FILE_BYTES)
            .read_to_string(&mut value)
            .map_err(describe)?;
        let value = value.trim();
        if value.len() < MIN_TOKEN_CHARS || !value.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(format!(
                "{} does not hold a token of at least {MIN_TOKEN_CHARS} printable characters; delete it and restart the daemon to get a new one",
                path.display()
            ));
        }
        Ok(Self {
            value: value.to_string(),
            path,
        })
    }

    pub(crate) fn value(&self) -> &str {
        &self.value
    }

    pub(crate) fn permits(&self, headers: &HeaderMap) -> bool {
        headers
            .get(SETTINGS_TOKEN_HEADER)
            .is_some_and(|provided| constant_time_eq(provided.as_bytes(), self.value.as_bytes()))
    }
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// `history.sqlite.token` for `history.sqlite`. The path is resolved, so a link
/// to the database finds the same file.
fn token_path(sqlite_url: &str) -> Result<PathBuf, String> {
    if is_memory_url(sqlite_url) {
        return Err(NO_FILE_IN_MEMORY.to_string());
    }
    let database = match inspect_database_path(sqlite_url).map_err(|error| error.to_string())? {
        Some(path) => path,
        None => database_path_from_url(sqlite_url).map_err(|error| error.to_string())?,
    };
    let mut path = database.into_os_string();
    path.push(FILE_SUFFIX);
    Ok(PathBuf::from(path))
}

pub(crate) fn is_memory_url(sqlite_url: &str) -> bool {
    sqlite_url.contains(":memory:") || sqlite_url.contains("mode=memory")
}

/// Puts a complete token file at `path`, or fails with `AlreadyExists` and
/// leaves the one that is there alone. The token is written to a file of its own
/// first, so a crash at any point never leaves an empty or partial token.
fn create_token_file(path: &Path, value: &str) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        next_file_number()
    ));
    let temporary = PathBuf::from(temporary);
    let result = write_private_file(&temporary, value).and_then(|()| publish(&temporary, path));
    // After a rename the temporary file is already gone.
    if let Err(error) = fs::remove_file(&temporary)
        && error.kind() != io::ErrorKind::NotFound
    {
        eprintln!(
            "tinytop: cannot remove {}: {error}; it can be deleted",
            temporary.display()
        );
    }
    result
}

fn next_file_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn write_private_file(path: &Path, value: &str) -> io::Result<()> {
    #[cfg(not(windows))]
    let mut file = {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)?
    };
    #[cfg(windows)]
    let mut file = tinytop_link::windows_private::create(path)?;
    file.write_all(format!("{value}\n").as_bytes())?;
    file.sync_all()
}

/// A hard link fails when the name is taken, which decides between two daemons
/// that start together.
fn publish(temporary: &Path, path: &Path) -> io::Result<()> {
    match fs::hard_link(temporary, path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
            // Some filesystems, such as exFAT, have no hard links. A rename is
            // as complete, but would replace a file created in between.
            if fs::symlink_metadata(path).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(temporary, path)
        }
        result => result,
    }
}

/// Refuses a token that somebody else could have put there, and closes one that
/// others can read. Windows applies a protected owner-only access list through
/// the open file handle before reading it.
fn check_and_tighten(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let database = path.with_extension("");
        if let Ok(database) = fs::metadata(&database)
            && database.uid() != metadata.uid()
        {
            return Err(format!(
                "{} belongs to a different user than the database",
                path.display()
            ));
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(|error| {
                format!(
                    "{} is open to other users and could not be closed: {error}",
                    path.display()
                )
            })?;
        }
    }
    Ok(())
}

fn random_token() -> String {
    random_token_from(getrandom::fill)
}

/// `fill` is the operating system's random source. If it fails, the token comes
/// from thread seeds instead, and the daemon says so.
fn random_token_from<E: std::fmt::Display>(
    fill: impl FnOnce(&mut [u8]) -> Result<(), E>,
) -> String {
    let mut bytes = [0_u8; TOKEN_BYTES];
    if let Err(error) = fill(&mut bytes) {
        eprintln!(
            "tinytop: the operating system's random source failed ({error}); the settings token comes from the standard library's hash seeds, which are not made for secrets. Delete the token file and restart TinyTop once the random source works."
        );
        fill_from_thread_seeds(&mut bytes);
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Last resort. Today the standard library seeds each thread's first
/// `RandomState` from the operating system, so one new thread per eight bytes
/// gives every part of the token a seed of its own. That is not a documented
/// promise, which is why nothing relies on it while the real source works.
fn fill_from_thread_seeds(bytes: &mut [u8]) {
    for chunk in bytes.chunks_mut(8) {
        let word = std::thread::spawn(|| RandomState::new().build_hasher().finish())
            .join()
            .unwrap_or_else(|_| RandomState::new().build_hasher().finish());
        chunk.copy_from_slice(&word.to_le_bytes()[..chunk.len()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "tinytop-token-{label}-{}-{stamp}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }

        fn url(&self) -> String {
            let database = self.0.join("history.sqlite");
            fs::write(&database, b"").expect("database file");
            format!("sqlite://{}", database.display())
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_token_is_created_once_and_kept() {
        let dir = TempDir::new("kept");
        let url = dir.url();
        assert!(SettingsToken::load(&url).is_err(), "nothing to read yet");
        let created = SettingsToken::load_or_create(&url).expect("create");
        assert_eq!(created.value().len(), TOKEN_BYTES * 2);
        assert_eq!(
            created.path.file_name(),
            Some("history.sqlite.token".as_ref())
        );
        for again in [
            SettingsToken::load_or_create(&url).expect("reuse"),
            SettingsToken::load(&url).expect("load"),
        ] {
            assert_eq!(again.value(), created.value());
        }
    }

    fn file_names(dir: &TempDir) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&dir.0)
            .expect("directory")
            .map(|entry| entry.expect("entry").file_name().to_string_lossy().into())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_token_file_that_was_first_is_kept_whole() {
        let dir = TempDir::new("first");
        let path = dir.0.join("history.sqlite.token");
        create_token_file(&path, "winner").expect("create");
        let error = create_token_file(&path, "late").expect_err("the name is taken");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&path).expect("read"), "winner\n");
        assert_eq!(file_names(&dir), ["history.sqlite.token"]);
    }

    #[test]
    fn a_crash_before_the_token_is_in_place_does_not_block_the_next_start() {
        // Break caught: the token was written in place, so a crash left an
        // empty or partial file that every later start refused.
        let dir = TempDir::new("crash");
        let url = dir.url();
        write_private_file(&dir.0.join("history.sqlite.token.1-0.tmp"), "par").expect("write");
        let token = SettingsToken::load_or_create(&url).expect("a new token");
        assert_eq!(token.value().len(), TOKEN_BYTES * 2);
    }

    #[test]
    fn daemons_that_start_together_agree_on_one_token() {
        let dir = TempDir::new("race");
        let url = dir.url();
        let start = std::sync::Barrier::new(8);
        let tokens: Vec<String> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        let token = SettingsToken::load_or_create(&url).expect("token");
                        token.value().to_string()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("thread"))
                .collect()
        });
        assert!(tokens.iter().all(|token| *token == tokens[0]));
        assert_eq!(file_names(&dir), ["history.sqlite", "history.sqlite.token"]);
    }

    #[test]
    fn a_damaged_token_file_is_refused() {
        let dir = TempDir::new("damaged");
        let url = dir.url();
        fs::write(dir.0.join("history.sqlite.token"), "short\n").expect("write");
        let error = SettingsToken::load_or_create(&url).err().expect("refusal");
        assert!(error.contains("delete it"), "{error}");
    }

    #[test]
    fn a_database_in_memory_has_no_token_and_says_how_to_get_one() {
        for url in ["sqlite::memory:", "sqlite://x?mode=memory"] {
            for result in [SettingsToken::load_or_create(url), SettingsToken::load(url)] {
                let error = result.err().expect("no token");
                assert!(error.contains("tinytop token"), "{error}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_the_token_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("mode");
        let url = dir.url();
        let path = dir.0.join("history.sqlite.token");
        let mode = || fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        SettingsToken::load_or_create(&url).expect("create");
        assert_eq!(mode(), 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod");
        SettingsToken::load_or_create(&url).expect("load");
        assert_eq!(mode(), 0o600);

        fs::remove_file(&path).expect("remove");
        let elsewhere = dir.0.join("elsewhere");
        fs::write(&elsewhere, "x".repeat(64)).expect("write");
        std::os::unix::fs::symlink(&elsewhere, &path).expect("symlink");
        assert!(SettingsToken::load_or_create(&url).is_err());
    }

    #[test]
    fn only_the_exact_token_is_permitted() {
        let token = SettingsToken::from_value(&random_token());
        let headers = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(
                SETTINGS_TOKEN_HEADER,
                HeaderValue::from_str(value).expect("header"),
            );
            headers
        };
        assert!(token.permits(&headers(token.value())));
        assert!(!token.permits(&HeaderMap::new()));
        assert!(!token.permits(&headers("")));
        assert!(!token.permits(&headers(&token.value()[1..])));
        assert!(!token.permits(&headers(&random_token())));
    }

    #[test]
    fn the_token_is_what_the_operating_system_returned() {
        let mut next = 0_u8;
        let token = random_token_from(|bytes| {
            for byte in bytes.iter_mut() {
                *byte = next;
                next += 1;
            }
            Ok::<(), io::Error>(())
        });
        let expected: String = (0..TOKEN_BYTES).map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(token, expected);
        // On this platform the source works, so the last resort is not used.
        getrandom::fill(&mut [0_u8; TOKEN_BYTES]).expect("system random source");
        assert_ne!(random_token(), random_token());
    }

    #[test]
    fn a_failing_random_source_still_gives_a_full_token() {
        let failing = || random_token_from(|_| Err(io::Error::other("no random source")));
        let token = failing();
        assert_eq!(token.len(), TOKEN_BYTES * 2);
        assert_ne!(token, "00".repeat(TOKEN_BYTES));
        assert_ne!(token, failing());
    }

    #[test]
    fn the_fallback_fills_every_part_of_the_token() {
        let mut first = [0_u8; TOKEN_BYTES];
        let mut second = [0_u8; TOKEN_BYTES];
        fill_from_thread_seeds(&mut first);
        fill_from_thread_seeds(&mut second);
        assert_ne!(first, second);
        for bytes in [first, second] {
            assert!(bytes.chunks(8).all(|chunk| chunk != [0_u8; 8]));
        }
    }
}
