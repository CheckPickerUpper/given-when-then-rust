use std::io;

use camino::{Utf8Path, Utf8PathBuf};

use crate::report_queries::{OpenDecision, RunResult};
use crate::settings_file::OpenBehavior;

pub(crate) enum ReportOpening {
    NotAsked,
    Opened,
    Failed {
        path: Utf8PathBuf,
        source: io::Error,
    },
}

fn open_decision(open: OpenBehavior, result: RunResult) -> OpenDecision {
    match open {
        OpenBehavior::Never => OpenDecision::Skip,
        OpenBehavior::Always => OpenDecision::Open,
        OpenBehavior::OnFailure => match result {
            RunResult::NoScenarios => OpenDecision::Skip,
            RunResult::Cases { worst } => worst.descriptor.opens_on_failure,
        },
    }
}

#[must_use]
pub(crate) fn open_report(open: OpenBehavior, result: RunResult, html: &Utf8Path) -> ReportOpening {
    match open_decision(open, result) {
        OpenDecision::Open => open_in_browser(html),
        OpenDecision::Skip => ReportOpening::NotAsked,
    }
}

fn open_in_browser(html: &Utf8Path) -> ReportOpening {
    match open::that_detached(html) {
        Ok(()) => ReportOpening::Opened,
        Err(source) => ReportOpening::Failed {
            path: html.to_owned(),
            source,
        },
    }
}
