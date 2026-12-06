//! Project settings for the report title, when the page opens, and which cases count as slow.

use std::io::ErrorKind;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then_report::ReportSettings;
use jiff::SignedDuration;
use serde::Deserialize;
use thiserror::Error;

use crate::run_refusal::RunRefusal;

const SETTINGS_FILE: &str = "given-when-then.toml";

/// The settings of one run: what the report keeps, and when the runner opens the page.
#[derive(Debug)]
pub(crate) struct RunSettings {
    pub(crate) report: ReportSettings,
    pub(crate) open: OpenReport,
    pub(crate) retries: u32,
}

/// When the runner opens `report.html` after writing it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum OpenReport {
    Always,
    OnFailure,
    Never,
}

/// The file as written; every key is optional.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SettingsFile {
    title: String,
    open: OpenReport,
    slow: SlowThreshold,
    retries: u32,
}

impl Default for SettingsFile {
    fn default() -> Self {
        Self {
            title: ReportSettings::DEFAULT_TITLE.to_owned(),
            open: OpenReport::Never,
            retries: 0,
            slow: SlowThreshold {
                duration: ReportSettings::DEFAULT_SLOW_AFTER,
            },
        }
    }
}

/// A duration longer than zero, read from jiff's friendly format such as `"2s"` or `"500ms"`.
#[derive(Deserialize)]
#[serde(try_from = "String")]
struct SlowThreshold {
    duration: Duration,
}

/// Why the `slow` value is not a threshold.
#[derive(Debug, Error)]
enum SlowThresholdRefusal {
    #[error("slow = {text:?} is not a duration such as \"2s\" or \"500ms\": {source}")]
    NotADuration {
        text: String,
        #[source]
        source: jiff::Error,
    },
    #[error("slow = {text:?} is not longer than zero")]
    NotPositive { text: String },
}

impl TryFrom<String> for SlowThreshold {
    type Error = SlowThresholdRefusal;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let duration = match text.parse::<SignedDuration>() {
            Ok(duration) => duration,
            Err(source) => return Err(SlowThresholdRefusal::NotADuration { text, source }),
        };
        if !duration.is_positive() {
            return Err(SlowThresholdRefusal::NotPositive { text });
        }
        Ok(Self {
            duration: duration.unsigned_abs(),
        })
    }
}

/// Reads the settings file of the workspace; a workspace without one gets every default.
pub(crate) fn read_run_settings(workspace_root: &Utf8Path) -> Result<RunSettings, RunRefusal> {
    let file: SettingsFile = match find_settings_file(workspace_root)? {
        Some(path) => {
            let text =
                std::fs::read_to_string(&path).map_err(|source| RunRefusal::ReadSettings {
                    path: path.clone(),
                    source,
                })?;
            toml::from_str(&text).map_err(|source| RunRefusal::Settings { path, source })?
        }
        None => SettingsFile::default(),
    };
    Ok(RunSettings {
        report: ReportSettings {
            title: file.title,
            slow_after: file.slow.duration,
        },
        open: file.open,
        retries: file.retries,
    })
}

fn find_settings_file(workspace_root: &Utf8Path) -> Result<Option<Utf8PathBuf>, RunRefusal> {
    let root = workspace_root.join(SETTINGS_FILE);
    let config = workspace_root.join(".config").join(SETTINGS_FILE);
    let root_exists = settings_file_exists(&root)?;
    let config_exists = match settings_file_exists(&config) {
        Err(RunRefusal::ReadSettings { source, .. })
            if source.kind() == ErrorKind::NotADirectory =>
        {
            false
        }
        found => found?,
    };
    match (root_exists, config_exists) {
        (true, true) => Err(RunRefusal::MultipleSettingsFiles { root, config }),
        (true, false) => Ok(Some(root)),
        (false, true) => Ok(Some(config)),
        (false, false) => Ok(None),
    }
}

fn settings_file_exists(path: &Utf8Path) -> Result<bool, RunRefusal> {
    path.as_std_path()
        .try_exists()
        .map_err(|source| RunRefusal::ReadSettings {
            path: path.to_owned(),
            source,
        })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use camino::Utf8Path;
    use tempfile::TempDir;

    use super::{OpenReport, read_run_settings};
    use crate::run_refusal::RunRefusal;

    /// A workspace root whose `given-when-then.toml` holds `settings`, or that has no settings
    /// file when `settings` is `None`.
    fn workspace(settings: Option<&str>) -> TempDir {
        let scratch =
            std::env::var_os("TEST_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
        let root = tempfile::tempdir_in(scratch).expect("The workspace has a directory");
        if let Some(settings) = settings {
            std::fs::write(root.path().join("given-when-then.toml"), settings)
                .expect("The settings file is saved");
        }
        root
    }

    fn root(workspace: &TempDir) -> &Utf8Path {
        Utf8Path::from_path(workspace.path()).expect("A UTF-8 scratch path")
    }

    #[test]
    fn a_workspace_without_a_settings_file_gets_every_default() {
        let workspace = workspace(None);

        let settings = read_run_settings(root(&workspace)).expect("No file means the defaults");

        assert_eq!(settings.report.title, "Scenario report");
        assert_eq!(settings.report.slow_after, Duration::from_secs(5));
        assert_eq!(settings.open, OpenReport::Never);
    }

    #[test]
    fn a_settings_file_sets_the_title_when_to_open_and_the_slow_threshold() {
        let workspace = workspace(Some(
            "title = \"Checkout acceptance\"\nopen = \"on-failure\"\nslow = \"500ms\"\n",
        ));

        let settings = read_run_settings(root(&workspace)).expect("Every key is known");

        assert_eq!(settings.report.title, "Checkout acceptance");
        assert_eq!(settings.report.slow_after, Duration::from_millis(500));
        assert_eq!(settings.open, OpenReport::OnFailure);
    }

    #[test]
    fn an_unknown_key_is_refused_naming_the_file_and_the_key() {
        let workspace = workspace(Some("title = \"Checkout\"\ncolour = \"blue\"\n"));

        let refusal = read_run_settings(root(&workspace)).expect_err("An unknown key is refused");

        let RunRefusal::Settings { path, source } = &refusal else {
            panic!("A settings refusal: {refusal:?}");
        };
        assert_eq!(path, &root(&workspace).join("given-when-then.toml"));
        let message = source.to_string();
        assert!(message.contains("unknown field `colour`"), "{message}");
        assert!(message.contains("line 2"), "{message}");
    }

    #[test]
    fn a_slow_threshold_of_zero_or_one_that_is_not_a_duration_is_refused_naming_the_value() {
        for (slow, reason) in [
            ("0s", "not longer than zero"),
            ("-2s", "not longer than zero"),
            ("quickly", "not a duration"),
        ] {
            let workspace = workspace(Some(&format!("slow = {slow:?}\n")));

            let refusal = read_run_settings(root(&workspace)).expect_err("A bad slow is refused");

            let RunRefusal::Settings { source, .. } = &refusal else {
                panic!("A settings refusal: {refusal:?}");
            };
            let message = source.to_string();
            assert!(message.contains(&format!("slow = {slow:?}")), "{message}");
            assert!(message.contains(reason), "{message}");
        }
    }
}
