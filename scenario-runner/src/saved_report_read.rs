use std::fmt;
use std::fs;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer};
use thiserror::Error;

use crate::report_wire::{REPORT_SCHEMA_VERSION, RunReport};

#[derive(Debug, Error)]
pub(crate) enum SavedReportReadRefusal {
    #[error("Cannot read the saved report {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot decode the saved report {path}: {source}")]
    Decode {
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("The saved report {path} has no schema_version field")]
    MissingVersion { path: Utf8PathBuf },
    #[error("Cannot open {path}: unsupported schema_version {version} (expected 1)")]
    UnsupportedVersion { path: Utf8PathBuf, version: u32 },
}

enum SchemaVersionField {
    Missing,
    Present { version: u32 },
}

#[derive(Deserialize)]
struct SchemaHeader {
    #[serde(
        default = "missing_schema_version",
        deserialize_with = "deserialize_schema_version"
    )]
    schema_version: SchemaVersionField,
}

fn missing_schema_version() -> SchemaVersionField {
    SchemaVersionField::Missing
}

fn deserialize_schema_version<'input, Decoder>(
    deserializer: Decoder,
) -> Result<SchemaVersionField, Decoder::Error>
where
    Decoder: Deserializer<'input>,
{
    u32::deserialize(deserializer).map(|version| SchemaVersionField::Present { version })
}

struct SchemaObjectVisitor;

impl<'input> Visitor<'input> for SchemaObjectVisitor {
    type Value = SchemaHeader;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object with a schema_version field")
    }

    fn visit_map<Map>(self, map: Map) -> Result<Self::Value, Map::Error>
    where
        Map: MapAccess<'input>,
    {
        SchemaHeader::deserialize(MapAccessDeserializer::new(map))
    }
}

fn read_schema_version(bytes: &[u8]) -> Result<SchemaVersionField, serde_json::Error> {
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    let header = (&mut decoder).deserialize_map(SchemaObjectVisitor)?;
    decoder.end()?;
    Ok(header.schema_version)
}

fn read_versioned_report_bytes(path: &Utf8Path) -> Result<Vec<u8>, SavedReportReadRefusal> {
    let bytes = fs::read(path).map_err(|source| SavedReportReadRefusal::Read {
        path: path.to_owned(),
        source,
    })?;
    let version =
        match read_schema_version(&bytes).map_err(|source| SavedReportReadRefusal::Decode {
            path: path.to_owned(),
            source,
        })? {
            SchemaVersionField::Missing => {
                return Err(SavedReportReadRefusal::MissingVersion {
                    path: path.to_owned(),
                });
            }
            SchemaVersionField::Present { version } => version,
        };
    if version != REPORT_SCHEMA_VERSION {
        return Err(SavedReportReadRefusal::UnsupportedVersion {
            path: path.to_owned(),
            version,
        });
    }
    Ok(bytes)
}

pub(crate) fn read_run_report(path: &Utf8Path) -> Result<RunReport, SavedReportReadRefusal> {
    let bytes = read_versioned_report_bytes(path)?;
    serde_json::from_slice::<RunReport>(&bytes).map_err(|source| SavedReportReadRefusal::Decode {
        path: path.to_owned(),
        source,
    })
}
