//! The typed run report that both the saved JSON and the HTML page are written from.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::num::NonZeroUsize;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::{Feature, FeatureSection, ScenarioRun, ScenarioSteps, Tag};
use given_when_then::scenario_run::{
    AttemptOutcome, ExpectedFailure, NativeAssertion, NativeFailure, NativeStepTrace, Panic,
    RecordedStep, ScenarioCase, ScenarioProgress, UnexpectedPass,
};
use serde::{Deserialize, Serialize};
use strum::IntoEnumIterator;

use super::attempt_records::{
    AttemptOrderIssue, AttemptReadIssue, AttemptSequence, NativeAttemptResult, SavedAttempt,
    attempts_in_order, native_attempt_result,
};
use super::code_frame::FramedPosition;
use super::matcher_catalog::MatcherCatalog;
use super::report_settings::ReportSettings;
use super::run_facts::RunFacts;
use super::test_output::{
    CaseCapture, FlakyRejection, JunitAttemptOutput, JunitCapture, OutputGap, TestOutput,
    UnassignedJunitOutput,
};
use super::test_selection::Exclusion;

/// Every declared case of one run with its outcome, plus the attempts and read
/// failures that belong to no case.
#[derive(Debug, Deserialize, Serialize)]
pub struct RunReport {
    pub run: RunFacts,
    pub settings: ReportSettings,
    pub matcher_catalog: MatcherCatalog,
    pub features: Vec<Feature<ReportScenario>>,
    pub unmatched_attempts: Vec<SavedAttempt>,
    pub read_issues: Vec<AttemptReadIssue>,
}

impl RunReport {
    /// Every declared case of the report with the Feature, Rule and scenario it sits in, in
    /// report order.
    #[must_use]
    pub fn located_cases(&self) -> Vec<LocatedCase<'_>> {
        let mut located = Vec::new();
        for feature in &self.features {
            for section in &feature.sections {
                match section {
                    FeatureSection::Scenario { scenario } => {
                        located.extend(scenario_cases(
                            &feature.name,
                            CaseSection::Feature,
                            scenario,
                        ));
                    }
                    FeatureSection::Rule { name, scenarios } => {
                        let rule = CaseSection::Rule {
                            name: name.as_str(),
                        };
                        for scenario in scenarios {
                            located.extend(scenario_cases(&feature.name, rule, scenario));
                        }
                    }
                }
            }
        }
        located
    }

    /// Each tag a scenario of the report carries, once, in the order the report first shows it.
    #[must_use]
    pub fn tags(&self) -> Vec<&Tag> {
        self.tag_counts().into_iter().map(|item| item.tag).collect()
    }

    /// Each tag a scenario of the report carries and how many catalog cases carry it, in the
    /// order the report first shows it.
    #[must_use]
    pub fn tag_counts(&self) -> Vec<TagCount<'_>> {
        struct SeenTag<'report> {
            first_seen: usize,
            entry: TagCount<'report>,
        }

        let mut seen: BTreeMap<&str, SeenTag<'_>> = BTreeMap::new();
        let mut case_tags: BTreeSet<&str> = BTreeSet::new();
        for located in self.located_cases() {
            case_tags.clear();
            for tag in &located.place.scenario.tags {
                let name = tag.as_str();
                if !case_tags.insert(name) {
                    continue;
                }
                let next_order = seen.len();
                match seen.entry(name) {
                    Entry::Vacant(slot) => {
                        slot.insert(SeenTag {
                            first_seen: next_order,
                            entry: TagCount { tag, count: 1 },
                        });
                    }
                    Entry::Occupied(mut slot) => {
                        slot.get_mut().entry.count += 1;
                    }
                }
            }
        }
        let mut ordered: Vec<SeenTag<'_>> = seen.into_values().collect();
        ordered.sort_by_key(|item| item.first_seen);
        ordered.into_iter().map(|item| item.entry).collect()
    }

    /// How many cases ended in each status, to-do cases included, in the order the page lists
    /// them. A status no case ended in is left out.
    #[must_use]
    pub fn status_counts(&self) -> Vec<StatusCount> {
        case_status_counts(
            self.located_cases()
                .iter()
                .map(|located| StatusKind::from(located.status())),
        )
    }

    /// The worst status and the total number of cases in the run.
    #[must_use]
    pub fn run_result(&self) -> RunResult {
        let counts = self.status_counts();
        match counts.split_first() {
            None => RunResult::NoScenarios,
            Some((worst, others)) => RunResult::Cases {
                worst: *worst,
                total: worst
                    .cases
                    .saturating_add(others.iter().map(|count| count.cases.get()).sum()),
            },
        }
    }

    /// The cases the page lists under its problems: each case that failed, passed unexpectedly, or
    /// has no result.
    #[must_use]
    pub fn problems(&self) -> ReportProblems<'_> {
        let problems: Vec<CaseProblem<'_>> = self
            .located_cases()
            .into_iter()
            .filter_map(|located| match located.case {
                LocatedCaseKind::ToDo | LocatedCaseKind::Skipped { .. } => None,
                LocatedCaseKind::Written { written, case } => {
                    let problem = match case.report_case().outcome.status::<Infallible>() {
                        CaseStatus::Failed { failure } => ProblemKind::Failed { failure },
                        CaseStatus::UnexpectedPass {
                            unexpected_pass,
                            output,
                            ..
                        } => ProblemKind::UnexpectedPass {
                            unexpected_pass,
                            output,
                        },
                        CaseStatus::Incomplete { reason } => ProblemKind::Incomplete { reason },
                        CaseStatus::NotYetProven { .. }
                        | CaseStatus::Passed(_)
                        | CaseStatus::NotRun { .. } => return None,
                    };
                    Some(CaseProblem {
                        place: located.place,
                        written,
                        case,
                        problem,
                    })
                }
            })
            .collect();
        if problems.is_empty() {
            return ReportProblems::NoProblems;
        }
        ReportProblems::Found { problems }
    }
}

pub(crate) fn case_status_counts(kinds: impl IntoIterator<Item = StatusKind>) -> Vec<StatusCount> {
    let kinds: Vec<StatusKind> = kinds.into_iter().collect();
    StatusKind::iter()
        .filter_map(|kind| {
            let cases = NonZeroUsize::new(kinds.iter().filter(|&&found| found == kind).count())?;
            Some(StatusCount { kind, cases })
        })
        .collect()
}

/// The cases of one scenario, each placed in the Feature and Rule the scenario sits in. A to-do
/// scenario is one to-do case.
fn scenario_cases<'report>(
    feature: &'report str,
    section: CaseSection<'report>,
    scenario: &'report ReportScenario,
) -> impl Iterator<Item = LocatedCase<'report>> {
    let place = CasePlace {
        feature,
        section,
        scenario,
    };
    scenario
        .cases()
        .into_iter()
        .map(move |case| LocatedCase { place, case })
}

/// A declared scenario: its behavior ID, its sentence, and the outcome of each case unless it is
/// still to do.
#[derive(Debug, Deserialize, Serialize)]
pub struct ReportScenario {
    pub behavior: String,
    pub sentence: String,
    pub tags: Vec<Tag>,
    pub body: ReportScenarioBody,
}

impl ReportScenario {
    pub(crate) fn cases(&self) -> Vec<LocatedCaseKind<'_>> {
        match &self.body {
            ReportScenarioBody::ToDo => vec![LocatedCaseKind::ToDo],
            ReportScenarioBody::Skipped(skipped) => skipped
                .cases
                .iter()
                .map(|case| LocatedCaseKind::Skipped {
                    reason: &skipped.reason,
                    case,
                })
                .collect(),
            ReportScenarioBody::Written(written) => {
                let written_case = |case| LocatedCaseKind::Written { written, case };
                match &written.cases {
                    ReportCases::Single { case } => {
                        vec![written_case(WrittenCase::Single { case })]
                    }
                    ReportCases::Examples { rows } => rows
                        .iter()
                        .map(|example| written_case(WrittenCase::Example { example }))
                        .collect(),
                }
            }
        }
    }
}

/// A scenario with its steps written and an outcome per case, or one still to do, which has no
/// steps and no case that could run.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportScenarioBody {
    Written(Box<WrittenScenario>),
    Skipped(SkippedScenario),
    ToDo,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SkippedScenario {
    pub reason: String,
    pub cases: Vec<SkippedCase>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SkippedCase {
    pub binary: String,
    pub native_test: String,
    pub declaration: SkippedCaseDeclaration,
    pub exclusion: Exclusion,
    pub attempts: Vec<SavedAttempt>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkippedCaseDeclaration {
    Single,
    Example {
        key: String,
        values: serde_json::Value,
    },
}

/// A scenario's steps, whether its tests run or are skipped, and the outcome of each case.
#[derive(Debug, Deserialize, Serialize)]
pub struct WrittenScenario {
    pub steps: ScenarioSteps,
    pub run: ScenarioRun,
    pub cases: ReportCases,
}

/// Whether a scenario ran as one case or once per example.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportCases {
    Single { case: Box<ReportCase> },
    Examples { rows: Vec<ReportExampleCase> },
}

/// One example of a scenario, its values, filled step sentences and outcome.
#[derive(Debug, Deserialize, Serialize)]
pub struct ReportExampleCase {
    pub key: String,
    pub values: serde_json::Value,
    pub steps: ScenarioSteps,
    pub case: ReportCase,
}

/// The native test of one case, the binary it belongs to, and how it ended in this run.
#[derive(Debug, Deserialize, Serialize)]
pub struct ReportCase {
    pub binary: String,
    pub native_test: String,
    pub outcome: CaseOutcome,
    /// Observations from a Go case that did not establish an assertion outcome.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_assertions: Vec<NativeAssertion<FramedPosition>>,
}

/// What the run established about one case.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CaseOutcome {
    /// The runner selected the case and saved every attempt it made, and the run has what the
    /// test printed or why it has none.
    Ran { attempts: RecordedAttempts },
    /// The runner applied its flaky-test policy to a case whose final native attempt passed.
    RejectedFlaky {
        evidence: FlakyAttemptEvidence,
        rejection: FlakyRejection,
    },
    /// The runner's selection left the case out and no attempt was saved.
    NotRun { exclusion: Exclusion },
    /// Go reported the author's skip before entering the scenario's first step.
    AuthoredSkipped { output: String },
    NativeSkipped {
        progress: ScenarioProgress,
        output: String,
    },
    /// The run cannot say whether the case passed.
    Incomplete {
        reason: IncompleteReason,
        attempts: Vec<SavedAttempt>,
        output: IncompleteOutput,
    },
    /// A retry did not establish a result after one or more verified attempts.
    IncompleteRetry {
        reason: IncompleteReason,
        stream: Utf8PathBuf,
        output: String,
        earlier: Box<AttemptSequence<RecordedAttempt>>,
    },
}

/// Whether JUnit evidence was looked up for a case without a verified scenario result.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IncompleteOutput {
    Merged {
        text: String,
    },
    /// The runner did not positively select the case, so its JUnit entry was not looked up.
    Unchecked,
    /// The JUnit lookup has its own evidence even when the saved scenario result is unverified.
    Checked {
        capture: Box<CaseCapture>,
    },
}

pub(crate) enum CaseOutputEvidence<'report> {
    Merged(&'report str),
    UnassignedJunit(UnassignedOutput<'report>),
    IncompleteCaptureGap(&'report OutputGap),
}

pub(crate) enum UnassignedOutput<'report> {
    Mismatched(&'report UnassignedJunitOutput),
    Incomplete {
        path: &'report Utf8Path,
        capture: &'report JunitCapture,
    },
    RejectedFlaky(&'report AttemptSequence<JunitAttemptOutput>),
}

/// The status a reader sees for one case. The variants are declared in the order the page lists
/// them. `StatusKind` is the same set without data, and each kind's label is the `serialize` text
/// on its variant.
///
/// `ToDo` is the to-do variant's payload: `()` for a located case, which can be to do, and
/// `Infallible` for a case's outcome, which never is, so a match on it names no to-do arm.
#[derive(Debug, strum::EnumDiscriminants)]
#[strum_discriminants(
    name(StatusKind),
    derive(strum::Display, strum::IntoStaticStr, strum::EnumIter, Serialize),
    serde(rename_all = "snake_case")
)]
pub enum CaseStatus<'report, ToDo> {
    /// The final attempt panicked or nextest rejected an eventual pass.
    #[strum_discriminants(strum(serialize = "Failed"))]
    Failed { failure: CaseFailure<'report> },
    /// The final attempt passed a `.failing()` comparison in `Then` unexpectedly.
    #[strum_discriminants(strum(serialize = "Unexpected pass"))]
    UnexpectedPass {
        attempt: &'report SavedAttempt,
        unexpected_pass: &'report UnexpectedPass<FramedPosition>,
        output: AttemptPrints<'report>,
    },
    /// The run cannot say whether the case passed.
    #[strum_discriminants(strum(serialize = "Incomplete"))]
    Incomplete { reason: &'report IncompleteReason },
    /// The final attempt's `.failing()` comparison in `Then` mismatched as expected.
    #[strum_discriminants(strum(serialize = "Not yet proven"))]
    NotYetProven {
        attempt: &'report SavedAttempt,
        expected_failure: &'report ExpectedFailure<FramedPosition>,
        output: AttemptPrints<'report>,
    },
    /// The final attempt passed, with or without earlier failures.
    #[strum_discriminants(strum(serialize = "Passed"))]
    Passed(CasePass),
    /// The runner's selection left the case out.
    #[strum_discriminants(strum(serialize = "Not run"))]
    NotRun { exclusion: Exclusion },
    /// The scenario has only its sentence, so it has no test to run.
    #[strum_discriminants(strum(serialize = "To do"))]
    ToDo(ToDo),
}

/// Whether the final passing attempt recovered from an earlier native test failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CasePass {
    /// No earlier native test failure was recorded.
    NoEarlierFailure,
    /// A later attempt passed after one or more observed native test failures.
    Recovered { failed_attempts: NonZeroUsize },
}

/// The evidence for a failed case.
#[derive(Clone, Copy, Debug)]
pub enum CaseFailure<'report> {
    Native {
        attempt: &'report SavedAttempt,
        failure: &'report NativeFailure<FramedPosition>,
        output: AttemptPrints<'report>,
    },
    Panicked {
        attempt: &'report SavedAttempt,
        panic: &'report Panic<FramedPosition>,
        output: AttemptPrints<'report>,
    },
    RejectedFlaky {
        evidence: &'report FlakyAttemptEvidence,
        rejection: &'report FlakyRejection,
    },
}

/// The scenario evidence available for a case nextest rejected as flaky.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FlakyAttemptEvidence {
    Ordered {
        attempts: RecordedAttempts,
    },
    Unverified {
        reason: IncompleteReason,
        attempts: Vec<SavedAttempt>,
        output: Box<AttemptSequence<JunitAttemptOutput>>,
    },
}

impl CaseOutcome {
    /// The final attempt decides the status of a case whose attempts were read. An outcome is
    /// never to do, so the status fits any to-do payload.
    #[must_use]
    pub fn status<ToDo>(&self) -> CaseStatus<'_, ToDo> {
        match self {
            Self::Ran { attempts } => ran_case_status(attempts),
            Self::RejectedFlaky {
                evidence,
                rejection,
            } => CaseStatus::Failed {
                failure: CaseFailure::RejectedFlaky {
                    evidence,
                    rejection,
                },
            },
            Self::NativeSkipped { progress, .. } => CaseStatus::NotRun {
                exclusion: Exclusion::GoSkip {
                    progress: *progress,
                },
            },
            Self::AuthoredSkipped { .. } => CaseStatus::NotRun {
                exclusion: Exclusion::Ignored,
            },
            Self::NotRun { exclusion } => CaseStatus::NotRun {
                exclusion: *exclusion,
            },
            Self::Incomplete { reason, .. } | Self::IncompleteRetry { reason, .. } => {
                CaseStatus::Incomplete { reason }
            }
        }
    }

    /// Every saved attempt of the case, in completion order when the evidence establishes it.
    #[must_use]
    pub fn saved_attempts(&self) -> Vec<&SavedAttempt> {
        self.project_attempts(|attempt| attempt.saved)
    }

    pub(crate) fn attempt_rows(&self) -> Vec<AttemptRow<'_>> {
        self.project_attempts(|attempt| attempt)
    }

    fn project_attempts<'report, Projection>(
        &'report self,
        mut project: impl FnMut(AttemptRow<'report>) -> Projection,
    ) -> Vec<Projection> {
        match self {
            Self::Ran { attempts }
            | Self::RejectedFlaky {
                evidence: FlakyAttemptEvidence::Ordered { attempts },
                ..
            } => attempts.project_attempts(|attempt| {
                project(AttemptRow {
                    saved: attempt.saved,
                    output: Some(attempt.output),
                })
            }),
            Self::NotRun { .. } | Self::AuthoredSkipped { .. } | Self::NativeSkipped { .. } => {
                Vec::new()
            }
            Self::IncompleteRetry { earlier, .. } => attempts_in_order(earlier)
                .map(|attempt| {
                    project(AttemptRow {
                        saved: &attempt.saved,
                        output: Some(AttemptPrints::Assigned(&attempt.output)),
                    })
                })
                .collect(),
            Self::Incomplete { attempts, .. }
            | Self::RejectedFlaky {
                evidence: FlakyAttemptEvidence::Unverified { attempts, .. },
                ..
            } => attempts
                .iter()
                .map(|saved| {
                    project(AttemptRow {
                        saved,
                        output: None,
                    })
                })
                .collect(),
        }
    }

    pub(crate) fn case_output_evidence(&self) -> Option<CaseOutputEvidence<'_>> {
        let junit = match self {
            Self::Ran { attempts }
            | Self::RejectedFlaky {
                evidence: FlakyAttemptEvidence::Ordered { attempts },
                ..
            } => match attempts {
                RecordedAttempts::Assigned(_) => return None,
                RecordedAttempts::Unassigned { capture, .. } => {
                    UnassignedOutput::Mismatched(capture)
                }
            },
            Self::AuthoredSkipped { output }
            | Self::NativeSkipped { output, .. }
            | Self::IncompleteRetry { output, .. } => {
                return Some(CaseOutputEvidence::Merged(output));
            }
            Self::NotRun { .. }
            | Self::Incomplete {
                output: IncompleteOutput::Unchecked,
                ..
            } => return None,
            Self::Incomplete {
                output: IncompleteOutput::Merged { text },
                ..
            } => return Some(CaseOutputEvidence::Merged(text)),
            Self::Incomplete {
                output: IncompleteOutput::Checked { capture },
                ..
            } => match capture.as_ref() {
                CaseCapture::Junit { path, capture } => {
                    UnassignedOutput::Incomplete { path, capture }
                }
                CaseCapture::NotCaptured { reason } => {
                    return Some(CaseOutputEvidence::IncompleteCaptureGap(reason));
                }
                CaseCapture::Gleam { .. } => {
                    return Some(CaseOutputEvidence::IncompleteCaptureGap(
                        &super::test_output::OutputGap::GleamAttemptMissing,
                    ));
                }
            },
            Self::RejectedFlaky {
                evidence: FlakyAttemptEvidence::Unverified { output, .. },
                ..
            } => UnassignedOutput::RejectedFlaky(output),
        };
        Some(CaseOutputEvidence::UnassignedJunit(junit))
    }
}

/// The saved attempt and the output of that specific native test invocation.
#[derive(Debug, Deserialize, Serialize)]
pub struct RecordedAttempt {
    #[serde(flatten)]
    pub saved: SavedAttempt,
    pub output: TestOutput,
}

/// The ordered attempts of a case that ran, with its captured output or a matching refusal.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordedAttempts {
    Assigned(AttemptSequence<RecordedAttempt>),
    Unassigned {
        #[serde(flatten)]
        attempts: AttemptSequence<SavedAttempt>,
        capture: Box<UnassignedJunitOutput>,
    },
}

/// What the report knows about the streams of a completed attempt.
#[derive(Clone, Copy, Debug)]
pub enum AttemptPrints<'report> {
    Assigned(&'report TestOutput),
    Unassigned(&'report UnassignedJunitOutput),
}

pub(crate) struct AttemptRow<'report> {
    pub(crate) saved: &'report SavedAttempt,
    pub(crate) output: Option<AttemptPrints<'report>>,
}

pub(crate) struct RecordedAttemptView<'report> {
    pub(crate) saved: &'report SavedAttempt,
    pub(crate) output: AttemptPrints<'report>,
}

fn recorded_attempt_view(attempt: &RecordedAttempt) -> RecordedAttemptView<'_> {
    RecordedAttemptView {
        saved: &attempt.saved,
        output: AttemptPrints::Assigned(&attempt.output),
    }
}

/// The report's status for one completed attempt.
pub(crate) fn attempt_status(attempt: &SavedAttempt) -> StatusKind {
    match attempt.record.outcome {
        AttemptOutcome::Panicked(_) | AttemptOutcome::Failed { .. } => StatusKind::Failed,
        AttemptOutcome::UnexpectedPass(_) => StatusKind::UnexpectedPass,
        AttemptOutcome::NotYetProven(_) => StatusKind::NotYetProven,
        AttemptOutcome::Passed => StatusKind::Passed,
        AttemptOutcome::Skipped { .. } => StatusKind::NotRun,
    }
}

impl RecordedAttempts {
    pub(crate) fn latest(&self) -> RecordedAttemptView<'_> {
        match self {
            Self::Assigned(attempts) => recorded_attempt_view(&attempts.latest),
            Self::Unassigned { attempts, capture } => RecordedAttemptView {
                saved: &attempts.latest,
                output: AttemptPrints::Unassigned(capture),
            },
        }
    }

    fn project_attempts<'report, Projection>(
        &'report self,
        mut project: impl FnMut(RecordedAttemptView<'report>) -> Projection,
    ) -> Vec<Projection> {
        match self {
            Self::Assigned(attempts) => attempts_in_order(attempts)
                .map(|attempt| project(recorded_attempt_view(attempt)))
                .collect(),
            Self::Unassigned { attempts, capture } => attempts_in_order(attempts)
                .map(|saved| {
                    project(RecordedAttemptView {
                        saved,
                        output: AttemptPrints::Unassigned(capture),
                    })
                })
                .collect(),
        }
    }

    /// Every attempt in completion order, the latest last.
    pub fn in_completion_order(&self) -> impl DoubleEndedIterator<Item = &SavedAttempt> {
        self.project_attempts(|attempt| attempt.saved).into_iter()
    }

    /// The latest attempt that panicked, with its panic.
    #[must_use]
    pub fn latest_panic(&self) -> Option<(&SavedAttempt, &Panic<FramedPosition>)> {
        self.in_completion_order()
            .rev()
            .find_map(|attempt| match &attempt.record.outcome {
                AttemptOutcome::Panicked(panic) => Some((attempt, panic.as_ref())),
                AttemptOutcome::Passed
                | AttemptOutcome::Skipped { .. }
                | AttemptOutcome::NotYetProven(_)
                | AttemptOutcome::UnexpectedPass(_)
                | AttemptOutcome::Failed { .. } => None,
            })
    }

    fn pass(&self) -> CasePass {
        match self {
            Self::Assigned(attempts) => {
                case_pass(attempts.earlier.iter().map(|attempt| &attempt.saved))
            }
            Self::Unassigned { attempts, .. } => case_pass(attempts.earlier.iter()),
        }
    }
}

/// The status of the final chronological attempt, with recovery visible on a pass.
#[must_use]
fn ran_case_status<ToDo>(attempts: &RecordedAttempts) -> CaseStatus<'_, ToDo> {
    let RecordedAttemptView {
        saved: attempt,
        output,
    } = attempts.latest();
    match &attempt.record.outcome {
        AttemptOutcome::Failed { failure } => CaseStatus::Failed {
            failure: CaseFailure::Native {
                attempt,
                failure,
                output,
            },
        },
        AttemptOutcome::Panicked(panic) => CaseStatus::Failed {
            failure: CaseFailure::Panicked {
                attempt,
                panic,
                output,
            },
        },
        AttemptOutcome::UnexpectedPass(unexpected_pass) => CaseStatus::UnexpectedPass {
            attempt,
            unexpected_pass,
            output,
        },
        AttemptOutcome::NotYetProven(expected_failure) => CaseStatus::NotYetProven {
            attempt,
            expected_failure,
            output,
        },
        AttemptOutcome::Passed => CaseStatus::Passed(attempts.pass()),
        AttemptOutcome::Skipped { .. } => CaseStatus::NotRun {
            exclusion: Exclusion::AuthoredSkip,
        },
    }
}

fn case_pass<'report>(earlier: impl Iterator<Item = &'report SavedAttempt>) -> CasePass {
    let failures = earlier
        .filter(
            |attempt| match native_attempt_result(&attempt.record.outcome) {
                NativeAttemptResult::Passed => false,
                NativeAttemptResult::Failed => true,
            },
        )
        .count();
    match NonZeroUsize::new(failures) {
        Some(failed_attempts) => CasePass::Recovered { failed_attempts },
        None => CasePass::NoEarlierFailure,
    }
}

/// Who stopped an interrupted case: the native runner, which recorded the interruption itself, or
/// the run, because the case passed its time limit.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InterruptionCause {
    NativeRunner,
    TimedOut {
        limit: Duration,
    },
    /// The case passed its time limit without yielding, so the host never had a turn to read its
    /// stack, and the run ended the host `grace` after the limit.
    TimedOutWithoutYield {
        limit: Duration,
        grace: Duration,
    },
}

/// Why the run cannot say whether a case passed.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IncompleteReason {
    NativeTestNotStarted,
    /// The scenario module that declares the case raised while it loaded, so none of its cases
    /// ran.
    ModuleLoadFailed {
        module: String,
        message: String,
    },
    GoPackageCouldNotStart {
        package: String,
        reason: String,
    },
    GoRetrySkipped {
        progress: ScenarioProgress,
    },
    GleamRetryMissing {
        attempt: NonZeroUsize,
        exit: super::run_facts::RunnerExit,
    },
    OdinRetryMissing {
        attempt: NonZeroUsize,
        exit: super::run_facts::RunnerExit,
        directory: Utf8PathBuf,
        issue: Box<super::test_output::OdinRetryIssue>,
    },
    NativeTestUnbound {
        run_line: usize,
    },
    NativeTestUnfinished {
        progress: ScenarioProgress,
    },
    /// The case stopped inside `step` and gave no final result.
    NativeTestInterrupted {
        step: RecordedStep,
        cause: InterruptionCause,
        trace: NativeStepTrace<FramedPosition>,
    },
    NativePassWithoutCompletedSteps {
        progress: ScenarioProgress,
    },
    MissingResult,
    MissingTestSelection,
    UnreadableResults,
    ResultForExcludedTest {
        exclusion: Exclusion,
    },
    AttemptOrder {
        issue: AttemptOrderIssue,
    },
}

/// How many cases ended in one status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StatusCount {
    pub kind: StatusKind,
    pub cases: NonZeroUsize,
}

/// One tag and how many catalog cases carry it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TagCount<'report> {
    pub tag: &'report Tag,
    pub count: usize,
}

/// Whether the run has scenarios, and when it does, its worst status and case count.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunResult {
    NoScenarios,
    Cases {
        worst: StatusCount,
        total: NonZeroUsize,
    },
}

/// The cases the page lists under its problems, or none.
#[derive(Debug)]
pub enum ReportProblems<'report> {
    NoProblems,
    Found { problems: Vec<CaseProblem<'report>> },
}

/// A written case that failed, passed unexpectedly, or has no result, with where it sits and what
/// went wrong.
#[derive(Debug)]
pub struct CaseProblem<'report> {
    pub place: CasePlace<'report>,
    pub written: &'report WrittenScenario,
    pub case: WrittenCase<'report>,
    pub problem: ProblemKind<'report>,
}

/// What went wrong with a case the page lists under its problems.
#[derive(Clone, Copy, Debug)]
pub enum ProblemKind<'report> {
    /// The final attempt panicked or nextest rejected an eventual pass.
    Failed {
        failure: CaseFailure<'report>,
    },
    /// A `.failing()` comparison in `Then` passed unexpectedly.
    UnexpectedPass {
        unexpected_pass: &'report UnexpectedPass<FramedPosition>,
        output: AttemptPrints<'report>,
    },
    Incomplete {
        reason: &'report IncompleteReason,
    },
}

/// Where a case sits in its Feature: directly in it, or inside one of its Rules.
#[derive(Clone, Copy, Debug)]
pub enum CaseSection<'report> {
    Feature,
    Rule { name: &'report str },
}

/// The Feature, section and scenario a case sits in.
#[derive(Clone, Copy, Debug)]
pub struct CasePlace<'report> {
    pub feature: &'report str,
    pub section: CaseSection<'report>,
    pub scenario: &'report ReportScenario,
}

/// One declared case with the place it sits in.
#[derive(Debug)]
pub struct LocatedCase<'report> {
    pub place: CasePlace<'report>,
    pub case: LocatedCaseKind<'report>,
}

impl<'report> LocatedCase<'report> {
    /// The status of the case this entry places: its outcome's, or to do.
    #[must_use]
    pub fn status(&self) -> CaseStatus<'report, ()> {
        self.case.status()
    }
}

/// The case a located entry is: a case of a written scenario, or the to-do scenario itself,
/// which has no case that could run.
#[derive(Clone, Copy, Debug)]
pub enum LocatedCaseKind<'report> {
    Written {
        written: &'report WrittenScenario,
        case: WrittenCase<'report>,
    },
    Skipped {
        reason: &'report str,
        case: &'report SkippedCase,
    },
    ToDo,
}

impl<'report> LocatedCaseKind<'report> {
    pub(crate) fn status(self) -> CaseStatus<'report, ()> {
        match self {
            Self::Written { case, .. } => case.report_case().outcome.status(),
            Self::Skipped { case, .. } => CaseStatus::NotRun {
                exclusion: case.exclusion,
            },
            Self::ToDo => CaseStatus::ToDo(()),
        }
    }
}

/// A case of a written scenario: its only case, or one of its examples.
#[derive(Clone, Copy, Debug)]
pub enum WrittenCase<'report> {
    Single { case: &'report ReportCase },
    Example { example: &'report ReportExampleCase },
}

impl<'report> WrittenCase<'report> {
    /// The case whose outcome this entry reports.
    #[must_use]
    pub fn report_case(&self) -> &'report ReportCase {
        match *self {
            Self::Single { case } => case,
            Self::Example { example } => &example.case,
        }
    }
}

/// The sentences for this case: the scenario's for a single case, the row's for an example.
pub(crate) fn case_steps<'report>(
    written: &'report WrittenScenario,
    case: WrittenCase<'report>,
) -> &'report ScenarioSteps {
    match case {
        WrittenCase::Single { .. } => &written.steps,
        WrittenCase::Example { example } => &example.steps,
    }
}

/// The stable identity of a case, including cases whose scenario is still to do.
pub(crate) fn located_identity<'report>(
    located: &LocatedCase<'report>,
) -> ScenarioCase<&'report str> {
    let behavior = located.place.scenario.behavior.as_str();
    match located.case {
        LocatedCaseKind::ToDo => ScenarioCase::Single { behavior },
        LocatedCaseKind::Skipped { case, .. } => match &case.declaration {
            SkippedCaseDeclaration::Single => ScenarioCase::Single { behavior },
            SkippedCaseDeclaration::Example { key, .. } => ScenarioCase::Example { behavior, key },
        },
        LocatedCaseKind::Written { case, .. } => scenario_case(behavior, &case),
    }
}

/// The catalog case identity of a written case.
pub(crate) fn scenario_case<'report>(
    behavior: &'report str,
    case: &WrittenCase<'report>,
) -> ScenarioCase<&'report str> {
    match *case {
        WrittenCase::Single { .. } => ScenarioCase::Single { behavior },
        WrittenCase::Example { example } => ScenarioCase::Example {
            behavior,
            key: example.key.as_str(),
        },
    }
}
