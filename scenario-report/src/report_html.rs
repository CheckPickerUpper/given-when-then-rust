//! Offline HTML rendering of a run report.

use std::borrow::Cow;
use std::convert::Infallible;
use std::fs;
use std::io;
use std::num::NonZeroUsize;
use std::ops::Deref;

use askama::Template;
use askama::filters::Safe;
use camino::Utf8Path;
use given_when_then::expectation::{AssertionIntent, AssertionPolarity, ExpectationFailure};
use given_when_then::matchers::MatcherId;
use given_when_then::panic_location::{AssertionLocation, PanicLocation, StepCallSite};
use given_when_then::scenario_catalog::FeatureSection;
use given_when_then::scenario_run::{
    AttemptOutcome, InterruptedStepTrace, NativeAssertion, NativeFailure, NativeMark,
    NativeStepTrace, PanicStep, RecordedStep, ScenarioCase,
};
use similar::ChangeTag;
use thiserror::Error;

use super::attempt_records::{AttemptReadIssue, AttemptSequence, SavedAttempt};
use super::case_search::case_search_text;
use super::code_frame::{CodeFrame, FramedPosition, GoAssertionFrame, GoLineSource};
use super::code_highlight::{CodeHighlightRefusal, CodeHighlighter, CodeLanguage};
use super::group_disclosure::{CaseGroup, GroupDisclosure, group_summary};
use super::luau_run_scope::{CaseRetries, LuauSources, SkippedScenarios};
use super::matcher_catalog::{MatcherCatalog, MatcherLink};
use super::output_colour::{OutputColour, StreamPrints, colour_stream};
use super::panic_display::{
    ExpectationValues, PanicDisplay, PanicSummary, UnexpectedPassSummary, expectation_values,
    panic_display,
};
use super::printed_output::{
    OutputDiagnostic, PrintedOutput, PrintedStreams, missing_stream_text, output_line_count_text,
    printed_output, printed_streams,
};
use super::problem_groups::{ProblemGroupHeader, group_problems, problem_group_count};
use super::report_text::{
    CaseNote, CasePace, build_stage_command, build_stage_text, case_duration, case_note,
    case_path_text, duration_text, example_values_text, go_invocation_command,
    go_invocation_result, go_overridden_skip_reason, incomplete_reason_text,
    line_outside_file_text, listed_binaries_text, luau_assertion_call, luau_run_scope,
    missing_call_site_text, missing_panic_location_text, native_failure_reason,
    native_matcher_text, output_gap_text, problems_heading_text, readable_name, run_time_text,
    run_verdict, run_warnings, runner_command_line, runner_exit_text, section_path_text,
    show_go_run_details, source_text, status_count_text, tags_attribute, time_text,
    unmatched_attempts_text, unreadable_frame_text,
};
use super::rerun_command::{RerunCommand, RerunOrigin, rerun_command};
use super::run_facts::{
    DiscoveryEvidence, GoInvocationSelection, LuauSelection, RunIdentity, RunScope, TestRunner,
    go_run_context,
};
use super::run_provenance::{RunObservation, UnreadableRunObservation, WorktreeStatus};
use super::run_report::{
    AttemptPrints, AttemptRow, CaseFailure, CaseOutcome, CaseOutputEvidence, CasePlace,
    CaseSection, CaseStatus, FlakyAttemptEvidence, LocatedCaseKind, RecordedAttempts, ReportCases,
    ReportProblems, ReportScenarioBody, RunReport, SkippedCase, SkippedCaseDeclaration, StatusKind,
    UnassignedOutput, WrittenCase, WrittenScenario, attempt_status, case_steps, scenario_case,
};
use super::step_stack::{PanicHeading, StackEntry, StepState, UnplacedEvidence, case_stack};
use super::test_output::{FlakyPolicy, FlakyRejection, JunitCapture, JunitOutput, OutputStream};

/// Why a report could not be written as HTML.
#[derive(Debug, Error)]
pub enum HtmlReportRefusal {
    #[error("Cannot render the report page: {0}")]
    Render(#[source] askama::Error),
    #[error("Cannot highlight the code on the report page: {0}")]
    Highlight(#[source] CodeHighlightRefusal),
    #[error("Cannot write the HTML report: {0}")]
    Write(#[source] io::Error),
}

/// The refusal for a failed render. A highlight refusal raised by `?` in the template comes
/// back from askama as its boxed custom error, and is given its own variant again.
fn render_refusal(error: askama::Error) -> HtmlReportRefusal {
    let askama::Error::Custom(source) = error else {
        return HtmlReportRefusal::Render(error);
    };
    match source.downcast::<CodeHighlightRefusal>() {
        Ok(refusal) => HtmlReportRefusal::Highlight(*refusal),
        Err(source) => HtmlReportRefusal::Render(askama::Error::Custom(source)),
    }
}

/// Where a scenario's heading sits, which sets its heading level: a scenario directly in a
/// Feature sits under the Feature's h3, and one in a Rule sits under the Rule's h4.
#[derive(Clone, Copy, Debug, strum::Display)]
enum ScenarioHeading {
    #[strum(serialize = "h4")]
    Feature,
    #[strum(serialize = "h5")]
    Rule,
}

#[derive(Clone, Copy, strum::Display)]
enum FrameCaption {
    #[strum(serialize = "")]
    Primary,
    #[strum(serialize = "Called from ")]
    Called,
    #[strum(serialize = "Declared at ")]
    StepDeclaration,
}

const GO_OUTSIDE_CASE_OUTPUT_ID: &str = "go-test-output-outside-cases";
const GO_OUTSIDE_CASE_OUTPUT_LABEL: &str = "Go test output outside cases";

enum OutputAnchor {
    Inline,
    GoOutsideCases,
}

enum RerunVisibility {
    Shown,
    OnCopyFailure,
}

enum EvidenceLocation<'report> {
    Panic(&'report PanicLocation<FramedPosition>),
    Assertion(&'report AssertionLocation<FramedPosition>),
    NativeAssertion {
        position: &'report FramedPosition,
        call_site: &'report StepCallSite<FramedPosition>,
    },
    Callback(&'report FramedPosition),
    StepDeclaration(&'report FramedPosition),
}

impl EvidenceLocation<'_> {
    fn disclosure_label(&self) -> &'static str {
        match self {
            Self::Assertion(assertion) => match &assertion.position {
                FramedPosition::Go(_) => "Assertion source",
                FramedPosition::Point(_) => "Source",
            },
            Self::NativeAssertion { .. } => "Assertion source",
            Self::Callback(_) => "Callback source",
            Self::StepDeclaration(_) => "Step declaration",
            Self::Panic(_) => "Source",
        }
    }
}

enum CaseAttemptHistory<'report> {
    Ordered(AttemptSequence<AttemptRow<'report>>),
    Earlier(Vec<AttemptRow<'report>>),
    Unverified(Vec<AttemptRow<'report>>),
    NoAttempts,
}

enum AttemptLabels {
    Chronological,
    Unverified,
}

fn case_attempt_history(outcome: &CaseOutcome) -> CaseAttemptHistory<'_> {
    let attempts = match outcome {
        CaseOutcome::Ran { attempts }
        | CaseOutcome::RejectedFlaky {
            evidence: FlakyAttemptEvidence::Ordered { attempts },
            ..
        } => attempts,
        CaseOutcome::RejectedFlaky {
            evidence: FlakyAttemptEvidence::Unverified { .. },
            ..
        }
        | CaseOutcome::Incomplete { .. } => {
            return CaseAttemptHistory::Unverified(outcome.attempt_rows());
        }
        CaseOutcome::IncompleteRetry { .. } => {
            return CaseAttemptHistory::Earlier(outcome.attempt_rows());
        }
        CaseOutcome::NotRun { .. }
        | CaseOutcome::AuthoredSkipped { .. }
        | CaseOutcome::NativeSkipped { .. } => {
            return CaseAttemptHistory::NoAttempts;
        }
    };
    let earlier_count = match attempts {
        RecordedAttempts::Assigned(AttemptSequence { earlier, .. }) => earlier.len(),
        RecordedAttempts::Unassigned {
            attempts: AttemptSequence { earlier, .. },
            ..
        } => earlier.len(),
    };
    let mut earlier = outcome.attempt_rows();
    earlier.truncate(earlier_count);
    let latest = attempts.latest();
    CaseAttemptHistory::Ordered(AttemptSequence {
        earlier,
        latest: AttemptRow {
            saved: latest.saved,
            output: Some(latest.output),
        },
    })
}

fn failing_attempt_number(
    status: &CaseStatus<'_, Infallible>,
    history: &CaseAttemptHistory<'_>,
) -> Option<usize> {
    match status {
        CaseStatus::Failed {
            failure: CaseFailure::Panicked { .. } | CaseFailure::Native { .. },
        } => match history {
            CaseAttemptHistory::Ordered(sequence) => Some(sequence.earlier.len() + 1),
            CaseAttemptHistory::Earlier(_)
            | CaseAttemptHistory::Unverified(_)
            | CaseAttemptHistory::NoAttempts => None,
        },
        CaseStatus::Failed {
            failure: CaseFailure::RejectedFlaky { .. },
        }
        | CaseStatus::UnexpectedPass { .. }
        | CaseStatus::NotYetProven { .. }
        | CaseStatus::Passed(_)
        | CaseStatus::Incomplete { .. }
        | CaseStatus::NotRun { .. } => None,
        CaseStatus::ToDo(impossible) => match *impossible {},
    }
}

fn evidence_position<'report>(
    location: &EvidenceLocation<'report>,
) -> Option<&'report FramedPosition> {
    match location {
        EvidenceLocation::Panic(PanicLocation::At { position, .. })
        | EvidenceLocation::Assertion(AssertionLocation { position, .. }) => Some(position),
        EvidenceLocation::NativeAssertion { position, .. }
        | EvidenceLocation::Callback(position)
        | EvidenceLocation::StepDeclaration(position) => Some(position),
        EvidenceLocation::Panic(PanicLocation::Missing(_)) => None,
    }
}

enum WorktreeDisplay<'report> {
    Clean,
    Entries(&'report [String]),
}

fn worktree_display(status: &WorktreeStatus) -> WorktreeDisplay<'_> {
    match status.entries.as_slice() {
        [] => WorktreeDisplay::Clean,
        entries => WorktreeDisplay::Entries(entries),
    }
}

fn case_id(behavior: &str, case: &LocatedCaseKind<'_>) -> String {
    match case {
        LocatedCaseKind::ToDo
        | LocatedCaseKind::Written {
            case: WrittenCase::Single { .. },
            ..
        } => format!("case-scenario-{behavior}"),
        LocatedCaseKind::Skipped { case, .. } => match &case.declaration {
            SkippedCaseDeclaration::Single => format!("case-scenario-{behavior}"),
            SkippedCaseDeclaration::Example { key, .. } => {
                format!("case-example-{}-{behavior}-{key}", behavior.len())
            }
        },
        LocatedCaseKind::Written {
            case: WrittenCase::Example { example },
            ..
        } => format!("case-example-{}-{behavior}-{}", behavior.len(), example.key),
    }
}

fn case_breadcrumb_text(place: &CasePlace<'_>, case: &LocatedCaseKind<'_>) -> String {
    match case {
        LocatedCaseKind::Written {
            case: WrittenCase::Example { .. },
            ..
        } => case_path_text(place),
        LocatedCaseKind::ToDo
        | LocatedCaseKind::Skipped { .. }
        | LocatedCaseKind::Written {
            case: WrittenCase::Single { .. },
            ..
        } => section_path_text(place),
    }
}

fn skipped_title(scenario: &str, case: &SkippedCase) -> String {
    match &case.declaration {
        SkippedCaseDeclaration::Single => scenario.to_owned(),
        SkippedCaseDeclaration::Example { key, .. } => {
            format!("{scenario} · {}", readable_name(key))
        }
    }
}

fn skipped_note(reason: &str, case: &SkippedCase) -> String {
    super::report_text::authored_skip_text(reason, case.exclusion).to_owned()
}

fn step_attempt<'report>(
    status: &CaseStatus<'report, Infallible>,
) -> Option<&'report SavedAttempt> {
    match status {
        CaseStatus::Failed {
            failure:
                CaseFailure::Panicked {
                    attempt: primary, ..
                }
                | CaseFailure::Native {
                    attempt: primary, ..
                },
        }
        | CaseStatus::UnexpectedPass {
            attempt: primary, ..
        }
        | CaseStatus::NotYetProven {
            attempt: primary, ..
        } => Some(primary),
        CaseStatus::Failed {
            failure:
                CaseFailure::RejectedFlaky {
                    evidence: FlakyAttemptEvidence::Ordered { attempts, .. },
                    ..
                },
        } => {
            let latest = attempts.latest().saved;
            match latest.record.outcome {
                AttemptOutcome::Passed | AttemptOutcome::Skipped { .. } => None,
                AttemptOutcome::Panicked(_)
                | AttemptOutcome::UnexpectedPass(_)
                | AttemptOutcome::NotYetProven(_)
                | AttemptOutcome::Failed { .. } => Some(latest),
            }
        }
        CaseStatus::Failed {
            failure:
                CaseFailure::RejectedFlaky {
                    evidence: FlakyAttemptEvidence::Unverified { .. },
                    ..
                },
        }
        | CaseStatus::Passed(_)
        | CaseStatus::Incomplete { .. }
        | CaseStatus::NotRun { .. } => None,
        CaseStatus::ToDo(impossible) => match *impossible {},
    }
}

fn native_failure_assertions(
    failure: &NativeFailure<FramedPosition>,
) -> &[NativeAssertion<FramedPosition>] {
    match failure {
        NativeFailure::StepFailed { assertions, .. }
        | NativeFailure::UnknownStep { assertions, .. } => assertions,
    }
}

fn has_unconfirmed_mark(failure: &NativeFailure<FramedPosition>) -> bool {
    native_failure_assertions(failure)
        .iter()
        .any(|assertion| matches!(assertion, NativeAssertion::Marked { .. }))
}

fn attempt_location(attempt: &SavedAttempt) -> Option<EvidenceLocation<'_>> {
    match &attempt.record.outcome {
        AttemptOutcome::Panicked(panic) => Some(EvidenceLocation::Panic(&panic.location)),
        AttemptOutcome::UnexpectedPass(unexpected_pass) => {
            Some(EvidenceLocation::Assertion(&unexpected_pass.location))
        }
        AttemptOutcome::NotYetProven(expected_failure) => {
            Some(EvidenceLocation::Assertion(&expected_failure.location))
        }
        AttemptOutcome::Failed { failure } => match failure.as_ref() {
            NativeFailure::StepFailed { declaration, .. } => {
                Some(EvidenceLocation::StepDeclaration(declaration))
            }
            NativeFailure::UnknownStep { .. } => None,
        },
        AttemptOutcome::Passed | AttemptOutcome::Skipped { .. } => None,
    }
}

fn attempt_printed_output<'report>(
    native_test: &str,
    entry: &AttemptRow<'report>,
) -> Option<PrintedOutput<'report>> {
    match entry.output {
        Some(output @ AttemptPrints::Assigned(_)) => Some(printed_output(
            native_test,
            &attempt_output_diagnostic(entry.saved),
            &output,
        )),
        Some(AttemptPrints::Unassigned(_)) | None => None,
    }
}

fn attempt_output_diagnostic(attempt: &SavedAttempt) -> OutputDiagnostic<'_> {
    match &attempt.record.outcome {
        AttemptOutcome::Panicked(panic) => OutputDiagnostic::Panic(panic),
        AttemptOutcome::UnexpectedPass(unexpected_pass) => {
            let case = match &attempt.record.case {
                ScenarioCase::Single { behavior } => ScenarioCase::Single {
                    behavior: behavior.as_str(),
                },
                ScenarioCase::Example { behavior, key } => ScenarioCase::Example {
                    behavior: behavior.as_str(),
                    key: key.as_str(),
                },
            };
            OutputDiagnostic::UnexpectedPass {
                case,
                unexpected_pass,
            }
        }
        AttemptOutcome::Passed
        | AttemptOutcome::Skipped { .. }
        | AttemptOutcome::NotYetProven(_)
        | AttemptOutcome::Failed { .. } => OutputDiagnostic::NoDiagnostic,
    }
}

#[derive(Template)]
#[template(path = "report_page.html")]
struct ReportPage<'report> {
    report: &'report RunReport,
    report_json: &'report Utf8Path,
    outside_case_output: StreamPrints<'report>,
    highlighter: CodeHighlighter,
}

impl ReportPage<'_> {
    fn matcher_reference(&self) -> Option<&MatcherCatalog> {
        match (self.report.run.runner, &self.report.matcher_catalog) {
            (TestRunner::CargoTest | TestRunner::Nextest, catalog)
            | (
                TestRunner::Go | TestRunner::Lune | TestRunner::Gleam,
                catalog @ MatcherCatalog::Recorded { .. },
            ) => Some(catalog),
            (
                TestRunner::Go | TestRunner::Lune | TestRunner::Gleam | TestRunner::Odin,
                MatcherCatalog::NotRecorded,
            )
            | (TestRunner::Odin, MatcherCatalog::Recorded { .. }) => None,
        }
    }

    fn matcher_link(&self, id: &MatcherId) -> Option<MatcherLink<'_>> {
        self.matcher_reference()?.matcher_link(id)
    }

    fn matcher_example_html(&self, example: &str) -> Result<Safe<String>, CodeHighlightRefusal> {
        let language = match self.report.run.runner {
            TestRunner::Go => CodeLanguage::Go,
            TestRunner::CargoTest | TestRunner::Nextest => CodeLanguage::Rust,
            TestRunner::Lune => CodeLanguage::TypeScript,
            TestRunner::Gleam => CodeLanguage::Gleam,
            TestRunner::Odin => CodeLanguage::Plain,
        };
        self.highlighter.code_html(language, example)
    }

    fn source_html(&self, location: &EvidenceLocation<'_>) -> Result<Safe<String>, askama::Error> {
        source_disclosure_html(location, &self.highlighter, self.report.run.runner)
    }

    fn callback_source<'trace>(
        &self,
        trace: &'trace InterruptedStepTrace<FramedPosition>,
    ) -> Option<&'trace FramedPosition> {
        let workspace = match &self.report.run.identity {
            RunIdentity::Recorded { workspace, .. } => Utf8Path::new(workspace),
            RunIdentity::NotRecorded => return None,
        };
        trace.frames().find_map(|frame| match &frame.location {
            FramedPosition::Go(GoAssertionFrame::GoLine {
                source: GoLineSource::Resolved { read_from, .. },
                ..
            }) if read_from.starts_with(workspace) => Some(&frame.location),
            FramedPosition::Go(
                GoAssertionFrame::GoLine { .. } | GoAssertionFrame::GoUnavailable { .. },
            )
            | FramedPosition::Point(_) => None,
        })
    }

    fn failed_step_location<'step>(
        &self,
        declaration: &'step FramedPosition,
        trace: &'step NativeStepTrace<FramedPosition>,
    ) -> EvidenceLocation<'step> {
        match trace
            .observed()
            .and_then(|trace| self.callback_source(trace))
        {
            Some(position) => EvidenceLocation::Callback(position),
            None => EvidenceLocation::StepDeclaration(declaration),
        }
    }

    fn native_assertions_html(
        &self,
        assertions: &[NativeAssertion<FramedPosition>],
    ) -> Result<Safe<String>, askama::Error> {
        GoAssertionEvidence {
            assertions,
            highlighter: &self.highlighter,
            matcher_catalog: self.matcher_reference(),
            runner: self.report.run.runner,
        }
        .render()
        .map(Safe)
    }

    /// One case's row. askama copies a macro's code into every place that calls it, so the row
    /// renders through its own template, whose code the compiler checks once.
    fn case_row_html(
        &self,
        place: &CasePlace<'_>,
        written: &WrittenScenario,
        case: &WrittenCase<'_>,
    ) -> Result<Safe<String>, askama::Error> {
        CaseRowHtml {
            page: self,
            place: *place,
            written,
            case,
        }
        .render()
        .map(Safe)
    }

    /// The command line that ran the tests, highlighted as a shell reads it.
    fn command_html(&self, command: &str) -> Result<Safe<String>, CodeHighlightRefusal> {
        self.highlighter
            .code_html(CodeLanguage::ShellScript, command)
    }
}

/// One case's row of the report page, with the page it belongs to.
#[derive(Template)]
#[template(
    source = r#"{%- import "report_page.html" as page -%}{{ page::case_row(place, written, case) }}"#,
    ext = "html"
)]
struct CaseRowHtml<'page, 'report> {
    page: &'page ReportPage<'report>,
    place: CasePlace<'page>,
    written: &'page WrittenScenario,
    case: &'page WrittenCase<'page>,
}

/// The row's template reads the page's report and helpers as its own.
impl<'report> Deref for CaseRowHtml<'_, 'report> {
    type Target = ReportPage<'report>;

    fn deref(&self) -> &Self::Target {
        self.page
    }
}

#[derive(Template)]
#[template(path = "callback_stack.html")]
struct CallbackStack<'report> {
    trace: &'report InterruptedStepTrace<FramedPosition>,
}

pub(super) fn callback_stack_html(
    trace: &InterruptedStepTrace<FramedPosition>,
) -> Result<Safe<String>, askama::Error> {
    CallbackStack { trace }.render().map(Safe)
}

#[derive(Template)]
#[template(path = "source_disclosure.html")]
struct SourceDisclosure<'report, 'highlight> {
    location: &'report EvidenceLocation<'report>,
    highlighter: &'highlight CodeHighlighter,
    runner: TestRunner,
}

impl SourceDisclosure<'_, '_> {
    fn frame_html(
        &self,
        position: &FramedPosition,
        caption: FrameCaption,
    ) -> Result<Safe<String>, askama::Error> {
        source_frame_html(position, caption, self.highlighter)
    }
}

fn source_disclosure_html(
    location: &EvidenceLocation<'_>,
    highlighter: &CodeHighlighter,
    runner: TestRunner,
) -> Result<Safe<String>, askama::Error> {
    SourceDisclosure {
        location,
        highlighter,
        runner,
    }
    .render()
    .map(Safe)
}

#[derive(Template)]
#[template(path = "source_frame.html")]
struct SourceFrame<'report> {
    position: &'report FramedPosition,
    caption: FrameCaption,
    highlighter: &'report CodeHighlighter,
}

impl SourceFrame<'_> {
    fn code_frame_html(
        &self,
        read_from: &Utf8Path,
        lines: &[String],
        first_line: NonZeroUsize,
        line: u32,
        column: u32,
    ) -> Result<Safe<String>, CodeHighlightRefusal> {
        self.highlighter.numbered_lines_html(
            CodeLanguage::of_source(read_from),
            lines,
            first_line,
            line,
            Some(column),
        )
    }

    fn line_html(
        &self,
        read_from: &Utf8Path,
        lines: &[String],
        first_line: NonZeroUsize,
        marked_line: u32,
    ) -> Result<Safe<String>, CodeHighlightRefusal> {
        self.highlighter.numbered_lines_html(
            CodeLanguage::of_source(read_from),
            lines,
            first_line,
            marked_line,
            None,
        )
    }
}

fn source_frame_html(
    position: &FramedPosition,
    caption: FrameCaption,
    highlighter: &CodeHighlighter,
) -> Result<Safe<String>, askama::Error> {
    SourceFrame {
        position,
        caption,
        highlighter,
    }
    .render()
    .map(Safe)
}

#[derive(Template)]
#[template(path = "go_assertion_evidence.html")]
struct GoAssertionEvidence<'report> {
    assertions: &'report [NativeAssertion<FramedPosition>],
    highlighter: &'report CodeHighlighter,
    matcher_catalog: Option<&'report MatcherCatalog>,
    runner: TestRunner,
}

impl GoAssertionEvidence<'_> {
    fn matcher_link(&self, id: &MatcherId) -> Option<MatcherLink<'_>> {
        self.matcher_catalog?.matcher_link(id)
    }

    fn source_html(&self, detail: &GoAssertionDetail<'_>) -> Result<Safe<String>, askama::Error> {
        source_disclosure_html(
            &EvidenceLocation::NativeAssertion {
                position: detail.position,
                call_site: detail.call_site,
            },
            self.highlighter,
            self.runner,
        )
    }
}

struct GoAssertionDetail<'report> {
    summary: Cow<'report, str>,
    comparison: &'report ExpectationFailure,
    position: &'report FramedPosition,
    call_site: &'report StepCallSite<FramedPosition>,
}

fn assertion_detail(assertion: &NativeAssertion<FramedPosition>) -> GoAssertionDetail<'_> {
    match assertion {
        NativeAssertion::Mismatch {
            comparison,
            position,
            call_site,
        } => GoAssertionDetail {
            summary: Cow::Borrowed("Comparison failed"),
            comparison,
            position,
            call_site,
        },
        NativeAssertion::Refused {
            comparison,
            reason,
            position,
            call_site,
        } => GoAssertionDetail {
            summary: Cow::Owned(format!("Matcher refused the comparison. {reason}")),
            comparison,
            position,
            call_site,
        },
        NativeAssertion::Marked {
            step,
            result,
            comparison,
            position,
            call_site,
        } => {
            let summary = match result {
                NativeMark::ExpectedMismatch => format!(
                    "Go recorded an expected mismatch in {step}. The test outcome did not confirm the mark."
                ),
                NativeMark::UnexpectedPass => format!(
                    "Go recorded a marked comparison that passed in {step}. The test outcome did not confirm the mark."
                ),
            };
            GoAssertionDetail {
                summary: Cow::Owned(summary),
                comparison,
                position,
                call_site,
            }
        }
    }
}

/// Where the page is written and which saved report its rerun commands open.
#[derive(Clone, Copy)]
pub struct HtmlReportPaths<'path> {
    pub html: &'path Utf8Path,
    pub report_json: &'path Utf8Path,
}

/// Writes the HTML page with rerun commands that refer to the original saved report.
///
/// # Errors
/// Returns a refusal if rendering or writing the page fails.
pub fn write_html_report(
    report: &RunReport,
    paths: HtmlReportPaths<'_>,
) -> Result<(), HtmlReportRefusal> {
    let html = render_report_page(report, paths.report_json)?;
    fs::write(paths.html, html).map_err(HtmlReportRefusal::Write)
}

/// Renders a self-contained HTML page with rerun commands that open a sibling report.json.
///
/// # Errors
/// Returns a refusal if loading the code highlighter, highlighting or rendering fails.
pub fn render_html_report(report: &RunReport) -> Result<String, HtmlReportRefusal> {
    render_report_page(report, Utf8Path::new("report.json"))
}

fn render_report_page(
    report: &RunReport,
    report_json: &Utf8Path,
) -> Result<String, HtmlReportRefusal> {
    let highlighter = CodeHighlighter::builtin().map_err(HtmlReportRefusal::Highlight)?;
    let outside_case_output = go_run_context(&report.run.identity)
        .map_or(StreamPrints::Nothing, |(_, context)| {
            colour_stream(Cow::Borrowed(&context.output.test))
        });
    ReportPage {
        report,
        report_json,
        outside_case_output,
        highlighter,
    }
    .render()
    .map_err(render_refusal)
}
