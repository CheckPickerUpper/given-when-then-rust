//! Opening `report.html` in the browser once it is written, when the settings ask for it.

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then_report::{RunResult, StatusKind};

use crate::settings_file::OpenReport;

/// What happened to the page after the report was written.
pub(crate) enum ReportOpening {
    /// The settings did not ask for the page to open after this run.
    NotAsked,
    Opened,
    Failed {
        path: Utf8PathBuf,
        source: io::Error,
    },
}

#[derive(Debug, Eq, PartialEq)]
enum OpenDecision {
    Open,
    Skip,
}

fn open_decision(open: OpenReport, result: RunResult) -> OpenDecision {
    match open {
        OpenReport::Never => OpenDecision::Skip,
        OpenReport::Always => OpenDecision::Open,
        OpenReport::OnFailure => match result {
            RunResult::NoScenarios => OpenDecision::Skip,
            RunResult::Cases { worst, .. } => match worst.kind {
                StatusKind::Failed | StatusKind::UnexpectedPass | StatusKind::Incomplete => {
                    OpenDecision::Open
                }
                StatusKind::NotYetProven
                | StatusKind::Passed
                | StatusKind::NotRun
                | StatusKind::ToDo => OpenDecision::Skip,
            },
        },
    }
}

/// Opens the page when `open` is `always`, or `on-failure` and a case failed, passed unexpectedly,
/// or has no result.
pub(crate) fn open_report(open: OpenReport, result: RunResult, html: &Utf8Path) -> ReportOpening {
    match open_decision(open, result) {
        OpenDecision::Open => open_in_browser(html),
        OpenDecision::Skip => ReportOpening::NotAsked,
    }
}

/// Starts the program the system opens HTML with, without waiting for it to exit.
fn open_in_browser(html: &Utf8Path) -> ReportOpening {
    match open::that_detached(html) {
        Ok(()) => ReportOpening::Opened,
        Err(source) => ReportOpening::Failed {
            path: html.to_owned(),
            source,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use given_when_then_report::{RunResult, StatusCount, StatusKind};

    use super::{OpenDecision, open_decision};
    use crate::settings_file::OpenReport;

    fn worst_status(kind: StatusKind) -> RunResult {
        RunResult::Cases {
            worst: StatusCount {
                kind,
                cases: NonZeroUsize::MIN,
            },
            total: NonZeroUsize::MIN,
        }
    }

    #[test]
    fn on_failure_opens_for_failed_unexpected_pass_and_incomplete_only() {
        for kind in [
            StatusKind::Failed,
            StatusKind::UnexpectedPass,
            StatusKind::Incomplete,
        ] {
            assert_eq!(
                open_decision(OpenReport::OnFailure, worst_status(kind)),
                OpenDecision::Open,
                "{kind:?} opens the report"
            );
        }
        for kind in [
            StatusKind::NotYetProven,
            StatusKind::Passed,
            StatusKind::NotRun,
            StatusKind::ToDo,
        ] {
            assert_eq!(
                open_decision(OpenReport::OnFailure, worst_status(kind)),
                OpenDecision::Skip,
                "{kind:?} keeps the report closed"
            );
        }
        assert_eq!(
            open_decision(OpenReport::OnFailure, RunResult::NoScenarios),
            OpenDecision::Skip
        );
    }
}
