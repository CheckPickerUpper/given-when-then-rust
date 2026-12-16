//! Combine the catalogs of a run's test binaries with their selections and recorded attempts.

mod attempt_records;
mod case_join;
mod case_search;
mod code_frame;
mod code_highlight;
mod comparison_html;
mod go_assertions;
mod go_case_evidence;
mod go_catalog;
mod go_interrupted_step;
mod go_run;
mod go_test_events;
mod group_disclosure;
mod luau_run;
mod luau_run_scope;
mod matcher_catalog;
mod native_case_events;
mod native_catalog;
mod output_colour;
mod panic_display;
mod printed_output;
mod problem_groups;
mod report_html;
mod report_settings;
mod report_text;
mod rerun_command;
mod run_comparison;
mod run_facts;
#[cfg(test)]
mod run_join_tests;
mod run_provenance;
mod run_report;
mod saved_report;
mod scenario_filter_view;
mod scenario_filters;
mod selected_results;
mod step_stack;
mod test_output;
mod test_selection;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufReader};

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::{
    CatalogFragment, CatalogScenario, Feature, FeatureSection, ScenarioBody, ScenarioCases,
    ScenarioRun, SkippedCases,
};
use given_when_then::scenario_run::{AttemptNumber, AttemptOutcome, ScenarioCase};
use given_when_then::{JsonDirectoryEntry, json_directory_entries};
use thiserror::Error;

pub use attempt_records::{
    AttemptOrderIssue, AttemptReadIssue, AttemptSequence, GleamPanicObservation,
    NativeAttemptResult, SavedAttempt, native_attempt_result,
};
use attempt_records::{AttemptRecords, order_case_attempts};
pub use code_frame::{CodeFrame, FramedPoint, FramedPosition, GoAssertionFrame, GoLineSource};
pub use code_highlight::CodeHighlightRefusal;
pub use comparison_html::render_comparison_html;
pub use go_assertions::{GoAssertionRefusal, GoMarkedBodyStop, GoMarkedCaseEnd};
pub use go_case_evidence::GoEventRefusal;
pub use go_catalog::{GoCatalogRefusal, GoMatcherCatalogRefusal};
pub use go_interrupted_step::GoInterruptionRefusal;
pub use go_run::{
    GoRetryHistory, GoRunDirectory, GoRunRefusal, GoStepsRefusal, read_go_run_directory,
    read_go_run_report,
};
pub use go_test_events::GoStreamRefusal;
pub use luau_run::{
    LuauCatalogRefusal, LuauRunDirectory, LuauRunRefusal, LuauStreamRefusal,
    read_luau_run_directory,
};
pub use luau_run_scope::{
    BuildStage, BuildStageName, BuildStageOutcome, CaseRetries, CatalogRead, FlakyResult,
    LuauBuild, LuauSources, SkippedScenarios,
};
use matcher_catalog::MatcherCatalogJoin;
pub use matcher_catalog::{
    CatalogMatcher, MatcherCatalog, MatcherConflict, MatcherDeclaration, MatcherSource,
};
pub use native_case_events::{NativeEventRefusal, NativeStepsRefusal, UnfinishedStep};
pub use report_html::{HtmlReportPaths, HtmlReportRefusal, render_html_report, write_html_report};
pub use report_settings::ReportSettings;
pub use report_text::verdict_text;
pub use rerun_command::{RerunTarget, RerunTargetRefusal, SavedCaseLocation};
pub use run_comparison::{
    ComparedEntry, ComparisonSide, ComparisonWriteRefusal, DuplicateComparisonCase, RunComparison,
    compare_run_reports, write_run_comparison_json,
};
pub use run_facts::{
    BuildPathReplay, CargoTargetExecution, CargoTargetExecutions, CargoTargetOutcome,
    ConfigFileReplay, DiscoveryEvidence, DiscoveryTiming, ExplicitManifestReplay, ManifestReplay,
    OdinTiming, RunFacts, RunIdentity, RunScope, RunnerExit, TestRunner,
};
pub use run_provenance::{
    BinaryDigest, BinaryReadFailure, GitReadFailure, ObservedIoError, RunObservation,
    SourceProvenance, UnreadableRunObservation, WorktreeStatus, compare_run_readings,
};
pub use run_report::{
    AttemptPrints, CaseFailure, CaseOutcome, CasePass, CasePlace, CaseProblem, CaseSection,
    CaseStatus, FlakyAttemptEvidence, IncompleteOutput, IncompleteReason, LocatedCase,
    LocatedCaseKind, ProblemKind, RecordedAttempt, RecordedAttempts, ReportCase, ReportCases,
    ReportExampleCase, ReportProblems, ReportScenario, ReportScenarioBody, RunReport, RunResult,
    SkippedCase, SkippedCaseDeclaration, SkippedScenario, StatusCount, StatusKind, TagCount,
    WrittenCase, WrittenScenario,
};
pub use saved_report::{
    ReportCompatibility, ReportReadRefusal, ReportWriteRefusal, read_run_report,
    write_attempt_record_json, write_run_report_json,
};
pub use scenario_filters::{
    ScenarioCriterion, ScenarioFilterRefusal, ScenarioFilters, ScenarioSelection,
    scenario_native_tests, select_scenario_tests,
};
pub use selected_results::SelectedResults;
pub use test_output::{
    CaseCapture, FlakyPolicy, FlakyRejection, GleamAttemptOutput, GleamRetryGap,
    JunitAttemptOutput, JunitCapture, JunitCaseOutput, JunitFlakyRejection, JunitOutput,
    JunitOutputAssignmentRefusal, JunitTestOutput, OdinRetryGap, OdinRetryIssue, OutputGap,
    OutputStream, RunOutputs, TestOutput, UnassignedJunitOutput, read_junit_outputs,
};
use test_output::{
    CaseOutputs, CaseTestEvidence, assign_case_outputs, assign_gleam_outputs, assign_junit_outputs,
    assign_saved_outputs,
};
use test_selection::TestMatch;
pub use test_selection::{
    Exclusion, IgnoredTests, LibtestListings, LibtestRunKind, NativeTest, NextestBinary,
    TestSelection, TestSelectionRefusal, catalog_tests,
};

/// One test binary of the run, with its test selection and decoded catalog fragments.
#[derive(Debug)]
pub struct BinaryEvidence {
    pub id: String,
    selection: TestSelection,
    catalogs: Vec<CatalogFragment>,
}

/// A runnable catalog case and the native test that can select it.
pub struct SelectedScenarioCase<'catalog> {
    pub case: ScenarioCase<&'catalog str>,
    pub native_test: &'catalog str,
}

impl BinaryEvidence {
    /// The catalog and exact test selection of an external project.
    #[must_use]
    pub fn from_catalog(id: String, catalog: CatalogFragment, selection: TestSelection) -> Self {
        Self {
            id,
            selection,
            catalogs: vec![catalog],
        }
    }

    /// Native case names the project will execute.
    pub fn selected_test_names(&self) -> impl Iterator<Item = &str> {
        self.selection.selected_test_names()
    }

    /// Written cases selected in this binary, including siblings of a native parameterized test.
    #[must_use]
    pub fn selected_scenario_cases(&self) -> Vec<SelectedScenarioCase<'_>> {
        let mut selected = Vec::new();
        for fragment in &self.catalogs {
            for feature in &fragment.catalog.features {
                for section in &feature.sections {
                    let scenarios = match section {
                        FeatureSection::Scenario { scenario } => std::slice::from_ref(scenario),
                        FeatureSection::Rule { scenarios, .. } => scenarios.as_slice(),
                    };
                    for scenario in scenarios {
                        select_scenario_cases(scenario, &self.selection, &mut selected);
                    }
                }
            }
        }
        selected
    }

    /// The number of catalog fragments read for this binary.
    #[must_use]
    pub fn catalog_count(&self) -> usize {
        self.catalogs.len()
    }
}

fn select_scenario_cases<'catalog>(
    scenario: &'catalog CatalogScenario,
    selection: &TestSelection,
    selected: &mut Vec<SelectedScenarioCase<'catalog>>,
) {
    let ScenarioBody::Written {
        run: ScenarioRun::Runs,
        cases,
        ..
    } = &scenario.body
    else {
        return;
    };
    let behavior = scenario.behavior.as_str();
    let candidate = |case, native_test| {
        matches!(selection.test(native_test), Some(TestMatch::Selected))
            .then_some(SelectedScenarioCase { case, native_test })
    };
    match cases {
        ScenarioCases::Single { native_test } => {
            if let Some(case) = candidate(ScenarioCase::Single { behavior }, native_test) {
                selected.push(case);
            }
        }
        ScenarioCases::Examples { rows } => {
            selected.extend(rows.iter().filter_map(|row| {
                candidate(
                    ScenarioCase::Example {
                        behavior,
                        key: &row.key,
                    },
                    &row.native_test,
                )
            }));
        }
    }
}

/// Why the run's catalogs cannot be joined into one report.
#[derive(Debug, Error)]
pub enum RunReportRefusal {
    #[error(transparent)]
    MatcherConflict(#[from] Box<MatcherConflict>),
    #[error("Cannot read the catalog directory {directory} of {binary}: {source}")]
    ReadCatalogDirectory {
        binary: String,
        directory: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot read an entry of the catalog directory {directory} of {binary}: {source}")]
    ReadCatalogEntry {
        binary: String,
        directory: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(
        "The catalog directory {directory} of {binary} holds a file whose name is not UTF-8: {name:?}"
    )]
    CatalogFileName {
        binary: String,
        directory: Utf8PathBuf,
        name: String,
    },
    #[error("Cannot open the catalog file {file}: {source}")]
    OpenCatalog {
        file: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot decode the catalog file {file}: {source}")]
    DecodeCatalog {
        file: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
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

/// Joins every binary's catalog with its selection, the run's saved attempts and the output of
/// each test that ran, and keeps the settings the page is drawn with. Each panic is framed with
/// the source lines around it, read from its file under `workspace_root`.
///
/// Features with the same name merge in the order they are first seen, binaries in
/// the given order and each binary's catalogs by module. The report includes every
/// declared case and keeps unreadable and unmatched attempts.
///
/// # Errors
/// Returns a refusal if the catalogs disagree on a matcher description or repeat
/// a behavior, case, or native test.
pub fn join_run_report(
    run: RunFacts,
    settings: ReportSettings,
    binaries: impl IntoIterator<Item = BinaryEvidence>,
    attempts_directory: &Utf8Path,
    workspace_root: &Utf8Path,
    outputs: RunOutputs,
) -> Result<RunReport, RunReportRefusal> {
    let AttemptRecords {
        mut attempts,
        read_issues,
    } = AttemptRecords::read(attempts_directory, workspace_root);
    if let RunOutputs::Odin { numbers, .. } = &outputs {
        for saved in &mut attempts {
            if let Some(number) = numbers.get(&saved.file) {
                saved.record.attempt = AttemptNumber::Odin { number: *number };
            }
        }
    }
    let mut join = RunJoin {
        read_issues: &read_issues,
        outputs: CaseOutputs::from(outputs),
        attempts: BTreeMap::new(),
        behaviors: BTreeMap::new(),
        features: Vec::new(),
    };
    let mut matchers = MatcherCatalogJoin::with_builtins()?;
    for attempt in attempts {
        join.attempts
            .entry(attempt.record.case.clone())
            .or_default()
            .push(attempt);
    }
    for BinaryEvidence {
        id,
        selection,
        catalogs,
    } in binaries
    {
        let mut binary_join = BinaryJoin {
            id: &id,
            runner: run.runner,
            selection: &selection,
            cases: BTreeSet::new(),
            tests: BTreeMap::new(),
        };
        for fragment in catalogs {
            for matcher in fragment.catalog.matchers {
                matchers.add_registration(&id, &fragment.module, matcher)?;
            }
            for feature in fragment.catalog.features {
                let sections = feature
                    .sections
                    .into_iter()
                    .map(|section| {
                        section.try_map(|scenario| join.scenario(&mut binary_join, scenario))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                join.add_sections(feature.name, sections);
            }
        }
    }
    let unmatched_attempts = join.attempts.into_values().flatten().collect();
    Ok(RunReport {
        run,
        settings,
        matcher_catalog: matchers.finish(),
        features: join.features,
        unmatched_attempts,
        read_issues,
    })
}

/// Reads the catalogs saved by one test binary, ordered by module and then file name.
///
/// # Errors
/// Returns the directory, file or decode error that prevented reading the catalogs.
pub fn read_binary_catalogs(
    id: String,
    selection: TestSelection,
    directory: &Utf8Path,
) -> Result<BinaryEvidence, RunReportRefusal> {
    let entries = json_directory_entries(directory).map_err(|source| {
        RunReportRefusal::ReadCatalogDirectory {
            binary: id.clone(),
            directory: directory.to_owned(),
            source,
        }
    })?;
    let mut fragments = Vec::new();
    for entry in entries {
        let name = match entry {
            JsonDirectoryEntry::File(name) => name,
            JsonDirectoryEntry::Unreadable(source) => {
                return Err(RunReportRefusal::ReadCatalogEntry {
                    binary: id.clone(),
                    directory: directory.to_owned(),
                    source,
                });
            }
            JsonDirectoryEntry::NonUtf8Name(name) => {
                return Err(RunReportRefusal::CatalogFileName {
                    binary: id.clone(),
                    directory: directory.to_owned(),
                    name: name.to_string_lossy().into_owned(),
                });
            }
        };
        let file = directory.join(&name);
        let input = File::open(&file).map_err(|source| RunReportRefusal::OpenCatalog {
            file: file.clone(),
            source,
        })?;
        let fragment: CatalogFragment = serde_json::from_reader(BufReader::new(input))
            .map_err(|source| RunReportRefusal::DecodeCatalog { file, source })?;
        fragments.push((fragment.module.clone(), name, fragment));
    }
    fragments.sort_by(|left, right| (&left.0, &left.1).cmp(&(&right.0, &right.1)));
    Ok(BinaryEvidence {
        id,
        selection,
        catalogs: fragments
            .into_iter()
            .map(|(_, _, fragment)| fragment)
            .collect(),
    })
}

/// What the join knows across all binaries of the run.
struct RunJoin<'run> {
    read_issues: &'run [AttemptReadIssue],
    outputs: CaseOutputs,
    attempts: BTreeMap<ScenarioCase<String>, Vec<SavedAttempt>>,
    /// Each behavior seen so far and the binary that declared it.
    behaviors: BTreeMap<String, String>,
    features: Vec<Feature<ReportScenario>>,
}

/// What the join knows about the binary whose catalogs it is reading.
struct BinaryJoin<'run> {
    id: &'run str,
    runner: TestRunner,
    selection: &'run TestSelection,
    cases: BTreeSet<ScenarioCase<String>>,
    tests: BTreeMap<String, ScenarioCase<String>>,
}

impl RunJoin<'_> {
    /// Appends sections to the Feature of that name, adding it when it is new.
    fn add_sections(&mut self, name: String, sections: Vec<FeatureSection<ReportScenario>>) {
        match self
            .features
            .iter_mut()
            .find(|feature| feature.name == name)
        {
            Some(feature) => feature.sections.extend(sections),
            None => self.features.push(Feature { name, sections }),
        }
    }

    fn scenario(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        scenario: CatalogScenario,
    ) -> Result<ReportScenario, RunReportRefusal> {
        let behavior = scenario.behavior;
        if let Some(first_binary) = self
            .behaviors
            .insert(behavior.clone(), binary.id.to_owned())
        {
            return Err(RunReportRefusal::DuplicateBehavior {
                behavior,
                first_binary,
                second_binary: binary.id.to_owned(),
            });
        }
        let body = match scenario.body {
            ScenarioBody::ToDo => ReportScenarioBody::ToDo,
            ScenarioBody::Skipped { reason, cases } => {
                let cases = self.skipped_cases(binary, &behavior, &reason, cases)?;
                ReportScenarioBody::Skipped(SkippedScenario { reason, cases })
            }
            ScenarioBody::Written { steps, run, cases } => {
                ReportScenarioBody::Written(Box::new(WrittenScenario {
                    steps: *steps,
                    run,
                    cases: self.cases(binary, &behavior, cases)?,
                }))
            }
        };
        Ok(ReportScenario {
            behavior,
            sentence: scenario.sentence,
            tags: scenario.tags,
            body,
        })
    }

    fn skipped_cases(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        behavior: &str,
        reason: &str,
        cases: SkippedCases,
    ) -> Result<Vec<SkippedCase>, RunReportRefusal> {
        let declared = match cases {
            SkippedCases::Single { native_test } => {
                vec![(SkippedCaseDeclaration::Single, native_test)]
            }
            SkippedCases::Examples { rows } => rows
                .into_iter()
                .map(|row| {
                    (
                        SkippedCaseDeclaration::Example {
                            key: row.key,
                            values: row.values,
                        },
                        row.native_test,
                    )
                })
                .collect(),
        };
        declared
            .into_iter()
            .map(|(declaration, native_test)| {
                let case = match &declaration {
                    SkippedCaseDeclaration::Single => ScenarioCase::Single {
                        behavior: behavior.to_owned(),
                    },
                    SkippedCaseDeclaration::Example { key, .. } => ScenarioCase::Example {
                        behavior: behavior.to_owned(),
                        key: key.clone(),
                    },
                };
                binary.register(&case, &native_test)?;
                let attempts = self.attempts.remove(&case).unwrap_or_default();
                for attempt in &attempts {
                    match &attempt.record.outcome {
                        AttemptOutcome::Skipped { reason: observed } if observed == reason => {}
                        outcome @ (AttemptOutcome::Skipped { .. }
                        | AttemptOutcome::Passed
                        | AttemptOutcome::Failed { .. }
                        | AttemptOutcome::Panicked(_)
                        | AttemptOutcome::NotYetProven(_)
                        | AttemptOutcome::UnexpectedPass(_)) => {
                            return Err(RunReportRefusal::ConflictingSkip {
                                file: attempt.file.clone(),
                                case,
                                reason: reason.to_owned(),
                                outcome: outcome.to_string(),
                            });
                        }
                    }
                }
                let exclusion = match binary.selection.test(&native_test) {
                    Some(TestMatch::Excluded(reason)) => reason,
                    Some(TestMatch::Selected) | None => Exclusion::AuthoredSkip,
                };
                Ok(SkippedCase {
                    binary: binary.id.to_owned(),
                    native_test,
                    declaration,
                    exclusion,
                    attempts,
                })
            })
            .collect()
    }

    fn cases(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        behavior: &str,
        cases: ScenarioCases,
    ) -> Result<ReportCases, RunReportRefusal> {
        Ok(match cases {
            ScenarioCases::Single { native_test } => ReportCases::Single {
                case: Box::new(self.case(
                    binary,
                    &ScenarioCase::Single {
                        behavior: behavior.to_owned(),
                    },
                    native_test,
                )?),
            },
            ScenarioCases::Examples { rows } => ReportCases::Examples {
                rows: rows
                    .into_iter()
                    .map(|row| {
                        let case = self.case(
                            binary,
                            &ScenarioCase::Example {
                                behavior: behavior.to_owned(),
                                key: row.key.clone(),
                            },
                            row.native_test,
                        )?;
                        Ok(ReportExampleCase {
                            key: row.key,
                            values: row.values,
                            steps: row.steps,
                            case,
                        })
                    })
                    .collect::<Result<_, RunReportRefusal>>()?,
            },
        })
    }

    fn case(
        &mut self,
        binary: &mut BinaryJoin<'_>,
        case: &ScenarioCase<String>,
        native_test: String,
    ) -> Result<ReportCase, RunReportRefusal> {
        binary.register(case, &native_test)?;
        let attempts = self.attempts.remove(case).into_iter().flatten().collect();
        let outcome = match binary.selection.test(&native_test) {
            None => CaseOutcome::Incomplete {
                reason: IncompleteReason::MissingTestSelection,
                attempts,
                output: IncompleteOutput::Unchecked,
            },
            Some(TestMatch::Excluded(exclusion)) => excluded_outcome(exclusion, attempts),
            Some(TestMatch::Selected) => selected_outcome(
                attempts,
                self.read_issues,
                self.outputs.take(binary.id, &native_test, case),
            ),
        };
        Ok(ReportCase {
            binary: binary.id.to_owned(),
            native_test,
            outcome,
            native_assertions: Vec::new(),
        })
    }
}

impl BinaryJoin<'_> {
    fn register(
        &mut self,
        case: &ScenarioCase<String>,
        native_test: &str,
    ) -> Result<(), RunReportRefusal> {
        if !self.cases.insert(case.clone()) {
            return Err(RunReportRefusal::DuplicateCase {
                binary: self.id.to_owned(),
                case: case.clone(),
            });
        }
        if let Some(first) = self.tests.get(native_test) {
            if matches!((self.runner, first, case), (TestRunner::Odin, ScenarioCase::Example { behavior: left, .. }, ScenarioCase::Example { behavior: right, .. }) if left == right)
            {
                return Ok(());
            }
            return Err(RunReportRefusal::DuplicateTest {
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

/// The outcome of a case the runner's selection left out: not run, unless an attempt was saved.
fn excluded_outcome(exclusion: Exclusion, attempts: Vec<SavedAttempt>) -> CaseOutcome {
    if attempts.is_empty() {
        return CaseOutcome::NotRun { exclusion };
    }
    CaseOutcome::Incomplete {
        reason: IncompleteReason::ResultForExcludedTest { exclusion },
        attempts,
        output: IncompleteOutput::Unchecked,
    }
}

/// The outcome of a selected case, including a runner rejection even when attempts are unverified.
fn selected_outcome(
    attempts: Vec<SavedAttempt>,
    read_issues: &[AttemptReadIssue],
    evidence: CaseTestEvidence,
) -> CaseOutcome {
    match (evidence, ordered_case_attempts(attempts, read_issues)) {
        (CaseTestEvidence::Ordinary { output }, Ok(attempts)) => CaseOutcome::Ran {
            attempts: assign_case_outputs(attempts, output),
        },
        (
            CaseTestEvidence::Ordinary { output },
            Err(UnverifiedCaseAttempts { reason, attempts }),
        ) => CaseOutcome::Incomplete {
            reason,
            attempts,
            output: IncompleteOutput::Checked {
                capture: Box::new(output.for_incomplete_case()),
            },
        },
        (CaseTestEvidence::RejectedFlaky { rejection, outputs }, Ok(attempts)) => {
            CaseOutcome::RejectedFlaky {
                evidence: FlakyAttemptEvidence::Ordered {
                    attempts: assign_junit_outputs(&rejection.junit, attempts, outputs),
                },
                rejection: FlakyRejection::Junit(rejection),
            }
        }
        (CaseTestEvidence::IncompleteGleamRetry { captures, gap }, Ok(attempts)) => {
            CaseOutcome::IncompleteRetry {
                reason: IncompleteReason::GleamRetryMissing {
                    attempt: gap.attempt,
                    exit: gap.exit,
                },
                stream: gap.log,
                output: gap.output,
                earlier: Box::new(assign_gleam_outputs(attempts, &captures)),
            }
        }
        (
            CaseTestEvidence::IncompleteGleamRetry { gap, .. },
            Err(UnverifiedCaseAttempts { reason, attempts }),
        ) => CaseOutcome::Incomplete {
            reason,
            attempts,
            output: IncompleteOutput::Merged { text: gap.output },
        },
        (CaseTestEvidence::IncompleteOdinRetry { directory, gap }, Ok(attempts)) => {
            CaseOutcome::IncompleteRetry {
                reason: IncompleteReason::OdinRetryMissing {
                    attempt: gap.attempt,
                    exit: gap.exit,
                    directory: gap.directory,
                    issue: Box::new(gap.issue),
                },
                stream: gap.log,
                output: gap.output,
                earlier: Box::new(assign_saved_outputs(
                    attempts,
                    &OutputGap::OdinNativeLog { directory },
                )),
            }
        }
        (
            CaseTestEvidence::IncompleteOdinRetry { gap, .. },
            Err(UnverifiedCaseAttempts { reason, attempts }),
        ) => CaseOutcome::Incomplete {
            reason,
            attempts,
            output: IncompleteOutput::Merged { text: gap.output },
        },
        (
            CaseTestEvidence::RejectedFlaky { rejection, outputs },
            Err(UnverifiedCaseAttempts { reason, attempts }),
        ) => CaseOutcome::RejectedFlaky {
            evidence: FlakyAttemptEvidence::Unverified {
                reason,
                attempts,
                output: Box::new(outputs),
            },
            rejection: FlakyRejection::Junit(rejection),
        },
    }
}

struct UnverifiedCaseAttempts {
    reason: IncompleteReason,
    attempts: Vec<SavedAttempt>,
}

fn ordered_case_attempts(
    attempts: Vec<SavedAttempt>,
    read_issues: &[AttemptReadIssue],
) -> Result<AttemptSequence<SavedAttempt>, UnverifiedCaseAttempts> {
    if !read_issues.is_empty() {
        return Err(UnverifiedCaseAttempts {
            reason: IncompleteReason::UnreadableResults,
            attempts,
        });
    }
    let mut attempts =
        order_case_attempts(attempts).map_err(|unordered| UnverifiedCaseAttempts {
            reason: IncompleteReason::AttemptOrder {
                issue: unordered.issue,
            },
            attempts: unordered.attempts,
        })?;
    let Some(latest) = attempts.pop() else {
        return Err(UnverifiedCaseAttempts {
            reason: IncompleteReason::MissingResult,
            attempts,
        });
    };
    Ok(AttemptSequence {
        latest,
        earlier: attempts,
    })
}
