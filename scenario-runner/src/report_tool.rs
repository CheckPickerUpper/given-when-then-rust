use std::ffi::OsString;
use std::io;
use std::num::NonZeroU64;
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::string::FromUtf8Error;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::run_refusal::command_line;

pub(crate) struct ReportTool {
    executable: OsString,
}

impl ReportTool {
    #[must_use]
    pub(crate) fn new(executable: OsString) -> Self {
        Self { executable }
    }

    fn command(&self) -> Command {
        Command::new(&self.executable)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum OpenBehavior {
    Always,
    OnFailure,
    Never,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ResolvedSettings {
    pub(crate) title: String,
    pub(crate) open: OpenBehavior,
    pub(crate) slow_ms: NonZeroU64,
}

#[derive(Clone, Debug, Deserialize)]
struct ProjectSettingsWire {
    #[serde(flatten)]
    report: ResolvedSettings,
}

pub(crate) struct CompareRequest {
    pub(crate) previous: Utf8PathBuf,
    pub(crate) current: Utf8PathBuf,
    pub(crate) report_dir: Option<Utf8PathBuf>,
}

#[derive(Debug, Error)]
pub(crate) enum ReportToolRefusal {
    #[error(
        "Cannot start report tool {executable:?} ({command}): {source}. Install `gwt-report` on PATH or set GWT_REPORT_BIN."
    )]
    Spawn {
        executable: OsString,
        command: String,
        #[source]
        source: io::Error,
    },
    #[error("Project settings refused by {command} ({status}): {detail}")]
    SettingsRejected {
        command: String,
        status: ExitStatus,
        detail: String,
    },
    #[error("{command} printed non-UTF-8 settings JSON: {source}")]
    SettingsOutputNotUtf8 {
        command: String,
        #[source]
        source: FromUtf8Error,
    },
    #[error("Cannot decode settings JSON from {command}: {source}")]
    SettingsDecode {
        command: String,
        #[source]
        source: serde_json::Error,
    },
}

pub(crate) fn read_project_settings(
    tool: &ReportTool,
    project: &Utf8Path,
) -> Result<ResolvedSettings, ReportToolRefusal> {
    let mut command = tool.command();
    command.args(["check-settings", "--json", "--", project.as_str()]);
    let output = command
        .output()
        .map_err(|source| ReportToolRefusal::Spawn {
            executable: tool.executable.clone(),
            command: command_line(&command),
            source,
        })?;
    if !output.status.success() {
        return Err(ReportToolRefusal::SettingsRejected {
            command: command_line(&command),
            status: output.status,
            detail: command_error_detail(&output),
        });
    }
    let stdout = String::from_utf8(output.stdout).map_err(|source| {
        ReportToolRefusal::SettingsOutputNotUtf8 {
            command: command_line(&command),
            source,
        }
    })?;
    let decoded: ProjectSettingsWire =
        serde_json::from_str(&stdout).map_err(|source| ReportToolRefusal::SettingsDecode {
            command: command_line(&command),
            source,
        })?;
    Ok(decoded.report)
}

pub(crate) fn render_run(
    tool: &ReportTool,
    run_directory: &Utf8Path,
) -> Result<ExitCode, ReportToolRefusal> {
    let mut command = tool.command();
    command.args(["render", "--propagate-exit", "--", run_directory.as_str()]);
    run_passthrough(tool, &mut command)
}

pub(crate) fn compare_reports(
    tool: &ReportTool,
    request: &CompareRequest,
) -> Result<ExitCode, ReportToolRefusal> {
    let mut command = tool.command();
    command.args([
        "compare",
        "--previous",
        request.previous.as_str(),
        "--current",
        request.current.as_str(),
    ]);
    if let Some(directory) = &request.report_dir {
        command.args(["--report-dir", directory.as_str()]);
    }
    run_passthrough(tool, &mut command)
}

pub(crate) fn check_settings(
    tool: &ReportTool,
    project: &Utf8Path,
) -> Result<ExitCode, ReportToolRefusal> {
    let mut command = tool.command();
    command.args(["check-settings", "--", project.as_str()]);
    run_passthrough(tool, &mut command)
}

fn run_passthrough(
    tool: &ReportTool,
    command: &mut Command,
) -> Result<ExitCode, ReportToolRefusal> {
    let status = command
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|source| ReportToolRefusal::Spawn {
            executable: tool.executable.clone(),
            command: command_line(command),
            source,
        })?;
    Ok(status_to_exit_code(status))
}

fn command_error_detail(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if !stderr.is_empty() {
        return stderr;
    }
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn status_to_exit_code(status: ExitStatus) -> ExitCode {
    match status.code() {
        Some(code) => match u8::try_from(code) {
            Ok(byte) => ExitCode::from(byte),
            Err(_) => ExitCode::FAILURE,
        },
        None => ExitCode::FAILURE,
    }
}
