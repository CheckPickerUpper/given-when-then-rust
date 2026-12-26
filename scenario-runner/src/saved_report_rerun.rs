use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::ScenarioCase;
use nextest_metadata::RustBinaryId;
use thiserror::Error;

use crate::report_queries::{
    LocatedCaseKind, ScenarioLocation, located_case_address, place_location, report_located_cases,
    written_report_case,
};
use crate::report_wire::{ReportCase, ReportCaseOutcome, RunReport};
use crate::rust_metadata::{CargoRunner, ManifestReplay, RustRunMetadata, saved_rerun_arguments};
use crate::saved_report_read::{SavedReportReadRefusal, read_run_report};

#[derive(Clone, Debug)]
pub(crate) struct RerunTarget {
    pub(crate) case: ScenarioCase<String>,
    pub(crate) binary: RustBinaryId,
    pub(crate) native_test: String,
}

pub(crate) struct ResolvedSavedRerun {
    pub(crate) runner_kind: CargoRunner,
    pub(crate) saved_arguments: Vec<String>,
    pub(crate) manifest: ManifestReplay,
    pub(crate) target: RerunTarget,
}

#[derive(Debug, Error)]
pub(crate) enum SavedReportRefusal {
    #[error(transparent)]
    Read(#[from] SavedReportReadRefusal),
    #[error(
        "Saved report {path} is for {language} ({runner}), not Rust. Use that language's runner to rerun its cases."
    )]
    NonRustReport {
        path: Utf8PathBuf,
        language: String,
        runner: String,
    },
    #[error("Saved report {path} has no Rust runner metadata")]
    MissingRustMetadata { path: Utf8PathBuf },
    #[error("Cannot decode Rust runner metadata in {path}: {source}")]
    InvalidRustMetadata {
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("The saved report has no case {key:?}")]
    Unknown { key: String },
    #[error("The saved report has multiple cases named {key:?}: {}", format_locations(.locations))]
    Ambiguous {
        key: String,
        locations: Vec<ScenarioLocation>,
    },
    #[error("Case {key:?} in {location} is still To do and has no native test")]
    ToDo {
        key: String,
        location: ScenarioLocation,
    },
    #[error("Case {key:?} in {location} was skipped by its author")]
    AuthoredSkip {
        key: String,
        location: ScenarioLocation,
    },
    #[error("Case {key:?} in {location} has no test binary or native test name")]
    NoNativeTest {
        key: String,
        location: ScenarioLocation,
    },
}

struct MatchedCase {
    location: ScenarioLocation,
    entry: MatchedCaseEntry,
}

enum MatchedCaseEntry {
    ToDo,
    AuthoredSkip,
    Runnable {
        case: ScenarioCase<String>,
        unit: String,
        native_name: String,
    },
}

pub(crate) fn load_saved_rerun(
    path: &Utf8Path,
    requested_case: &str,
) -> Result<ResolvedSavedRerun, SavedReportRefusal> {
    let report = read_run_report(path)?;
    if report.run.runner.language != "rust" {
        return Err(SavedReportRefusal::NonRustReport {
            path: path.to_owned(),
            language: report.run.runner.language,
            runner: report.run.runner.name,
        });
    }
    if report.run.runner.metadata.is_null() {
        return Err(SavedReportRefusal::MissingRustMetadata {
            path: path.to_owned(),
        });
    }
    let metadata: RustRunMetadata = serde_json::from_value(report.run.runner.metadata.clone())
        .map_err(|source| SavedReportRefusal::InvalidRustMetadata {
            path: path.to_owned(),
            source,
        })?;
    let target = resolve_rerun_target(&report, requested_case)?;
    let arguments =
        saved_rerun_arguments(&report.run.runner.arguments, &metadata, &target.binary).to_vec();
    Ok(ResolvedSavedRerun {
        runner_kind: metadata.runner_kind,
        saved_arguments: arguments,
        manifest: metadata.manifest,
        target,
    })
}

fn resolve_rerun_target(
    report: &RunReport,
    requested_case: &str,
) -> Result<RerunTarget, SavedReportRefusal> {
    let mut matches = Vec::new();
    for located in report_located_cases(report) {
        let address = located_case_address(&located);
        if address.to_string() != requested_case {
            continue;
        }
        let location = place_location(&located.place);
        let entry = match located.case {
            LocatedCaseKind::ToDo => MatchedCaseEntry::ToDo,
            LocatedCaseKind::Written { case, .. } => classify_saved_case(
                address,
                &located.place.scenario.unit,
                written_report_case(case),
            ),
        };
        matches.push(MatchedCase { location, entry });
    }
    let mut found = matches.into_iter();
    let Some(first) = found.next() else {
        return Err(SavedReportRefusal::Unknown {
            key: requested_case.to_owned(),
        });
    };
    if let Some(second) = found.next() {
        let locations = [first, second]
            .into_iter()
            .chain(found)
            .map(|matched| matched.location)
            .collect();
        return Err(SavedReportRefusal::Ambiguous {
            key: requested_case.to_owned(),
            locations,
        });
    }
    match first.entry {
        MatchedCaseEntry::ToDo => Err(SavedReportRefusal::ToDo {
            key: requested_case.to_owned(),
            location: first.location,
        }),
        MatchedCaseEntry::AuthoredSkip => Err(SavedReportRefusal::AuthoredSkip {
            key: requested_case.to_owned(),
            location: first.location,
        }),
        MatchedCaseEntry::Runnable {
            case,
            unit,
            native_name,
        } => {
            if unit.is_empty() || native_name.is_empty() {
                return Err(SavedReportRefusal::NoNativeTest {
                    key: requested_case.to_owned(),
                    location: first.location,
                });
            }
            Ok(RerunTarget {
                case,
                binary: RustBinaryId::new(&unit),
                native_test: native_name,
            })
        }
    }
}

fn classify_saved_case(
    case: ScenarioCase<String>,
    unit: &str,
    saved: &ReportCase,
) -> MatchedCaseEntry {
    match saved.outcome {
        ReportCaseOutcome::NotRun {
            authored_skip: true,
            ..
        } => MatchedCaseEntry::AuthoredSkip,
        ReportCaseOutcome::NotRun {
            authored_skip: false,
            ..
        }
        | ReportCaseOutcome::Ran { .. }
        | ReportCaseOutcome::Incomplete { .. } => MatchedCaseEntry::Runnable {
            case,
            unit: unit.to_owned(),
            native_name: saved.native_name.clone(),
        },
    }
}

fn format_locations(locations: &[ScenarioLocation]) -> String {
    locations
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}
