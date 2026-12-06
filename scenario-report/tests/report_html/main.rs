// Clippy's allow-*-in-tests covers #[cfg(test)] code and does not count a workspace member's tests/ folder (rust-clippy#13981).
#![cfg(test)]

use std::num::NonZeroUsize;
use std::time::Duration;

use given_when_then::panic_location::{
    CallSiteNotFound, MissingPanicLocation, PanicLocation, SourcePosition, StepCallSite,
};
use given_when_then::scenario_catalog::{Feature, FeatureSection, ScenarioRun, ScenarioSteps, Tag};
use given_when_then::scenario_run::{
    AttemptOutcome, Panic, PanicMessage, PanicStep, RecordedStep, RecordedStepPosition,
    ScenarioCase, ScenarioRecord, StepPhase,
};
use given_when_then_report::{
    AttemptReadIssue, AttemptSequence, CaseCapture, CaseOutcome, CodeFrame, CodeHighlightRefusal,
    Exclusion, FramedPoint, FramedPosition, HtmlReportRefusal, IncompleteOutput, IncompleteReason,
    OutputGap, OutputStream, RecordedAttempt, RecordedAttempts, ReportCase, ReportCases,
    ReportExampleCase, ReportScenario, ReportScenarioBody, ReportSettings, RunFacts, RunReport,
    RunnerExit, SavedAttempt, StatusKind, TagCount, TestOutput, TestRunner, WrittenScenario,
    read_run_report, render_html_report, verdict_text,
};
use jiff::Timestamp;
use serde_json::json;
use strum::IntoEnumIterator;

mod assertion_diff;
mod call_site;
mod case_rows;
mod code_frame;
mod expectation_diff;
mod expected_failure;
mod filters;
mod fixtures;
mod fold_groups;
mod printed_output;
mod problems;
mod rerun;
mod run_details;
mod run_summary;
mod saved_report;
mod search;
mod settings;
mod step_stack;
