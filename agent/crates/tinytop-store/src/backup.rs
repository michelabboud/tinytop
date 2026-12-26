//! Stage SQLite copies on the destination filesystem until verification succeeds.

use std::{
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use sqlx::{Connection, SqliteConnection, SqlitePool, sqlite::SqliteConnectOptions};

use crate::private_files::{create_private_dir, create_private_file, temporary_name};

pub(crate) struct StagedBackup {
    directory: PathBuf,
    database: PathBuf,
}

impl StagedBackup {
    pub(crate) fn create(destination: &Path) -> io::Result<Self> {
        let parent = destination.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "backup destination has no parent",
            )
        })?;
        let directory = parent.join(temporary_name());
        create_private_dir(&directory)?;
        let stage = Self {
            database: directory.join("backup.sqlite"),
            directory,
        };
        create_private_file(&stage.database)?;
        Ok(stage)
    }

    pub(crate) async fn copy_from(&self, pool: &SqlitePool) -> Result<(), sqlx::Error> {
        let path = self.database.to_str().ok_or_else(|| {
            sqlx::Error::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "backup staging path is not valid UTF-8",
            ))
        })?;
        sqlx::query("VACUUM INTO ?")
            .bind(path)
            .execute(pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn open(&self) -> Result<SqliteConnection, sqlx::Error> {
        SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&self.database)
                .read_only(true),
        )
        .await
    }

    pub(crate) fn publish(self, destination: &Path) -> io::Result<u64> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.database)?;
        file.sync_all()?;
        let bytes = file.metadata()?.len();
        drop(file);

        // A hard link publishes the already-verified inode in one operation.
        // In particular, an existing name (including a symlink) wins the race.
        fs::hard_link(&self.database, destination)?;
        #[cfg(unix)]
        if let Some(parent) = destination.parent() {
            fs::File::open(parent).and_then(|directory| directory.sync_all()).map_err(|error| {
                io::Error::other(
                    format!("verified backup was published, but its directory could not be synced: {error}"),
                )
            })?;
        }
        Ok(bytes)
    }
}

impl Drop for StagedBackup {
    fn drop(&mut self) {
        // Own the directory as well as the file: a cancelled SQLite worker that
        // has yet to open the path cannot recreate it after the directory is gone.
        if let Err(error) = fs::remove_dir_all(&self.directory)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!(
                "could not remove backup staging directory {}: {error}",
                self.directory.display()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_preserves_a_destination_created_after_staging() {
        let directory = std::env::temp_dir().join(temporary_name());
        create_private_dir(&directory).unwrap();
        let destination = directory.join("backup.sqlite");
        let stage = StagedBackup::create(&destination).unwrap();
        fs::write(&stage.database, b"staged data").unwrap();
        assert!(!destination.exists());
        fs::write(&destination, b"competing file").unwrap();

        assert_eq!(
            stage.publish(&destination).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            fs::read(&destination).unwrap().as_slice(),
            b"competing file"
        );
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        fs::remove_dir_all(directory).unwrap();
    }
}
