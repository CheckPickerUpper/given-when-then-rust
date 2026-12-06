//! The `.json` files a run's directories hold: published whole, and listed by name.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;
use thiserror::Error;

const JSON_FILE_EXTENSION: &str = "json";

/// One entry of a directory that may be a published `.json` file.
pub enum JsonDirectoryEntry {
    /// The name of a `.json` file in the directory.
    File(Utf8PathBuf),
    /// An entry the directory listing could not read.
    Unreadable(io::Error),
    /// A `.json` entry whose name is not UTF-8.
    NonUtf8Name(OsString),
}

/// Lists the `.json` entries of a directory, skipping every other entry.
///
/// # Errors
/// Returns the error that opening the directory gave.
pub fn json_directory_entries(
    directory: &Utf8Path,
) -> io::Result<impl Iterator<Item = JsonDirectoryEntry>> {
    Ok(fs::read_dir(directory)?.filter_map(|entry| {
        let name = match entry {
            Ok(entry) => entry.file_name(),
            Err(error) => return Some(JsonDirectoryEntry::Unreadable(error)),
        };
        if Path::new(&name).extension() != Some(OsStr::new(JSON_FILE_EXTENSION)) {
            return None;
        }
        Some(match name.into_string() {
            Ok(name) => JsonDirectoryEntry::File(Utf8PathBuf::from(name)),
            Err(name) => JsonDirectoryEntry::NonUtf8Name(name),
        })
    }))
}

/// A step of publishing a new JSON file that failed.
#[derive(Debug, Error)]
pub enum JsonFileFailure {
    #[error("cannot create a temporary file in {directory:?}: {source}")]
    Create {
        directory: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("cannot write the JSON at {path:?}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("cannot publish the file at {path:?}: {source}")]
    Publish {
        path: PathBuf,
        #[source]
        source: tempfile::PathPersistError,
    },
}

/// Writes the value to a new uniquely named `.json` file in the directory, never
/// replacing an existing file and never leaving a partly written one under that name.
///
/// # Errors
/// Returns the step that failed: creating the temporary file, writing the JSON, or publishing it
/// under its `.json` name.
pub fn publish_json_file(
    directory: &Path,
    prefix: &str,
    value: &impl Serialize,
) -> Result<(), JsonFileFailure> {
    let mut pending = tempfile::Builder::new()
        .prefix(prefix)
        .tempfile_in(directory)
        .map_err(|source| JsonFileFailure::Create {
            directory: directory.to_owned(),
            source,
        })?;
    serde_json::to_writer(pending.as_file_mut(), value).map_err(|source| {
        JsonFileFailure::Write {
            path: pending.path().to_owned(),
            source,
        }
    })?;
    let path = pending.path().with_extension(JSON_FILE_EXTENSION);
    pending
        .into_temp_path()
        .persist_noclobber(&path)
        .map_err(|source| JsonFileFailure::Publish { path, source })
}
