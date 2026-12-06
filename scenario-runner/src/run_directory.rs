//! A new directory for one run, named after the time it started, with its
//! `attempts/` and `catalogs/` directories.

use camino::{Utf8Path, Utf8PathBuf};
use jiff::Timestamp;

use crate::run_refusal::RunRefusal;

/// The directories of one run, and where nextest writes the run's JUnit report and reads its
/// tool config; the directory's name is the run's id.
pub(crate) struct RunDirectory {
    pub(crate) id: String,
    pub(crate) root: Utf8PathBuf,
    pub(crate) attempts: Utf8PathBuf,
    pub(crate) catalogs: Utf8PathBuf,
    pub(crate) junit: Utf8PathBuf,
    pub(crate) nextest_tool_config: Utf8PathBuf,
}

impl RunDirectory {
    /// Creates a directory no earlier run used inside the report directory, and keeps it.
    pub(crate) fn create(
        report_directory: &Utf8Path,
        started_at: Timestamp,
    ) -> Result<Self, RunRefusal> {
        let root = temporary_report_directory(report_directory, "run", started_at)?.keep();
        let root = Utf8PathBuf::from_path_buf(root)
            .map_err(|path| RunRefusal::RunDirectoryName { path })?;
        let Some(id) = root.file_name().map(str::to_owned) else {
            return Err(RunRefusal::RunDirectoryName { path: root.into() });
        };
        let attempts = root.join("attempts");
        let catalogs = root.join("catalogs");
        create_directory_all(&attempts)?;
        create_directory_all(&catalogs)?;
        Ok(Self {
            id,
            junit: root.join("junit.xml"),
            nextest_tool_config: root.join("nextest-tool-config.toml"),
            root,
            attempts,
            catalogs,
        })
    }
}

/// Allocates a uniquely named directory that callers can keep after writing its report.
pub(crate) fn temporary_report_directory(
    report_directory: &Utf8Path,
    operation: &str,
    started_at: Timestamp,
) -> Result<tempfile::TempDir, RunRefusal> {
    create_directory_all(report_directory)?;
    let prefix = format!("{operation}-{}-", started_at.strftime("%Y%m%dT%H%M%SZ"));
    tempfile::Builder::new()
        .prefix(&prefix)
        .tempdir_in(report_directory)
        .map_err(|source| RunRefusal::CreateDirectory {
            directory: report_directory.join(format!("{prefix}*")),
            source,
        })
}

fn create_directory_all(directory: &Utf8Path) -> Result<(), RunRefusal> {
    std::fs::create_dir_all(directory).map_err(|source| RunRefusal::CreateDirectory {
        directory: directory.to_owned(),
        source,
    })
}
