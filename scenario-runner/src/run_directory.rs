use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use jiff::Timestamp;
use thiserror::Error;

use crate::run_refusal::RunRefusal;

#[derive(Debug, Error)]
#[error("Cannot create the directory {directory}: {source}")]
pub(crate) struct CreateDirectoryRefusal {
    pub(crate) directory: Utf8PathBuf,
    #[source]
    pub(crate) source: io::Error,
}

pub(crate) struct RunDirectory {
    pub(crate) id: String,
    pub(crate) root: Utf8PathBuf,
    pub(crate) attempts: Utf8PathBuf,
    pub(crate) catalogs: Utf8PathBuf,
    pub(crate) junit: Utf8PathBuf,
    pub(crate) nextest_tool_config: Utf8PathBuf,
    pub(crate) report_json: Utf8PathBuf,
    pub(crate) report_html: Utf8PathBuf,
}

pub(crate) fn create_run_directory(
    report_directory: &Utf8Path,
    started_at: Timestamp,
) -> Result<RunDirectory, RunRefusal> {
    let root = temporary_report_directory(report_directory, "run", started_at)?.keep();
    let root =
        Utf8PathBuf::from_path_buf(root).map_err(|path| RunRefusal::RunDirectoryName { path })?;
    let Some(id) = root.file_name().map(str::to_owned) else {
        return Err(RunRefusal::RunDirectoryName { path: root.into() });
    };
    let attempts = root.join("attempts");
    let catalogs = root.join("catalogs");
    create_directory_all(&attempts)?;
    create_directory_all(&catalogs)?;
    Ok(RunDirectory {
        id,
        junit: root.join("junit.xml"),
        nextest_tool_config: root.join("nextest-tool-config.toml"),
        report_json: root.join("report.json"),
        report_html: root.join("report.html"),
        root,
        attempts,
        catalogs,
    })
}

pub(crate) fn temporary_report_directory(
    report_directory: &Utf8Path,
    operation: &str,
    started_at: Timestamp,
) -> Result<tempfile::TempDir, CreateDirectoryRefusal> {
    create_directory_all(report_directory)?;
    let prefix = format!("{operation}-{}-", started_at.strftime("%Y%m%dT%H%M%SZ"));
    tempfile::Builder::new()
        .prefix(&prefix)
        .tempdir_in(report_directory)
        .map_err(|source| CreateDirectoryRefusal {
            directory: report_directory.join(format!("{prefix}*")),
            source,
        })
}

fn create_directory_all(directory: &Utf8Path) -> Result<(), CreateDirectoryRefusal> {
    std::fs::create_dir_all(directory).map_err(|source| CreateDirectoryRefusal {
        directory: directory.to_owned(),
        source,
    })
}
