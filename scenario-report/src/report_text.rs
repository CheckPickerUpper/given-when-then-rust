//! The words a report reader sees for each status, reason and recorded value.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::convert::Infallible;
use std::time::Duration;

use given_when_then::expectation::{AssertionIntent, AssertionPolarity};
use given_when_then::matchers::{MatcherId, MatcherKind};
use given_when_then::panic_location::{CallSiteNotFound, MissingPanicLocation};
use given_when_then::scenario_catalog::{ScenarioRun, ScenarioSteps, Tag};
use given_when_then::scenario_run::{
    ExpectedFailure, NativeFailure, PanicStep, ScenarioCase, ScenarioProgress,
};
use jiff::Timestamp;
use serde_json::Value;
use thiserror::Error;

use super::attempt_records::AttemptSequence;
use super::code_frame::{FramedPoint, FramedPosition};
use super::luau_run::kit_matchers::kit_method_name;
use super::luau_run_scope::{BuildStage, BuildStageOutcome};
use super::panic_display::{
    PanicSummary, UnexpectedPassSummary, panic_summary, unexpected_pass_summary,
};
use super::rerun_command::RerunTarget;
use super::run_facts::{
    GoInvocation, GoInvocationOutcome, GoSelection, GoSkipPolicy, LuauRunScope, RunFacts,
    RunIdentity, RunScope, RunnerExit, TestRunner, go_run_context,
};
use super::run_provenance::{RunObservation, SourceProvenance, UnreadableRunObservation};
use super::run_report::{
    AttemptRow, CaseFailure, CaseOutcome, CasePass, CasePlace, CaseProblem, CaseSection,
    CaseStatus, IncompleteReason, InterruptionCause, LocatedCaseKind, ProblemKind, RunReport,
    StatusCount, StatusKind, scenario_case,
};
use super::test_output::OutputGap;
use super::test_selection::Exclusion;

/// How many cases the run has and how many ended in each status, such as
/// "4 cases: 1 failed, 2 passed, 1 not run". Statuses with no case are left out.
#[must_use]
pub fn verdict_text(report: &RunReport) -> String {
    let counts = report.status_counts();
    if let Some(text) = empty_go_verdict(report.run.runner, &counts) {
        return text.to_owned();
    }
    let total: usize = counts.iter().map(|count| count.cases.get()).sum();
    let cases = match total {
        1 => "1 case".to_owned(),
        _ => format!("{total} cases"),
    };
    let statuses: Vec<String> = counts.iter().map(status_count_text).collect();
    if statuses.is_empty() {
        return cases;
    }
    format!("{cases}: {}", statuses.join(", "))
}

/// A kit check as its TypeScript reads, such as `failing(received).not.toBe(…)` or
/// `expect(received).to(have_at_least_stock)`.
pub(super) fn luau_assertion_call(
    matcher: &MatcherId,
    polarity: &AssertionPolarity,
    intent: AssertionIntent,
) -> String {
    let subject = match intent {
        AssertionIntent::Required => "expect(received)",
        AssertionIntent::ExpectedToFail => "expect(received).failing(thenCase)",
    };
    let negation = match polarity {
        AssertionPolarity::Affirmed => "",
        AssertionPolarity::Negated => ".not",
    };
    let call = match matcher.kind() {
        MatcherKind::Custom(_) | MatcherKind::Go(_) => format!(".to({matcher})"),
        MatcherKind::BuiltIn(_) | MatcherKind::Luau(_) => {
            format!(".{}(…)", kit_method_name(matcher.as_str()))
        }
    };
    format!("{subject}{negation}{call}")
}

pub(super) fn native_matcher_text(matcher: &MatcherId, polarity: &AssertionPolarity) -> String {
    match polarity {
        AssertionPolarity::Affirmed => format!("Matcher {}", matcher.as_str()),
        AssertionPolarity::Negated => format!("Matcher {} · Negated", matcher.as_str()),
    }
}

pub(super) const MAX_COMPARISON_CHARS: usize = 48;

/// Collapses runs of whitespace into single spaces and truncates to `max_chars` characters.
#[must_use]
pub(super) fn compact_value(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, max_chars)
}

/// Truncates `text` to `max_chars` characters, appending an ellipsis when characters are omitted.
#[must_use]
pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    match chars.next() {
        Some(_) => format!("{prefix}…"),
        None => prefix,
    }
}

/// One status and how many cases ended in it, such as "2 passed" or "2 unexpected passes".
#[must_use]
pub(super) fn status_count_text(count: &StatusCount) -> String {
    match (count.kind, count.cases.get()) {
        (StatusKind::UnexpectedPass, 1) => "1 unexpected pass".to_owned(),
        (StatusKind::UnexpectedPass, cases) => format!("{cases} unexpected passes"),
        (
            StatusKind::Failed
            | StatusKind::Incomplete
            | StatusKind::NotYetProven
            | StatusKind::Passed
            | StatusKind::NotRun
            | StatusKind::ToDo,
            cases,
        ) => {
            format!("{cases} {}", status_text(count.kind))
        }
    }
}

fn status_text(kind: StatusKind) -> String {
    <&'static str>::from(kind).to_lowercase()
}

pub(super) struct RunVerdict {
    pub(super) text: String,
    pub(super) status: Option<StatusKind>,
}

fn empty_go_verdict(runner: TestRunner, counts: &[StatusCount]) -> Option<&'static str> {
    match runner {
        TestRunner::Go if counts.is_empty() => Some("Selected packages declared no Go scenarios"),
        TestRunner::Go
        | TestRunner::CargoTest
        | TestRunner::Nextest
        | TestRunner::Lune
        | TestRunner::Gleam
        | TestRunner::Odin => None,
    }
}

pub(super) fn show_go_run_details(run: &RunFacts, counts: &[StatusCount]) -> bool {
    empty_go_verdict(run.runner, counts).is_some()
        && runner_failure_warning(&run.exit, counts).is_some()
}

/// The page's verdict names the actual scope and result of the run.
pub(super) fn run_verdict(report: &RunReport, counts: &[StatusCount]) -> RunVerdict {
    if let Some(text) = empty_go_verdict(report.run.runner, counts) {
        return RunVerdict {
            text: text.to_owned(),
            status: None,
        };
    }
    let selected = match &report.run.identity {
        RunIdentity::Recorded {
            scope: RunScope::Rerun { target },
            ..
        } => {
            return rerun_verdict(report, target);
        }
        RunIdentity::Recorded {
            scope: RunScope::Go(scope),
            ..
        } => match &scope.selection {
            GoSelection::All => None,
            GoSelection::Case { behavior, key } => Some(ScenarioCase::Example {
                behavior: behavior.as_str(),
                key: key.as_str(),
            }),
        },
        RunIdentity::Recorded {
            scope: RunScope::GoInvocations(scope),
            ..
        } => scope.selection.exact_case(),
        RunIdentity::Recorded {
            scope: RunScope::Luau(scope),
            ..
        } => scope.selection.single_case(),
        RunIdentity::Recorded {
            scope: RunScope::Original | RunScope::Filtered { .. },
            ..
        }
        | RunIdentity::NotRecorded => None,
    };
    if let Some(case) = selected {
        return selected_verdict(report, case, SingleCaseRun::Selection, |_, _| true);
    }
    let Some(first) = counts.first() else {
        return RunVerdict {
            text: "No scenarios in this run".to_owned(),
            status: None,
        };
    };
    RunVerdict {
        text: counts
            .iter()
            .map(status_count_text)
            .collect::<Vec<_>>()
            .join(" · "),
        status: Some(first.kind),
    }
}

fn rerun_verdict(report: &RunReport, target: &RerunTarget) -> RunVerdict {
    let selected = match &target.case {
        ScenarioCase::Single { behavior } => ScenarioCase::Single {
            behavior: behavior.as_str(),
        },
        ScenarioCase::Example { behavior, key } => ScenarioCase::Example {
            behavior: behavior.as_str(),
            key: key.as_str(),
        },
    };
    selected_verdict(report, selected, SingleCaseRun::Rerun, |binary, test| {
        binary == target.binary.as_str() && test == target.native_test
    })
}

/// Why a run ran one case: `cargo given-when-then rerun` ran it again, or the runner's own case
/// option, such as `oja-gwt test --case`, selected it.
#[derive(Clone, Copy)]
enum SingleCaseRun {
    Rerun,
    Selection,
}

fn selected_verdict(
    report: &RunReport,
    selected_case: ScenarioCase<&str>,
    run: SingleCaseRun,
    matches_native_test: impl Fn(&str, &str) -> bool,
) -> RunVerdict {
    let cases = report.located_cases();
    let selected = cases.iter().find(|located| match located.case {
        LocatedCaseKind::Written { case, .. } => {
            let native = case.report_case();
            matches_native_test(&native.binary, &native.native_test)
                && scenario_case(&located.place.scenario.behavior, &case) == selected_case
        }
        LocatedCaseKind::ToDo | LocatedCaseKind::Skipped { .. } => false,
    });
    let Some(selected) = selected else {
        let (action, scope) = single_case_words(run, None);
        return RunVerdict {
            text: format!(
                "1 case {action} · outcome unavailable · {} outside this {scope}",
                cases.len()
            ),
            status: None,
        };
    };
    let outcome = selected.status();
    let status = StatusKind::from(&outcome);
    let (action, scope) = single_case_words(run, Some(outcome));
    RunVerdict {
        text: format!(
            "1 case {action} · {} · {} outside this {scope}",
            status_text(status),
            cases.len() - 1
        ),
        status: Some(status),
    }
}

/// What the verdict calls running the one case, and the run around it. A rerun whose case never
/// started selected it without running it again.
fn single_case_words(
    run: SingleCaseRun,
    outcome: Option<CaseStatus<'_, ()>>,
) -> (&'static str, &'static str) {
    const SELECTED: (&str, &str) = ("selected", "selection");
    const RERUN: (&str, &str) = ("rerun", "rerun");
    match (run, outcome) {
        (SingleCaseRun::Selection, _)
        | (
            SingleCaseRun::Rerun,
            Some(
                CaseStatus::NotRun { .. }
                | CaseStatus::Incomplete {
                    reason:
                        IncompleteReason::NativeTestNotStarted
                        | IncompleteReason::NativeTestUnbound { .. },
                },
            ),
        ) => SELECTED,
        (
            SingleCaseRun::Rerun,
            None
            | Some(
                CaseStatus::Failed { .. }
                | CaseStatus::UnexpectedPass { .. }
                | CaseStatus::Incomplete { .. }
                | CaseStatus::NotYetProven { .. }
                | CaseStatus::Passed(_)
                | CaseStatus::ToDo(()),
            ),
        ) => RERUN,
    }
}

/// The heading of the problems section, such as "1 failed case", "2 unexpected passes", or
/// "3 problems" when multiple problem kinds are present.
#[must_use]
pub(super) fn problems_heading_text(problems: &[CaseProblem<'_>]) -> String {
    let mut failed = 0_usize;
    let mut unexpected_passes = 0_usize;
    let mut without_result = 0_usize;
    for problem in problems {
        match problem.problem {
            ProblemKind::Failed { .. } => failed += 1,
            ProblemKind::UnexpectedPass { .. } => unexpected_passes += 1,
            ProblemKind::Incomplete { .. } => without_result += 1,
        }
    }
    match (failed, unexpected_passes, without_result) {
        (1, 0, 0) => "1 failed case".to_owned(),
        (count, 0, 0) if count > 1 => format!("{count} failed cases"),
        (0, 1, 0) => "1 unexpected pass".to_owned(),
        (0, count, 0) if count > 1 => format!("{count} unexpected passes"),
        (0, 0, 1) => "1 case without a result".to_owned(),
        (0, 0, count) if count > 1 => format!("{count} cases without a result"),
        _ => format!("{} problems", problems.len()),
    }
}

/// The Feature, then the Rule when the case sits in one, joined with an arrow.
#[must_use]
pub(super) fn section_path_text(place: &CasePlace<'_>) -> String {
    match place.section {
        CaseSection::Feature => place.feature.to_owned(),
        CaseSection::Rule { name } => format!("{} › {name}", place.feature),
    }
}

/// The Feature, then the Rule when the case sits in one, then the scenario's sentence, joined
/// with arrows.
#[must_use]
pub(super) fn case_path_text(place: &CasePlace<'_>) -> String {
    format!("{} › {}", section_path_text(place), place.scenario.sentence)
}

/// The line under a case row's title: the failure note, or why the case is not yet proven, has no
/// result, or did not run.
pub(super) enum CaseNote<'report> {
    Failure(PanicSummary),
    UnexpectedPass(UnexpectedPassSummary),
    Reason(Cow<'report, str>),
}

/// A scenario's tags as the space-separated list the page's tag filter reads.
#[must_use]
pub(super) fn tags_attribute(tags: &[Tag]) -> String {
    tags.iter().map(Tag::as_str).collect::<Vec<_>>().join(" ")
}

/// The note a case row shows. A pass with no earlier failure has none.
#[must_use]
pub(super) fn case_note<'report>(
    steps: &'report ScenarioSteps,
    run: &'report ScenarioRun,
    status: &CaseStatus<'report, Infallible>,
) -> Option<CaseNote<'report>> {
    match status {
        CaseStatus::Failed {
            failure: CaseFailure::Panicked { panic, .. },
        } => {
            let summary = match panic_summary(&panic.message) {
                Some(summary) => summary,
                None => PanicSummary::Text {
                    text: panic_step_text(steps, panic.step),
                },
            };
            Some(CaseNote::Failure(summary))
        }
        CaseStatus::Failed {
            failure: CaseFailure::Native { failure, .. },
        } => Some(CaseNote::Reason(native_failure_reason(failure))),
        CaseStatus::Failed {
            failure: CaseFailure::RejectedFlaky { .. },
        } => Some(CaseNote::Reason(Cow::Borrowed(
            "Passed on retry · rejected by nextest",
        ))),
        CaseStatus::UnexpectedPass {
            unexpected_pass, ..
        } => Some(CaseNote::UnexpectedPass(unexpected_pass_summary(
            unexpected_pass,
        ))),
        CaseStatus::Incomplete { reason } => {
            Some(CaseNote::Reason(incomplete_reason_text(reason).into()))
        }
        CaseStatus::NotYetProven {
            expected_failure, ..
        } => Some(CaseNote::Reason(not_yet_proven_note(expected_failure))),
        CaseStatus::NotRun { exclusion } => {
            Some(CaseNote::Reason(not_run_note(run, *exclusion).into()))
        }
        CaseStatus::Passed(CasePass::NoEarlierFailure) => None,
        CaseStatus::Passed(CasePass::Recovered { failed_attempts }) => {
            let text = match failed_attempts.get() {
                1 => Cow::Borrowed("Failed once · passed on retry"),
                count => Cow::Owned(format!("Failed {count} times · passed on retry")),
            };
            Some(CaseNote::Reason(text))
        }
        CaseStatus::ToDo(impossible) => match *impossible {},
    }
}

fn not_yet_proven_note(expected_failure: &ExpectedFailure<FramedPosition>) -> Cow<'_, str> {
    let failure = &expected_failure.failure;
    let is_multiline = || failure.expected.contains('\n') || failure.received.contains('\n');
    match (expected_failure.because.as_ref(), &failure.polarity) {
        (Some(reason), AssertionPolarity::Negated) => {
            Cow::Owned(format!("{reason} · Negated comparison"))
        }
        (Some(reason), AssertionPolarity::Affirmed) if is_multiline() => {
            Cow::Borrowed(reason.as_str())
        }
        (Some(reason), AssertionPolarity::Affirmed) => Cow::Owned(format!(
            "{reason} · Expected {} · Received {}",
            compact_value(&failure.expected, MAX_COMPARISON_CHARS),
            compact_value(&failure.received, MAX_COMPARISON_CHARS),
        )),
        (None, AssertionPolarity::Negated) => {
            Cow::Borrowed("Failed as expected · Negated comparison")
        }
        (None, AssertionPolarity::Affirmed) if is_multiline() => Cow::Borrowed("Expected to fail"),
        (None, AssertionPolarity::Affirmed) => Cow::Owned(format!(
            "Expected {} · Received {}",
            compact_value(&failure.expected, MAX_COMPARISON_CHARS),
            compact_value(&failure.received, MAX_COMPARISON_CHARS),
        )),
    }
}

pub(super) fn go_overridden_skip_reason<'scenario>(
    identity: &RunIdentity,
    disposition: &'scenario ScenarioRun,
    outcome: &CaseOutcome,
) -> Option<&'scenario str> {
    let (_, context) = go_run_context(identity)?;
    let reason = match (context.skip_policy, disposition) {
        (GoSkipPolicy::IncludeAuthored, ScenarioRun::Skipped { reason }) => reason,
        (GoSkipPolicy::RespectAuthored, _) | (GoSkipPolicy::IncludeAuthored, ScenarioRun::Runs) => {
            return None;
        }
    };
    match outcome {
        CaseOutcome::Ran { .. } | CaseOutcome::NativeSkipped { .. } => Some(reason.as_str()),
        CaseOutcome::RejectedFlaky { .. }
        | CaseOutcome::NotRun { .. }
        | CaseOutcome::AuthoredSkipped { .. }
        | CaseOutcome::Incomplete { .. }
        | CaseOutcome::IncompleteRetry { .. } => None,
    }
}

/// Why the run has no output for a test, in one sentence.
#[must_use]
pub(super) fn output_gap_text(gap: &OutputGap) -> String {
    match gap {
        OutputGap::CargoTest => {
            "cargo test gives the report no test output; run with nextest to keep it".to_owned()
        }
        OutputGap::JunitMissing { expected } => format!(
            "nextest wrote no JUnit report at {expected}; a JUnit path in the repository’s nextest profile takes the place of this run’s"
        ),
        OutputGap::JunitUnreadable { path, message } => {
            format!("The JUnit report {path} could not be read: {message}")
        }
        OutputGap::NotInJunit { path } => {
            format!("The JUnit report {path} has no entry for this test")
        }
        OutputGap::GleamAttemptMissing => {
            "Gleam saved no attempt with output for this case".to_owned()
        }
        OutputGap::OdinNativeLog { directory } => {
            format!("Odin saved the native test logs in {directory}")
        }
    }
}

/// Why a case did not run: the author's reason when the scenario is skipped and the run left its
/// ignored tests out, otherwise the exclusion's own sentence.
#[must_use]
pub(super) fn not_run_note(run: &ScenarioRun, exclusion: Exclusion) -> &str {
    match (run, exclusion) {
        (ScenarioRun::Skipped { reason }, Exclusion::Ignored | Exclusion::AuthoredSkip) => reason,
        (
            ScenarioRun::Runs,
            Exclusion::Ignored
            | Exclusion::AuthoredSkip
            | Exclusion::NameFilter
            | Exclusion::FilterExpression
            | Exclusion::ScenarioFilter
            | Exclusion::DefaultFilter
            | Exclusion::Partition
            | Exclusion::AlreadyPassed
            | Exclusion::NotBenchmark
            | Exclusion::ListOnly
            | Exclusion::HelpOnly
            | Exclusion::GoCaseSelection
            | Exclusion::SourceSelection
            | Exclusion::GoSkip { .. }
            | Exclusion::GoParentSkip,
        )
        | (
            ScenarioRun::Skipped { .. },
            Exclusion::NameFilter
            | Exclusion::FilterExpression
            | Exclusion::ScenarioFilter
            | Exclusion::DefaultFilter
            | Exclusion::Partition
            | Exclusion::AlreadyPassed
            | Exclusion::NotBenchmark
            | Exclusion::ListOnly
            | Exclusion::HelpOnly
            | Exclusion::GoCaseSelection
            | Exclusion::SourceSelection
            | Exclusion::GoSkip { .. }
            | Exclusion::GoParentSkip,
        ) => exclusion.into(),
    }
}

pub(super) fn authored_skip_text(reason: &str, exclusion: Exclusion) -> &str {
    if exclusion == Exclusion::AuthoredSkip {
        return reason;
    }
    exclusion.into()
}

/// Why the run cannot say whether a case passed.
pub(super) fn native_failure_reason<Position>(
    failure: &NativeFailure<Position>,
) -> Cow<'static, str> {
    match failure {
        NativeFailure::StepFailed { step, .. } => Cow::Owned(format!("Failure in {step}")),
        NativeFailure::UnknownStep { progress, .. } => match progress {
            ScenarioProgress::BeforeStep { .. } | ScenarioProgress::InStep { .. } => {
                Cow::Borrowed("The test runner reported a failure · failing step unknown")
            }
            ScenarioProgress::SkippedStep { step } => Cow::Owned(format!(
                "The test runner reported a failure · {step} skipped"
            )),
            ScenarioProgress::AllStepsPassed => Cow::Borrowed("Failure after the tracked steps"),
        },
    }
}

pub(super) fn incomplete_reason_text(reason: &IncompleteReason) -> String {
    match reason {
        IncompleteReason::NativeTestNotStarted => "The selected case never started".to_owned(),
        IncompleteReason::ModuleLoadFailed { module, message } => {
            format!("{module} raised while it loaded, so none of its cases ran: {message}")
        }
        IncompleteReason::GoPackageCouldNotStart { package, reason } => {
            format!("Could not start Go tests for {package}. {reason}")
        }
        IncompleteReason::GoRetrySkipped { .. } => {
            "Go skipped the case during its retry".to_owned()
        }
        IncompleteReason::GleamRetryMissing { attempt, exit } => {
            format!(
                "Gleam attempt {attempt} saved no readable result ({})",
                runner_exit_text(exit)
            )
        }
        IncompleteReason::OdinRetryMissing {
            attempt,
            exit,
            directory,
            issue,
        } => format!(
            "Odin attempt {attempt} could not establish this case's result ({}): {issue}. Its files are in {directory}.",
            runner_exit_text(exit)
        ),
        IncompleteReason::NativeTestUnbound { .. } => {
            "The native test started without identifying the scenario case".to_owned()
        }
        IncompleteReason::NativeTestUnfinished { .. } => {
            "The case started but gave no final result".to_owned()
        }
        IncompleteReason::NativeTestInterrupted { step, cause, .. } => match cause {
            InterruptionCause::NativeRunner => {
                format!("Go recorded an interruption in {step} and no final case result")
            }
            InterruptionCause::TimedOut { limit } => format!(
                "The case was still in {step} when its {} s time limit ran out",
                limit.as_secs()
            ),
            InterruptionCause::TimedOutWithoutYield { limit, grace } => format!(
                "The case was still in {step} when its {} s time limit ran out. It never yielded, \
                 so its stack could not be read, and the run stopped Lune {} s later",
                limit.as_secs(),
                grace.as_secs()
            ),
        },
        IncompleteReason::NativePassWithoutCompletedSteps { .. } => {
            "The test runner reported a pass without completing all tracked steps".to_owned()
        }
        IncompleteReason::MissingResult => "No result was saved".to_owned(),
        IncompleteReason::MissingTestSelection => "The runner did not list this case".to_owned(),
        IncompleteReason::UnreadableResults => "Some saved results could not be read".to_owned(),
        IncompleteReason::ResultForExcludedTest { exclusion } => {
            format!("A saved result conflicts with the run’s selection. {exclusion}.")
        }
        IncompleteReason::AttemptOrder { issue } => {
            format!("The final attempt could not be determined. {issue}.")
        }
    }
}

/// A command argument that no shell can hold, such as one with a NUL byte.
#[derive(Debug, Error)]
#[error("Cannot write the command argument {argument:?} as a shell word: {source}")]
pub(super) struct ShellWordRefusal {
    argument: String,
    #[source]
    source: shlex::QuoteError,
}

/// The command that ran the cases as one line to paste into a shell, such as
/// `cargo nextest run --test checkout_scenarios -E 'not test(/large_order/)'`.
pub(super) fn runner_command_line(run: &RunFacts) -> Result<String, ShellWordRefusal> {
    shell_command_line(
        run.runner
            .command()
            .iter()
            .copied()
            .chain(run.arguments.iter().map(String::as_str)),
    )
}

/// The scope an `oja-gwt test` run recorded, holding what Lune printed outside every case.
pub(super) fn luau_run_scope(identity: &RunIdentity) -> Option<&LuauRunScope> {
    match identity {
        RunIdentity::Recorded {
            scope: RunScope::Luau(scope),
            ..
        } => Some(scope),
        RunIdentity::Recorded {
            scope:
                RunScope::Original
                | RunScope::Filtered { .. }
                | RunScope::Rerun { .. }
                | RunScope::Go(_)
                | RunScope::GoInvocations(_),
            ..
        }
        | RunIdentity::NotRecorded => None,
    }
}

pub(super) fn go_invocation_command(invocation: &GoInvocation) -> Result<String, ShellWordRefusal> {
    shell_command_line(std::iter::once("go").chain(invocation.arguments.iter().map(String::as_str)))
}

pub(super) fn go_invocation_result(outcome: &GoInvocationOutcome) -> String {
    match outcome {
        GoInvocationOutcome::Exited { exit } => runner_exit_text(exit),
        GoInvocationOutcome::CouldNotStart { reason } => format!("Could not start. {reason}"),
    }
}

/// A build step's command as one line to paste into a shell.
pub(super) fn build_stage_command(stage: &BuildStage) -> Result<String, ShellWordRefusal> {
    shell_command_line(stage.command.iter().map(String::as_str))
}

/// How long a build step took and how it ended, with the run-directory files that keep its
/// output.
pub(super) fn build_stage_text(stage: &BuildStage) -> String {
    let ended = match &stage.outcome {
        BuildStageOutcome::Succeeded => "Succeeded".to_owned(),
        BuildStageOutcome::Failed { exit } => runner_exit_text(exit),
        BuildStageOutcome::NotStarted { reason } => format!("Could not start. {reason}"),
    };
    format!(
        "{} · {ended} · output in {} and {}",
        duration_text(stage.elapsed),
        stage.stdout,
        stage.stderr
    )
}

pub(super) fn shell_command_line<'word>(
    words: impl IntoIterator<Item = &'word str>,
) -> Result<String, ShellWordRefusal> {
    let words = words
        .into_iter()
        .map(|word| {
            shlex::try_quote(word).map_err(|source| ShellWordRefusal {
                argument: word.to_owned(),
                source,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(words.join(" "))
}

/// How the test runner's process ended.
pub(super) fn runner_exit_text(exit: &RunnerExit) -> String {
    match exit {
        RunnerExit::Code { code } => format!("Exit code {code}"),
        RunnerExit::Signal { status } => {
            let signal = match status.strip_prefix("signal: ") {
                Some(signal) => signal,
                None => status,
            };
            format!("Signal · {signal}")
        }
    }
}

pub(super) fn listed_binaries_text(count: usize) -> String {
    match count {
        1 => "1 test binary listed".to_owned(),
        _ => format!("{count} test binaries listed"),
    }
}

pub(super) fn source_text(source: &SourceProvenance) -> String {
    match &source.commit {
        RunObservation::NotRecorded => "Commit not recorded".to_owned(),
        RunObservation::Stable { value } => format!("commit {}", short_commit(value)),
        RunObservation::Changed { start, end } => format!(
            "Start commit {} · End commit {}",
            short_commit(start),
            short_commit(end)
        ),
        RunObservation::Indeterminate { reading } => match reading {
            UnreadableRunObservation::Start { end, .. } => {
                format!(
                    "Start commit unavailable · End commit {}",
                    short_commit(end)
                )
            }
            UnreadableRunObservation::End { start, .. } => {
                format!(
                    "Start commit {} · End commit unavailable",
                    short_commit(start)
                )
            }
            UnreadableRunObservation::Both { .. } => "Start and end commits unavailable".to_owned(),
        },
    }
}

pub(super) fn run_warnings(run: &RunFacts, counts: &[StatusCount]) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Some(warning) = runner_failure_warning(&run.exit, counts) {
        warnings.push(warning);
    }
    if changed_during_run(&run.source.commit) {
        warnings.push("Checkout changed during run".to_owned());
    }
    if changed_during_run(&run.source.worktree) {
        warnings.push("Git status changed during run".to_owned());
    }
    let changed_binaries = run
        .binaries
        .iter()
        .filter(|binary| changed_during_run(&binary.sha256))
        .count();
    match changed_binaries {
        0 => {}
        1 => warnings.push("Executable changed during run".to_owned()),
        count => warnings.push(format!("{count} executables changed during run")),
    }
    warnings
}

fn runner_failure_warning(exit: &RunnerExit, counts: &[StatusCount]) -> Option<String> {
    match exit {
        RunnerExit::Code { code: 0 } => None,
        RunnerExit::Code { code } => match counts.first().map(|count| count.kind) {
            Some(StatusKind::Failed | StatusKind::UnexpectedPass) => None,
            Some(
                StatusKind::Incomplete
                | StatusKind::NotYetProven
                | StatusKind::Passed
                | StatusKind::NotRun
                | StatusKind::ToDo,
            )
            | None => Some(format!("Test runner exited with code {code}")),
        },
        RunnerExit::Signal { .. } => Some("Test runner ended by a signal".to_owned()),
    }
}

fn changed_during_run<Value, Failure>(observation: &RunObservation<Value, Failure>) -> bool {
    match observation {
        RunObservation::Changed { .. } => true,
        RunObservation::Stable { .. }
        | RunObservation::Indeterminate { .. }
        | RunObservation::NotRecorded => false,
    }
}

fn short_commit(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// How long the whole run took, from listing the tests to writing the report.
pub(super) fn run_time_text(run: &RunFacts) -> String {
    let elapsed = run.finished_at.duration_since(run.started_at);
    let length = duration_text(elapsed.unsigned_abs());
    if elapsed.is_negative() {
        return format!("Finished {length} before it started");
    }
    length
}

/// A duration in the largest unit that keeps it short: "< 1 ms", "16 ms", "4.2 s" or "2 min 5 s".
pub(super) fn duration_text(duration: Duration) -> String {
    let millis = duration.as_millis();
    let seconds = duration.as_secs();
    match (millis, seconds) {
        (0, _) => "< 1 ms".to_owned(),
        (1..1000, _) => format!("{millis} ms"),
        (_, ..60) => format!("{}.{} s", seconds, (millis / 100) % 10),
        (_, _) => format!("{} min {} s", seconds / 60, seconds % 60),
    }
}

/// A time in UTC to the second, such as "Nov 20, 2026, 11:56:50 pm UTC".
pub(super) fn time_text(time: Timestamp) -> String {
    time.strftime("%b %-d, %Y, %-I:%M:%S %P UTC").to_string()
}

/// How long a case's latest attempt took, as its row shows it.
pub(super) struct CaseDuration {
    pub(super) text: String,
    pub(super) pace: CasePace,
}

/// Whether a case's latest attempt took the report's slow threshold or longer.
pub(super) enum CasePace {
    Usual,
    Slow,
}

/// The ordered final attempt's duration, with its retry and slow labels.
pub(super) fn case_duration(
    attempts: &AttemptSequence<AttemptRow<'_>>,
    slow_after: Duration,
) -> CaseDuration {
    let duration = attempts.latest.saved.record.duration;
    let pace = match duration.cmp(&slow_after) {
        Ordering::Less => CasePace::Usual,
        Ordering::Equal | Ordering::Greater => CasePace::Slow,
    };
    let duration = duration_text(duration);
    let paced = match pace {
        CasePace::Usual => duration,
        CasePace::Slow => format!("Slow · {duration}"),
    };
    let text = match attempts.earlier.len() {
        0 => paced,
        _ => format!("Latest attempt · {paced}"),
    };
    CaseDuration { text, pace }
}

/// How many saved attempts belong to no case in the catalog.
pub(super) fn unmatched_attempts_text(count: usize) -> String {
    match count {
        1 => "1 saved attempt without a catalog case".to_owned(),
        _ => format!("{count} saved attempts without catalog cases"),
    }
}

/// A snake case or kebab case name as words with a capital first letter.
pub(super) fn readable_name(name: &str) -> String {
    let text = name.replace(['_', '-'], " ");
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => text,
    }
}

/// Every top-level field of an example in declared order, such as "Subtotal cents 10000 ·
/// Expected discount cents 1000". A value that is not an object is its own text.
pub(super) fn example_values_text(values: &Value) -> String {
    match values {
        Value::Object(fields) => fields
            .iter()
            .map(|(name, value)| format!("{} {}", readable_name(name), example_value_text(value)))
            .collect::<Vec<_>>()
            .join(" · "),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
            example_value_text(values)
        }
    }
}

/// An example value as one line of text.
pub(super) fn example_value_text(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "Yes".to_owned(),
        Value::Bool(false) => "No".to_owned(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(example_value_text)
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(fields) => fields
            .iter()
            .map(|(name, item)| format!("{}: {}", readable_name(name), example_value_text(item)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Why no caller in the scenario's step is known.
pub(super) fn missing_call_site_text(reason: &CallSiteNotFound, runner: TestRunner) -> String {
    match reason {
        CallSiteNotFound::NotRecordedByRunner => {
            let name = match runner {
                TestRunner::CargoTest => "cargo test",
                TestRunner::Nextest => "cargo nextest",
                TestRunner::Go => "Go",
                TestRunner::Lune => "Lune",
                TestRunner::Gleam => "Gleam",
                TestRunner::Odin => "Odin",
            };
            format!("{name} did not record a scenario call site.")
        }
        CallSiteNotFound::StepNotEntered { scenario_file, .. } => format!(
            "The step line that called the failing code is not known because no step was entered in {scenario_file}."
        ),
        CallSiteNotFound::NoMatchingFrame {
            scenario_file,
            step_lines,
            ..
        } => format!(
            "The step line that called the failing code is not known: no stack frame matched {scenario_file}, lines {} to {}.",
            step_lines.first, step_lines.last
        ),
    }
}

/// Why the page shows no lines around a panic whose file could not be read.
pub(super) fn unreadable_frame_text(framed: &FramedPoint, error: &str) -> String {
    format!(
        "The lines around the panic are missing because {} could not be read: {error}",
        framed.read_from
    )
}

/// Why the page shows no lines around a panic whose line is past the end of its file.
pub(super) fn line_outside_file_text(framed: &FramedPoint, line_count: usize) -> String {
    format!(
        "The panic was on line {} of {}, which has {line_count} lines",
        framed.position.line, framed.read_from
    )
}

/// Why an attempt that panicked has no place in the source.
pub(super) fn missing_panic_location_text(reason: MissingPanicLocation) -> &'static str {
    match reason {
        MissingPanicLocation::NotSeenByHook => {
            "The panic's place in the source was not recorded: another panic hook replaced the one that records it, or the panic was resumed without running a hook"
        }
        MissingPanicLocation::MissingFromPanicInfo => {
            "The standard library gave no place in the source for this panic"
        }
        MissingPanicLocation::NotReportedByRunner => {
            "The runner did not report a source position for this process exit"
        }
    }
}

fn panic_step_text(steps: &ScenarioSteps, step: PanicStep) -> String {
    match step {
        PanicStep::BeforeGiven => "Failed before Given".to_owned(),
        PanicStep::InStep(recorded) => match steps.resolve_recorded_step(recorded) {
            Ok(declared) => format!("{}: {}", declared.recorded.label(), declared.content),
            Err(missing) => missing.to_string(),
        },
    }
}
