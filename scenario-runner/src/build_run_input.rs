use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;
use given_when_then::scenario_catalog::{
    CatalogScenario, FeatureSection, ScenarioBody, ScenarioCases, ScenarioRun, ScenarioSteps,
    SkippedCases,
};
use given_when_then::scenario_run::{AttemptOutcome, ScenarioCase};
use jiff::Timestamp;
use thiserror::Error;

use crate::attempt_conversion::{
    convert_unverified_attempt, example_values_map, format_unmatched_attempts_note,
};
use crate::attempt_records::{
    AttemptReadIssue, AttemptRecords, SavedAttempt, read_attempt_records,
};
use crate::case_outcome::{
    ExclusionKind, classify_exclusion, excluded_outcome, rerun_command_spec, selected_outcome,
};
use crate::catalog_tests::BinaryEvidence;
use crate::junit_output::{CaseOutputLookup, RunOutputs, take_case_evidence};
use crate::matcher_catalog::{MatcherCatalogBuilder, MatcherConflict, ScenarioMatcherRegistration};
use crate::report_tool::ResolvedSettings;
use crate::run_input_wire::{
    AppliedFilters, CaseInputOutcome, InputCase, InputScenario, InputScenarioBody,
    RUN_INPUT_SCHEMA_VERSION, RunDetail, RunInput, RunOutputBlock, RunProvenance, RunTiming,
    RunnerExit, RunnerInfo, WireFeature, WireFeatureSection,
};
use crate::rust_metadata::{RustRunMetadata, RustRunnerKind};
use crate::step_conversion::{convert_scenario_steps, empty_wire_steps};
use crate::test_selection::{TestMatch, TestSelection};

pub(crate) struct BuildRunInputRequest {
    pub(crate) id: String,
    pub(crate) started_at: Timestamp,
    pub(crate) finished_at: Timestamp,
    pub(crate) workspace: Utf8PathBuf,
    pub(crate) runner_kind: RustRunnerKind,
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
pub(crate) enum BuildRunInputRefusal {
    #[error(transparent)]
    MatcherConflict(#[from] Box<MatcherConflict>),
    #[error("Cannot encode Rust runner metadata: {0}")]
    EncodeMetadata(#[source] serde_json::Error),
    #[error("Behavior ID {behavior:?} is declared in {first_binary} and again in {second_binary}")]
    DuplicateBehavior {
        behavior: String,
        first_binary: String,
        second_binary: String,
    },
    #[error("The catalog of {binary} repeats case {case:?}")]
    DuplicateCase {
        binary: String,
        case: ScenarioCase<String>,
    },
    #[error(
        "The catalog of {binary} gives native test {native_test:?} to both {first:?} and {second:?}"
    )]
    DuplicateTest {
        binary: String,
        native_test: String,
        first: Box<ScenarioCase<String>>,
        second: Box<ScenarioCase<String>>,
    },
    #[error("{file} records {outcome} for {case}, which declares a skip with reason {reason:?}")]
    ConflictingSkip {
        file: Utf8PathBuf,
        case: ScenarioCase<String>,
        reason: String,
        outcome: String,
    },
}

pub(crate) fn build_run_input(
    request: BuildRunInputRequest,
) -> Result<RunInput, BuildRunInputRefusal> {
    let AttemptRecords {
        attempts,
        read_issues,
    } = read_attempt_records(&request.attempts_directory);
    let metadata = serde_json::to_value(&request.runner_metadata)
        .map_err(BuildRunInputRefusal::EncodeMetadata)?;
    let (runner_name, runner_command) = runner_identity(request.runner_kind);
    let mut join = RunInputJoin {
        runner_name,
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
                    sections.push(join.convert_section(&mut binary, section)?);
                }
                join.add_sections(feature.name, sections);
            }
        }
    }
    let unmatched: Vec<SavedAttempt> = join.attempts.into_values().flatten().collect();
    let notes = build_run_notes(&read_issues, &unmatched);
    Ok(RunInput {
        schema_version: RUN_INPUT_SCHEMA_VERSION,
        id: request.id,
        started_at: request.started_at,
        finished_at: request.finished_at,
        workspace: request.workspace,
        runner: RunnerInfo {
            name: runner_name.to_owned(),
            command: runner_command,
            arguments: request.runner_arguments,
            unit_label: "Test binary".to_owned(),
            language: "rust".to_owned(),
            unexpected_pass_hint: Some(".failing()".to_owned()),
            metadata,
        },
        settings: Some(request.settings),
        exit: request.exit,
        provenance: request.provenance,
        filters: request.filters,
        timings: request.timings,
        details: request.details,
        notes,
        empty_verdict: None,
        matchers: matchers.finish(),
        features: join.features,
    })
}

fn runner_identity(kind: RustRunnerKind) -> (&'static str, Vec<String>) {
    match kind {
        RustRunnerKind::Test => ("cargo test", vec!["cargo".to_owned(), "test".to_owned()]),
        RustRunnerKind::Nextest => (
            "cargo nextest",
            vec!["cargo".to_owned(), "nextest".to_owned(), "run".to_owned()],
        ),
    }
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
            ansi: false,
        });
    }
    if !unmatched.is_empty() {
        notes.push(RunOutputBlock {
            label: "Unmatched attempt files".to_owned(),
            text: format_unmatched_attempts_note(unmatched),
            ansi: false,
        });
    }
    notes
}

struct SkippedScenarioSpec<'scenario> {
    behavior: &'scenario str,
    reason: &'scenario str,
}

struct SkippedCaseInput {
    case: ScenarioCase<String>,
    key: Option<String>,
    values: Option<serde_json::Map<String, serde_json::Value>>,
    native_test: String,
}

struct RunInputJoin<'run> {
    runner_name: &'static str,
    read_issues: &'run [AttemptReadIssue],
    outputs: RunOutputs,
    attempts: BTreeMap<ScenarioCase<String>, Vec<SavedAttempt>>,
    behaviors: BTreeMap<String, String>,
    features: Vec<WireFeature>,
}

struct BinaryJoin<'run> {
    id: &'run str,
    selection: &'run TestSelection,
    cases: BTreeSet<ScenarioCase<String>>,
    tests: BTreeMap<String, ScenarioCase<String>>,
}

impl BinaryJoin<'_> {
    fn register(
        &mut self,
        case: &ScenarioCase<String>,
        native_test: &str,
    ) -> Result<(), BuildRunInputRefusal> {
        if !self.cases.insert(case.clone()) {
            return Err(BuildRunInputRefusal::DuplicateCase {
                binary: self.id.to_owned(),
                case: case.clone(),
            });
        }
        if let Some(first) = self.tests.get(native_test) {
            return Err(BuildRunInputRefusal::DuplicateTest {
                binary: self.id.to_owned(),
                native_test: native_test.to_owned(),
                first: Box::new(first.clone()),
                second: Box::new(case.clone()),
            });
        }
        self.tests.insert(native_test.to_owned(), case.clone());
        Ok(())
    }
}

impl RunInputJoin<'_> {
    fn add_sections(&mut self, name: String, sections: Vec<WireFeatureSection>) {
        match self
            .features
            .iter_mut()
            .find(|feature| feature.name == name)
        {
            Some(feature) => feature.sections.extend(sections),
            None => self.features.push(WireFeature { name, sections }),
        }
    }

    fn take_case_attempts(&mut self, case: &ScenarioCase<String>) -> Vec<SavedAttempt> {
        let Some(attempts) = self.attempts.remove(case) else {
            return Vec::new();
        };
        attempts
    }

    fn convert_section(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        section: FeatureSection<CatalogScenario>,
    ) -> Result<WireFeatureSection, BuildRunInputRefusal> {
        match section {
            FeatureSection::Scenario { scenario } => Ok(WireFeatureSection::Scenario {
                scenario: Box::new(self.convert_scenario(binary, scenario)?),
            }),
            FeatureSection::Rule { name, scenarios } => {
                let mut converted = Vec::with_capacity(scenarios.len());
                for scenario in scenarios {
                    converted.push(self.convert_scenario(binary, scenario)?);
                }
                Ok(WireFeatureSection::Rule {
                    name,
                    scenarios: converted,
                })
            }
        }
    }

    fn convert_scenario(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        scenario: CatalogScenario,
    ) -> Result<InputScenario, BuildRunInputRefusal> {
        let behavior = scenario.behavior;
        if let Some(first_binary) = self
            .behaviors
            .insert(behavior.clone(), binary.id.to_owned())
        {
            return Err(BuildRunInputRefusal::DuplicateBehavior {
                behavior,
                first_binary,
                second_binary: binary.id.to_owned(),
            });
        }
        let body = match scenario.body {
            ScenarioBody::ToDo => InputScenarioBody::ToDo,
            ScenarioBody::Skipped { reason, cases } => {
                let spec = SkippedScenarioSpec {
                    behavior: &behavior,
                    reason: &reason,
                };
                let cases = self.convert_skipped_cases(binary, &spec, cases)?;
                InputScenarioBody::Cases {
                    steps: empty_wire_steps(),
                    cases,
                }
            }
            ScenarioBody::Written { steps, run, cases } => {
                let wire_steps = convert_scenario_steps(&steps);
                let cases = self.convert_written_cases(binary, &behavior, &steps, &run, cases)?;
                InputScenarioBody::Cases {
                    steps: wire_steps,
                    cases,
                }
            }
        };
        Ok(InputScenario {
            behavior,
            sentence: scenario.sentence,
            tags: scenario
                .tags
                .into_iter()
                .map(|tag| tag.as_str().to_owned())
                .collect(),
            unit: binary.id.to_owned(),
            position: None,
            body,
        })
    }

    fn convert_skipped_cases(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        spec: &SkippedScenarioSpec<'_>,
        cases: SkippedCases,
    ) -> Result<Vec<InputCase>, BuildRunInputRefusal> {
        match cases {
            SkippedCases::Single { native_test } => {
                let input = SkippedCaseInput {
                    case: ScenarioCase::Single {
                        behavior: spec.behavior.to_owned(),
                    },
                    key: None,
                    values: None,
                    native_test,
                };
                Ok(vec![self.convert_skipped_case(
                    binary,
                    input,
                    spec.reason,
                )?])
            }
            SkippedCases::Examples { rows } => {
                let mut result = Vec::with_capacity(rows.len());
                for row in rows {
                    let input = SkippedCaseInput {
                        case: ScenarioCase::Example {
                            behavior: spec.behavior.to_owned(),
                            key: row.key.clone(),
                        },
                        key: Some(row.key),
                        values: example_values_map(row.values),
                        native_test: row.native_test,
                    };
                    result.push(self.convert_skipped_case(binary, input, spec.reason)?);
                }
                Ok(result)
            }
        }
    }

    fn convert_skipped_case(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        input: SkippedCaseInput,
        reason: &str,
    ) -> Result<InputCase, BuildRunInputRefusal> {
        binary.register(&input.case, &input.native_test)?;
        let attempts = self.take_case_attempts(&input.case);
        for attempt in &attempts {
            match &attempt.record.outcome {
                AttemptOutcome::Skipped { reason: observed } if observed == reason => {}
                outcome @ (AttemptOutcome::Skipped { .. }
                | AttemptOutcome::Passed
                | AttemptOutcome::Failed { .. }
                | AttemptOutcome::Panicked(_)
                | AttemptOutcome::NotYetProven(_)
                | AttemptOutcome::UnexpectedPass(_)) => {
                    return Err(BuildRunInputRefusal::ConflictingSkip {
                        file: attempt.file.clone(),
                        case: input.case,
                        reason: reason.to_owned(),
                        outcome: outcome.to_string(),
                    });
                }
            }
        }
        let detail = match binary.selection.test(&input.native_test) {
            Some(TestMatch::Excluded(exclusion)) => match classify_exclusion(exclusion) {
                ExclusionKind::Ignored => None,
                ExclusionKind::Other(reason_text) => Some(reason_text.to_owned()),
            },
            Some(TestMatch::Selected) | None => None,
        };
        Ok(InputCase {
            key: input.key,
            native_name: input.native_test,
            values: input.values,
            steps: None,
            rerun_command: None,
            outcome: CaseInputOutcome::NotRun {
                summary: reason.to_owned(),
                detail,
                authored_skip: true,
                progress: None,
            },
        })
    }

    fn convert_written_cases(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        behavior: &str,
        scenario_steps: &ScenarioSteps,
        run: &ScenarioRun,
        cases: ScenarioCases,
    ) -> Result<Vec<InputCase>, BuildRunInputRefusal> {
        match cases {
            ScenarioCases::Single { native_test } => {
                let case = ScenarioCase::Single {
                    behavior: behavior.to_owned(),
                };
                let outcome =
                    self.convert_written_outcome(binary, &case, &native_test, scenario_steps, run)?;
                Ok(vec![InputCase {
                    key: None,
                    native_name: native_test,
                    values: None,
                    steps: None,
                    rerun_command: Some(rerun_command_spec(&case)),
                    outcome,
                }])
            }
            ScenarioCases::Examples { rows } => {
                let mut converted = Vec::with_capacity(rows.len());
                for row in rows {
                    let case = ScenarioCase::Example {
                        behavior: behavior.to_owned(),
                        key: row.key.clone(),
                    };
                    let outcome = self.convert_written_outcome(
                        binary,
                        &case,
                        &row.native_test,
                        &row.steps,
                        run,
                    )?;
                    converted.push(InputCase {
                        key: Some(row.key),
                        native_name: row.native_test,
                        values: example_values_map(row.values),
                        steps: Some(convert_scenario_steps(&row.steps)),
                        rerun_command: Some(rerun_command_spec(&case)),
                        outcome,
                    });
                }
                Ok(converted)
            }
        }
    }

    fn convert_written_outcome(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        case: &ScenarioCase<String>,
        native_test: &str,
        steps: &ScenarioSteps,
        run: &ScenarioRun,
    ) -> Result<CaseInputOutcome, BuildRunInputRefusal> {
        binary.register(case, native_test)?;
        let attempts = self.take_case_attempts(case);
        match binary.selection.test(native_test) {
            None => Ok(CaseInputOutcome::Incomplete {
                summary: "The runner did not report whether this test was selected.".to_owned(),
                earlier_attempts: attempts
                    .into_iter()
                    .map(|attempt| convert_unverified_attempt(attempt, steps, self.runner_name))
                    .collect(),
                output: None,
                log_path: None,
            }),
            Some(TestMatch::Excluded(exclusion)) => Ok(excluded_outcome(
                exclusion,
                run,
                attempts,
                steps,
                self.runner_name,
            )),
            Some(TestMatch::Selected) => {
                let lookup = CaseOutputLookup {
                    binary: binary.id,
                    native_test,
                };
                let evidence = take_case_evidence(&mut self.outputs, &lookup);
                Ok(selected_outcome(
                    attempts,
                    self.read_issues,
                    evidence,
                    steps,
                    self.runner_name,
                ))
            }
        }
    }
}
