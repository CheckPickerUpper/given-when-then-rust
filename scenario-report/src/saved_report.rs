//! The flat JSON format used by saved run reports.

use std::fmt;
use std::fs;
use std::io::{self, Write};

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::Feature;
use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

use super::attempt_records::{AttemptReadIssue, SavedAttempt};
use super::matcher_catalog::MatcherCatalog;
use super::report_settings::ReportSettings;
use super::run_facts::RunFacts;
use super::run_report::{ReportScenario, RunReport};

const FORMAT_ONE: u64 = 1;
const FORMAT_TWO: u64 = 2;
const FORMAT_THREE: u64 = 3;

/// Whether a known release can open an unsupported saved report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportCompatibility {
    Known { release: &'static str },
    Unknown,
}

impl fmt::Display for ReportCompatibility {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Known { release } => {
                write!(formatter, " Open it with given-when-then {release}.")
            }
            Self::Unknown => Ok(()),
        }
    }
}

/// Why a saved report could not be opened.
#[derive(Debug, Error)]
pub enum ReportReadRefusal {
    #[error("Cannot read the saved report {path} ({source})")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot decode the saved report {path} ({source})")]
    Decode {
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "The saved report {path} has no schema version. Generate a new report with cargo given-when-then."
    )]
    MissingVersion { path: Utf8PathBuf },
    #[error("Cannot open {path}. This report uses format {version}.{compatibility}")]
    UnsupportedVersion {
        path: Utf8PathBuf,
        version: u64,
        compatibility: ReportCompatibility,
    },
}

/// Why the report could not be written as JSON.
#[derive(Debug, Error)]
#[error("Cannot write the run report: {source}")]
pub struct ReportWriteRefusal {
    #[source]
    pub source: serde_json::Error,
}

#[derive(Serialize)]
struct WrittenReport<'report> {
    schema_version: u64,
    #[serde(flatten)]
    report: &'report RunReport,
}

#[derive(Deserialize)]
struct ReportV1 {
    run: RunFacts,
    settings: ReportSettings,
    features: Vec<Feature<ReportScenario>>,
    unmatched_attempts: Vec<SavedAttempt>,
    read_issues: Vec<AttemptReadIssue>,
}

impl From<ReportV1> for RunReport {
    fn from(report: ReportV1) -> Self {
        Self {
            run: report.run,
            settings: report.settings,
            matcher_catalog: MatcherCatalog::NotRecorded,
            features: report.features,
            unmatched_attempts: report.unmatched_attempts,
            read_issues: report.read_issues,
        }
    }
}

#[derive(Deserialize)]
struct ReportFormatHeader {
    #[serde(default, deserialize_with = "present_version")]
    schema_version: SchemaVersionField,
}

struct ReportFormatObject;

impl<'input> Visitor<'input> for ReportFormatObject {
    type Value = ReportFormatHeader;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a saved report JSON object")
    }

    fn visit_map<Map>(self, map: Map) -> Result<Self::Value, Map::Error>
    where
        Map: MapAccess<'input>,
    {
        ReportFormatHeader::deserialize(MapAccessDeserializer::new(map))
    }
}

#[derive(Default)]
enum SchemaVersionField {
    #[default]
    Missing,
    Present {
        version: u64,
    },
}

fn present_version<'input, Decoder>(
    deserializer: Decoder,
) -> Result<SchemaVersionField, Decoder::Error>
where
    Decoder: Deserializer<'input>,
{
    u64::deserialize(deserializer).map(|version| SchemaVersionField::Present { version })
}

/// Writes a saved report in the current JSON format.
///
/// # Errors
/// Returns a refusal if encoding the report or writing it to the destination fails.
pub fn write_run_report_json(
    report: &RunReport,
    destination: impl Write,
) -> Result<(), ReportWriteRefusal> {
    serde_json::to_writer_pretty(
        destination,
        &WrittenReport {
            schema_version: FORMAT_THREE,
            report,
        },
    )
    .map_err(|source| ReportWriteRefusal { source })
}

/// Writes one saved attempt's record as JSON, in the format a Rust test writes to `attempts/`.
///
/// # Errors
/// Returns a refusal if encoding the record or writing it to the destination fails.
pub fn write_attempt_record_json(
    attempt: &SavedAttempt,
    destination: impl Write,
) -> Result<(), ReportWriteRefusal> {
    serde_json::to_writer(destination, &attempt.record)
        .map_err(|source| ReportWriteRefusal { source })
}

/// Opens a saved report and checks its format before decoding the report fields.
///
/// # Errors
/// Returns the path and reason when reading fails, the version is missing or unsupported,
/// or the report does not decode in the supported format.
pub fn read_run_report(path: &Utf8Path) -> Result<RunReport, ReportReadRefusal> {
    let bytes = fs::read(path).map_err(|source| ReportReadRefusal::Read {
        path: path.to_owned(),
        source,
    })?;
    let decode_error = |source| ReportReadRefusal::Decode {
        path: path.to_owned(),
        source,
    };
    let mut header = serde_json::Deserializer::from_slice(&bytes);
    let envelope = (&mut header)
        .deserialize_map(ReportFormatObject)
        .map_err(decode_error)?;
    header.end().map_err(decode_error)?;
    let version = match envelope.schema_version {
        SchemaVersionField::Missing => {
            return Err(ReportReadRefusal::MissingVersion {
                path: path.to_owned(),
            });
        }
        SchemaVersionField::Present { version } => version,
    };
    match version {
        FORMAT_ONE => serde_json::from_slice::<ReportV1>(&bytes)
            .map(RunReport::from)
            .map_err(decode_error),
        FORMAT_TWO | FORMAT_THREE => {
            serde_json::from_slice::<RunReport>(&bytes).map_err(decode_error)
        }
        version => Err(ReportReadRefusal::UnsupportedVersion {
            path: path.to_owned(),
            version,
            compatibility: ReportCompatibility::Unknown,
        }),
    }
}
