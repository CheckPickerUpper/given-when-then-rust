use std::fs::File;
use std::io::{BufRead, BufReader};

use camino::Utf8Path;
use sha2::{Digest, Sha256};

use crate::provenance_wire::ArtifactReadFailure;

pub(crate) fn read_binary_digest(path: &Utf8Path) -> Result<String, ArtifactReadFailure> {
    let file = File::open(path).map_err(|source| ArtifactReadFailure::Open {
        source: source.into(),
    })?;
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let mut hasher = Sha256::new();
    loop {
        let chunk = reader
            .fill_buf()
            .map_err(|source| ArtifactReadFailure::Read {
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
