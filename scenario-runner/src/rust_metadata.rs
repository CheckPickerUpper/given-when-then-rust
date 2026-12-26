use camino::Utf8PathBuf;
use nextest_metadata::RustBinaryId;
use serde::{Deserialize, Serialize};

use crate::provenance_wire::{ObservedIoError, RunnerExit};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CargoRunner {
    Test,
    Nextest,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CargoRunnerSpec {
    pub(crate) name: &'static str,
    pub(crate) subcommand: &'static [&'static str],
}

#[must_use]
pub(crate) const fn cargo_runner_spec(runner: CargoRunner) -> CargoRunnerSpec {
    match runner {
        CargoRunner::Test => CargoRunnerSpec {
            name: "cargo test",
            subcommand: &["test"],
        },
        CargoRunner::Nextest => CargoRunnerSpec {
            name: "cargo nextest",
            subcommand: &["nextest", "run"],
        },
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct RustRunMetadata {
    pub(crate) runner_kind: CargoRunner,
    #[serde(
        default = "not_recorded_manifest",
        skip_serializing_if = "is_not_recorded_manifest"
    )]
    pub(crate) manifest: ManifestReplay,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cargo_targets: Option<CargoTargetExecutions>,
}

fn not_recorded_manifest() -> ManifestReplay {
    ManifestReplay::NotRecorded
}

fn is_not_recorded_manifest(manifest: &ManifestReplay) -> bool {
    match manifest {
        ManifestReplay::NotRecorded => true,
        ManifestReplay::Explicit(_) => false,
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ManifestReplay {
    NotRecorded,
    Explicit(Box<ExplicitManifestReplay>),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ExplicitManifestReplay {
    pub(crate) launch_directory: Utf8PathBuf,
    pub(crate) workspace_root: Utf8PathBuf,
    pub(crate) manifest_path: BuildPathReplay,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) config_files: Vec<ConfigFileReplay>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) target_directories: Vec<BuildPathReplay>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct ConfigFileReplay {
    pub(crate) index: usize,
    pub(crate) path: BuildPathReplay,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum BuildPathReplay {
    WorkspaceRelative { path: Utf8PathBuf },
    LaunchAnchored { path: Utf8PathBuf },
}

#[must_use]
pub(crate) fn build_path_argument(path: &BuildPathReplay) -> &str {
    match path {
        BuildPathReplay::WorkspaceRelative { path } | BuildPathReplay::LaunchAnchored { path } => {
            path.as_str()
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct CargoTargetExecutions {
    pub(crate) targets: Vec<CargoTargetExecution>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct CargoTargetExecution {
    pub(crate) binary: RustBinaryId,
    pub(crate) arguments: Vec<String>,
    pub(crate) outcome: CargoTargetOutcome,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum CargoTargetOutcome {
    Exited { exit: RunnerExit },
    CouldNotStart { source: ObservedIoError },
}

#[must_use]
pub(crate) fn saved_rerun_arguments<'run>(
    saved_arguments: &'run [String],
    metadata: &'run RustRunMetadata,
    binary: &RustBinaryId,
) -> &'run [String] {
    let Some(executions) = &metadata.cargo_targets else {
        return saved_arguments;
    };
    match executions
        .targets
        .iter()
        .find(|target| target.binary == *binary)
    {
        Some(target) => target.arguments.as_slice(),
        None => saved_arguments,
    }
}
