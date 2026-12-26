//! Creation helpers for local telemetry, without changing existing path permissions.

use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

#[cfg(unix)]
const OWNER_DIRECTORY_MODE: u32 = 0o700;
#[cfg(unix)]
const OWNER_FILE_MODE: u32 = 0o600;

#[cfg(unix)]
fn directory_builder() -> DirBuilder {
    let mut builder = DirBuilder::new();
    builder.mode(OWNER_DIRECTORY_MODE);
    builder
}

#[cfg(not(unix))]
fn directory_builder() -> DirBuilder {
    DirBuilder::new()
}

/// Create a directory tree with owner-only Unix access on each new component.
pub fn create_private_dir_all(path: &Path) -> io::Result<()> {
    directory_builder().recursive(true).create(path)
}

/// Create a fresh directory, refusing a preexisting path.
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    directory_builder().create(path)
}

/// Create a fresh file with owner-only Unix access, refusing a preexisting path.
pub fn create_private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(OWNER_FILE_MODE);
    options.open(path)
}

#[cfg(unix)]
pub(crate) fn prepare_sqlite_file(path: &Path) -> io::Result<()> {
    // SQLite uses the main file's mode for its WAL, SHM and rollback journal.
    match create_private_file(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn temporary_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    format!(".tinytop-{pid}-{timestamp}-{sequence}.tmp")
}

/// A staging file that is removed if publication fails.
pub struct PrivateTempPath {
    path: PathBuf,
    published: bool,
}

impl PrivateTempPath {
    /// Create a new staging file in the destination directory for atomic rename.
    pub fn create(parent: &Path) -> io::Result<(Self, File)> {
        let path = parent.join(temporary_name());
        let file = create_private_file(&path)?;
        Ok((
            Self {
                path,
                published: false,
            },
            file,
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn publish(mut self, destination: &Path) -> io::Result<()> {
        fs::rename(&self.path, destination)?;
        self.published = true;
        Ok(())
    }
}

impl Drop for PrivateTempPath {
    fn drop(&mut self) {
        if !self.published
            && let Err(error) = fs::remove_file(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!(
                "could not remove temporary export {}: {error}",
                self.path.display()
            );
        }
    }
}
