use std::io::{self, ErrorKind};
use std::num::NonZeroU64;

use camino::{Utf8Path, Utf8PathBuf};
use jiff::SignedDuration;
use serde::{Deserialize, Serialize};
use thiserror::Error;

const SETTINGS_FILE: &str = "given-when-then.toml";
const DEFAULT_TITLE: &str = "Scenario report";
const DEFAULT_SLOW_MS: NonZeroU64 = NonZeroU64::MIN.saturating_add(4_999);

#[derive(
    Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, strum::Display, strum::IntoStaticStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ProjectSettings {
    #[serde(flatten)]
    pub(crate) report: ResolvedSettings,
    pub(crate) retries: u32,
}

fn default_resolved_settings() -> ResolvedSettings {
    ResolvedSettings {
        title: DEFAULT_TITLE.to_owned(),
        open: OpenBehavior::Never,
        slow_ms: DEFAULT_SLOW_MS,
    }
}

#[must_use]
pub(crate) fn format_settings_plain(settings: &ProjectSettings) -> String {
    format!(
        "title: {}\nopen: {}\nslow_ms: {}\nretries: {}",
        settings.report.title, settings.report.open, settings.report.slow_ms, settings.retries,
    )
}

#[derive(Debug, Error)]
pub(crate) enum SettingsRefusal {
    #[error("Cannot inspect project directory {directory}: {source}")]
    ProjectDirectory {
        directory: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Project path {directory} is not a directory")]
    NotADirectory { directory: Utf8PathBuf },
    #[error("Cannot read settings file {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Invalid settings in {path}: {source}")]
    Decode {
        path: Utf8PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error(
        "Found two settings files: {root} and {config}. Keep only one given-when-then.toml file."
    )]
    MultipleFiles {
        root: Utf8PathBuf,
        config: Utf8PathBuf,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSettingsFile {
    title: Option<String>,
    open: Option<OpenBehavior>,
    slow: Option<SlowThreshold>,
    #[serde(default)]
    retries: u32,
}

#[derive(Deserialize)]
#[serde(try_from = "String")]
struct SlowThreshold {
    milliseconds: NonZeroU64,
}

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
    #[error("slow = {text:?} must be at least 1ms")]
    SubMillisecond { text: String },
    #[error("slow = {text:?} is too large to express in milliseconds")]
    TooLarge { text: String },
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
        let millis = duration.unsigned_abs().as_millis();
        let Ok(raw_milliseconds) = u64::try_from(millis) else {
            return Err(SlowThresholdRefusal::TooLarge { text });
        };
        let Some(milliseconds) = NonZeroU64::new(raw_milliseconds) else {
            return Err(SlowThresholdRefusal::SubMillisecond { text });
        };
        Ok(Self { milliseconds })
    }
}

pub(crate) fn read_project_settings(
    project_directory: &Utf8Path,
) -> Result<ProjectSettings, SettingsRefusal> {
    let metadata = std::fs::metadata(project_directory).map_err(|source| {
        SettingsRefusal::ProjectDirectory {
            directory: project_directory.to_owned(),
            source,
        }
    })?;
    if !metadata.is_dir() {
        return Err(SettingsRefusal::NotADirectory {
            directory: project_directory.to_owned(),
        });
    }
    let Some(path) = find_settings_file(project_directory)? else {
        return Ok(ProjectSettings {
            report: default_resolved_settings(),
            retries: 0,
        });
    };
    let text = std::fs::read_to_string(&path).map_err(|source| SettingsRefusal::Read {
        path: path.clone(),
        source,
    })?;
    let raw: RawSettingsFile =
        toml::from_str(&text).map_err(|source| SettingsRefusal::Decode { path, source })?;
    let title = match raw.title {
        Some(title) => title,
        None => DEFAULT_TITLE.to_owned(),
    };
    let open = match raw.open {
        Some(open) => open,
        None => OpenBehavior::Never,
    };
    let slow_ms = match raw.slow {
        Some(threshold) => threshold.milliseconds,
        None => DEFAULT_SLOW_MS,
    };
    let retries = raw.retries;
    Ok(ProjectSettings {
        report: ResolvedSettings {
            title,
            open,
            slow_ms,
        },
        retries,
    })
}

fn find_settings_file(
    project_directory: &Utf8Path,
) -> Result<Option<Utf8PathBuf>, SettingsRefusal> {
    let root = project_directory.join(SETTINGS_FILE);
    let config = project_directory.join(".config").join(SETTINGS_FILE);
    let root_exists = settings_file_exists(&root)?;
    let config_exists = match config.as_std_path().try_exists() {
        Ok(exists) => exists,
        Err(source) if source.kind() == ErrorKind::NotADirectory => false,
        Err(source) => {
            return Err(SettingsRefusal::Read {
                path: config,
                source,
            });
        }
    };
    match (root_exists, config_exists) {
        (true, true) => Err(SettingsRefusal::MultipleFiles { root, config }),
        (true, false) => Ok(Some(root)),
        (false, true) => Ok(Some(config)),
        (false, false) => Ok(None),
    }
}

fn settings_file_exists(path: &Utf8Path) -> Result<bool, SettingsRefusal> {
    path.as_std_path()
        .try_exists()
        .map_err(|source| SettingsRefusal::Read {
            path: path.to_owned(),
            source,
        })
}
