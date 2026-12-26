use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::{
    CatalogScenario, FeatureSection, ScenarioBody, ScenarioCases, ScenarioRun, ScenarioSteps,
};
use given_when_then::scenario_run::ScenarioCase;
use jiff::Timestamp;
use thiserror::Error;

use crate::attempt_conversion::{
    AttemptContext, convert_unverified_attempt, example_values_map, format_unmatched_attempts_note,
};
use crate::attempt_records::{
    AttemptReadIssue, AttemptRecords, SavedAttempt, read_attempt_records,
};
use crate::case_outcome::{excluded_outcome, resolve_rerun_command, selected_outcome};
use crate::catalog_tests::BinaryEvidence;
use crate::junit_output::{CaseOutputLookup, RunOutputs, take_case_evidence};
use crate::matcher_catalog::{MatcherCatalogBuilder, MatcherConflict, ScenarioMatcherRegistration};
use crate::provenance_wire::{RunProvenance, RunnerExit};
use crate::report_wire::{
    AppliedFilters, ExampleKey, ExampleKeyRefusal, REPORT_SCHEMA_VERSION, ReportBehaviorId,
    ReportBehaviorIdRefusal, ReportCase, ReportCaseAddress, ReportCaseOutcome, ReportCaseSet,
    ReportExampleCase, ReportFeature, ReportFeatureSection, ReportRun, ReportScenario,
    ReportScenarioBody, ReportScenarioCases, RunDetail, RunOutputBlock, RunReport, RunTiming,
    RunnerInfo,
};
use crate::rust_metadata::{RustRunMetadata, cargo_runner_spec};
use crate::settings_file::ResolvedSettings;
use crate::step_conversion::convert_scenario_steps;
use crate::test_selection::{TestMatch, TestSelection};

pub(crate) struct BuildReportRequest {
    pub(crate) id: String,
    pub(crate) started_at: Timestamp,
    pub(crate) finished_at: Timestamp,
    pub(crate) workspace: Utf8PathBuf,
    pub(crate) report_json: Utf8PathBuf,
    pub(crate) runner_arguments: Vec<String>,
    pub(crate) runner_metadata: RustRunMetadata,
    pub(crate) settings: ResolvedSettings,
    pub(crate) exit: RunnerExit,
    pub(crate) provenance: RunProvenance,
    pub(crate) filters: Option<AppliedFilters>,
    pub(crate) timings: Vec<RunTiming>,
    pub(crate) details: Vec<RunDetail>,
    pub(crate) binaries: Vec<BinaryEvidence>,
    pub(crate) attempts_directory: Utf8PathBuf,
    pub(crate) outputs: RunOutputs,
}

#[derive(Debug, Error)]
pub(crate) enum BuildReportRefusal {
    #[error(transparent)]
    MatcherConflict(#[from] Box<MatcherConflict>),
    #[error("Cannot encode Rust runner metadata: {0}")]
    EncodeMetadata(#[source] serde_json::Error),
    #[error("The catalog of {binary} has an invalid behavior ID: {source}")]
    InvalidBehavior {
        binary: String,
        #[source]
        source: ReportBehaviorIdRefusal,
    },
    #[error("The catalog of {binary} has an invalid example key for {behavior}: {source}")]
    InvalidExampleKey {
        binary: String,
        behavior: ReportBehaviorId,
        #[source]
        source: ExampleKeyRefusal,
    },
    #[error("Behavior ID {behavior:?} is declared in {first_binary} and again in {second_binary}")]
    DuplicateBehavior {
        behavior: ReportBehaviorId,
        first_binary: String,
        second_binary: String,
    },
    #[error("The catalog of {binary} repeats case {case:?}")]
    DuplicateCase {
        binary: String,
        case: ReportCaseAddress,
    },
    #[error(
        "The catalog of {binary} gives native test {native_test:?} to both {first:?} and {second:?}"
    )]
    DuplicateTest {
        binary: String,
        native_test: String,
        first: Box<ReportCaseAddress>,
        second: Box<ReportCaseAddress>,
    },
}

pub(crate) fn build_run_report(
    request: BuildReportRequest,
) -> Result<RunReport, BuildReportRefusal> {
    let AttemptRecords {
        attempts,
        read_issues,
    } = read_attempt_records(&request.attempts_directory);
    let metadata = serde_json::to_value(&request.runner_metadata)
        .map_err(BuildReportRefusal::EncodeMetadata)?;
    let runner_spec = cargo_runner_spec(request.runner_metadata.runner_kind);
    let runner_command = std::iter::once("cargo")
        .chain(runner_spec.subcommand.iter().copied())
        .map(str::to_owned)
        .collect();
    let mut join = ReportJoin {
        workspace: &request.workspace,
        report_json: &request.report_json,
        read_issues: &read_issues,
        outputs: request.outputs,
        attempts: BTreeMap::new(),
        behaviors: BTreeMap::new(),
        features: Vec::new(),
    };
    for attempt in attempts {
        join.attempts
            .entry(attempt.record.case.clone())
            .or_default()
            .push(attempt);
    }
    let mut matchers = MatcherCatalogBuilder::with_builtins()?;
    for BinaryEvidence {
        id,
        selection,
        catalogs,
    } in request.binaries
    {
        let mut binary = BinaryJoin {
            id: &id,
            selection: &selection,
            cases: BTreeSet::new(),
            tests: BTreeMap::new(),
        };
        for fragment in catalogs {
            for registration in fragment.catalog.matchers {
                matchers.add_registration(ScenarioMatcherRegistration {
                    binary: &id,
                    module: &fragment.module,
                    registration,
                })?;
            }
            for feature in fragment.catalog.features {
                let mut sections = Vec::with_capacity(feature.sections.len());
                for section in feature.sections {
                    sections.push(convert_section(&mut join, &mut binary, section)?);
                }
                add_feature_sections(&mut join, feature.name, sections);
            }
        }
    }
    let unmatched: Vec<SavedAttempt> = join.attempts.into_values().flatten().collect();
    let features = join.features;
    let notes = build_run_notes(&read_issues, &unmatched);
    Ok(RunReport {
        schema_version: REPORT_SCHEMA_VERSION,
        run: ReportRun {
            id: request.id,
            started_at: request.started_at,
            finished_at: request.finished_at,
            workspace: request.workspace,
            runner: RunnerInfo {
                name: runner_spec.name.to_owned(),
                command: runner_command,
                arguments: request.runner_arguments,
                unit_label: "Test binary".to_owned(),
                language: "rust".to_owned(),
                unexpected_pass_hint: Some(".failing()".to_owned()),
                metadata,
            },
            exit: request.exit,
            provenance: request.provenance,
            filters: request.filters,
            timings: request.timings,
            details: request.details,
            notes,
        },
        settings: request.settings,
        matchers: matchers.finish(),
        features,
    })
}

fn build_run_notes(
    read_issues: &[AttemptReadIssue],
    unmatched: &[SavedAttempt],
) -> Vec<RunOutputBlock> {
    let mut notes = Vec::new();
    if !read_issues.is_empty() {
        let text = read_issues
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        notes.push(RunOutputBlock {
            label: "Unreadable attempt files".to_owned(),
            text,
        });
    }
    if !unmatched.is_empty() {
        notes.push(RunOutputBlock {
            label: "Unmatched attempt files".to_owned(),
            text: format_unmatched_attempts_note(unmatched),
        });
    }
    notes
}

struct ReportJoin<'run> {
    workspace: &'run Utf8Path,
    report_json: &'run Utf8Path,
    read_issues: &'run [AttemptReadIssue],
    outputs: RunOutputs,
    attempts: BTreeMap<ScenarioCase<String>, Vec<SavedAttempt>>,
    behaviors: BTreeMap<ReportBehaviorId, String>,
    features: Vec<ReportFeature>,
}

struct BinaryJoin<'run> {
    id: &'run str,
    selection: &'run TestSelection,
    cases: BTreeSet<ReportCaseAddress>,
    tests: BTreeMap<String, ReportCaseAddress>,
}

fn register_binary_case(
    binary: &mut BinaryJoin<'_>,
    case: &ReportCaseAddress,
    native_test: &str,
) -> Result<(), BuildReportRefusal> {
    if !binary.cases.insert(case.clone()) {
        return Err(BuildReportRefusal::DuplicateCase {
            binary: binary.id.to_owned(),
            case: case.clone(),
        });
    }
    if let Some(first) = binary.tests.get(native_test) {
        return Err(BuildReportRefusal::DuplicateTest {
            binary: binary.id.to_owned(),
            native_test: native_test.to_owned(),
            first: Box::new(first.clone()),
            second: Box::new(case.clone()),
        });
    }
    binary.tests.insert(native_test.to_owned(), case.clone());
    Ok(())
}

fn add_feature_sections(
    join: &mut ReportJoin<'_>,
    name: String,
    sections: Vec<ReportFeatureSection>,
) {
    match join
        .features
        .iter_mut()
        .find(|feature| feature.name == name)
    {
        Some(feature) => feature.sections.extend(sections),
        None => join.features.push(ReportFeature { name, sections }),
    }
}

fn take_case_attempts(join: &mut ReportJoin<'_>, case: &ReportCaseAddress) -> Vec<SavedAttempt> {
    let raw_case = raw_scenario_case(case);
    let Some(attempts) = join.attempts.remove(&raw_case) else {
        return Vec::new();
    };
    attempts
}

fn raw_scenario_case(case: &ReportCaseAddress) -> ScenarioCase<String> {
    match case {
        ReportCaseAddress::Single { behavior } => ScenarioCase::Single {
            behavior: behavior.as_str().to_owned(),
        },
        ReportCaseAddress::Example { behavior, key } => ScenarioCase::Example {
            behavior: behavior.as_str().to_owned(),
            key: key.as_str().to_owned(),
        },
    }
}

fn convert_section(
    join: &mut ReportJoin<'_>,
    binary: &mut BinaryJoin<'_>,
    section: FeatureSection<CatalogScenario>,
) -> Result<ReportFeatureSection, BuildReportRefusal> {
    match section {
        FeatureSection::Scenario { scenario } => Ok(ReportFeatureSection::Scenario {
            scenario: Box::new(convert_scenario(join, binary, scenario)?),
        }),
        FeatureSection::Rule { name, scenarios } => {
            let mut converted = Vec::with_capacity(scenarios.len());
            for scenario in scenarios {
                converted.push(convert_scenario(join, binary, scenario)?);
            }
            Ok(ReportFeatureSection::Rule {
                name,
                scenarios: converted,
            })
        }
    }
}

fn convert_scenario(
    join: &mut ReportJoin<'_>,
    binary: &mut BinaryJoin<'_>,
    scenario: CatalogScenario,
) -> Result<ReportScenario, BuildReportRefusal> {
    let behavior = ReportBehaviorId::try_from(scenario.behavior).map_err(|source| {
        BuildReportRefusal::InvalidBehavior {
            binary: binary.id.to_owned(),
            source,
        }
    })?;
    if let Some(first_binary) = join
        .behaviors
        .insert(behavior.clone(), binary.id.to_owned())
    {
        return Err(BuildReportRefusal::DuplicateBehavior {
            behavior,
            first_binary,
            second_binary: binary.id.to_owned(),
        });
    }
    let body = match scenario.body {
        ScenarioBody::ToDo => ReportScenarioBody::ToDo,
        ScenarioBody::Written { steps, run, cases } => {
            let wire_steps = convert_scenario_steps(&steps);
            let cases = convert_written_cases(join, binary, &behavior, &steps, &run, cases)?;
            ReportScenarioBody::Cases(Box::new(ReportScenarioCases {
                steps: wire_steps,
                cases,
            }))
        }
    };
    Ok(ReportScenario {
        behavior,
        sentence: scenario.sentence,
        tags: scenario.tags,
        unit: binary.id.to_owned(),
        body,
    })
}

fn convert_written_cases(
    join: &mut ReportJoin<'_>,
    binary: &mut BinaryJoin<'_>,
    behavior: &ReportBehaviorId,
    scenario_steps: &ScenarioSteps,
    run: &ScenarioRun,
    cases: ScenarioCases,
) -> Result<ReportCaseSet, BuildReportRefusal> {
    match cases {
        ScenarioCases::Single { native_test } => {
            let case = ReportCaseAddress::Single {
                behavior: behavior.clone(),
            };
            let outcome =
                convert_written_outcome(join, binary, &case, &native_test, scenario_steps, run)?;
            let rerun_command = resolve_rerun_command(&case, join.report_json);
            Ok(ReportCaseSet::Single {
                case: Box::new(ReportCase {
                    native_name: native_test,
                    rerun_command,
                    outcome,
                }),
            })
        }
        ScenarioCases::Examples { rows } => {
            let mut converted = Vec::with_capacity(rows.len());
            for row in rows {
                let key = ExampleKey::try_from(row.key).map_err(|source| {
                    BuildReportRefusal::InvalidExampleKey {
                        binary: binary.id.to_owned(),
                        behavior: behavior.clone(),
                        source,
                    }
                })?;
                let case = ReportCaseAddress::Example {
                    behavior: behavior.clone(),
                    key: key.clone(),
                };
                let outcome = convert_written_outcome(
                    join,
                    binary,
                    &case,
                    &row.native_test,
                    &row.steps,
                    run,
                )?;
                let rerun_command = resolve_rerun_command(&case, join.report_json);
                converted.push(ReportExampleCase {
                    key,
                    values: example_values_map(row.values),
                    steps: convert_scenario_steps(&row.steps),
                    case: ReportCase {
                        native_name: row.native_test,
                        rerun_command,
                        outcome,
                    },
                });
            }
            Ok(ReportCaseSet::Examples { rows: converted })
        }
    }
}

fn convert_written_outcome(
    join: &mut ReportJoin<'_>,
    binary: &mut BinaryJoin<'_>,
    case: &ReportCaseAddress,
    native_test: &str,
    steps: &ScenarioSteps,
    run: &ScenarioRun,
) -> Result<ReportCaseOutcome, BuildReportRefusal> {
    register_binary_case(binary, case, native_test)?;
    let attempts = take_case_attempts(join, case);
    let context = AttemptContext {
        workspace: join.workspace,
        steps,
    };
    match binary.selection.test(native_test) {
        None => Ok(ReportCaseOutcome::Incomplete {
            summary: "The runner did not report whether this test was selected.".to_owned(),
            earlier_attempts: attempts
                .into_iter()
                .map(|attempt| convert_unverified_attempt(attempt, context))
                .collect(),
            output: None,
            trace: None,
        }),
        Some(TestMatch::Excluded(exclusion)) => {
            Ok(excluded_outcome(exclusion, run, attempts, context))
        }
        Some(TestMatch::Selected) => {
            let lookup = CaseOutputLookup {
                binary: binary.id,
                native_test,
            };
            let evidence = take_case_evidence(&mut join.outputs, &lookup);
            Ok(selected_outcome(
                attempts,
                join.read_issues,
                evidence,
                context,
            ))
        }
    }
}
