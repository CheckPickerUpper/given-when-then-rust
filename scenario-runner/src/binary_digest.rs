//! The SHA-256 of each test binary the run used.

use std::fs::File;
use std::io::{BufRead, BufReader};

use camino::Utf8Path;
use given_when_then_report::BinaryReadFailure;
use sha2::{Digest, Sha256};

/// Reads an executable's contents and returns its SHA-256 in lowercase hex.
pub(crate) fn read_binary_digest(path: &Utf8Path) -> Result<String, BinaryReadFailure> {
    let file = File::open(path).map_err(|source| BinaryReadFailure::Open {
        source: source.into(),
    })?;
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let mut hasher = Sha256::new();
    loop {
        let chunk = reader
            .fill_buf()
            .map_err(|source| BinaryReadFailure::Read {
                source: source.into(),
            })?;
        if chunk.is_empty() {
            break;
        }
        hasher.update(chunk);
        let length = chunk.len();
        reader.consume(length);
    }
    Ok(base16ct::lower::encode_string(&hasher.finalize()))
}
