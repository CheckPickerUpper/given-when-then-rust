//! Records the directory context of an explicit Cargo manifest for saved reruns.

use std::borrow::Cow;
use std::io::ErrorKind;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then_report::{
    BuildPathReplay, ConfigFileReplay, ExplicitManifestReplay, ManifestReplay,
};

use crate::cargo_test_arguments::ManifestOptions;
use crate::run_refusal::RunRefusal;

pub(crate) enum ReplayPaths<'run> {
    Original,
    Workspace(ReplayWorkspace<'run>),
}

pub(crate) struct ReplayWorkspace<'run> {
    pub(crate) manifest_path: &'run str,
    launch_directory: &'run Utf8Path,
    config_files: &'run [ConfigFileReplay],
    target_directories: &'run [BuildPathReplay],
}

impl ReplayWorkspace<'_> {
    /// Replays a recorded config file or passes an inline value through unchanged.
    pub(crate) fn config_argument<'value>(
        &'value self,
        index: usize,
        value: &'value str,
    ) -> &'value str {
        self.config_files
            .iter()
            .find(|file| file.index == index)
            .map_or(value, |file| file.path.argument())
    }

    /// Uses recorded target directory evidence, or anchors the original value for older reports.
    pub(crate) fn target_directory(&self, index: usize, value: &str) -> Cow<'_, str> {
        match self.target_directories.get(index) {
            Some(path) => Cow::Borrowed(path.argument()),
            None => Cow::Owned(self.launch_directory.join(value).into_string()),
        }
    }
}

pub(crate) fn record_manifest(
    options: Option<&ManifestOptions>,
    workspace_root: &Utf8Path,
) -> Result<ManifestReplay, RunRefusal> {
    let Some(options) = options else {
        return Ok(ManifestReplay::NotRecorded);
    };
    let launch_directory = launch_directory()?;
    let workspace_root = resolved_path(workspace_root)?;
    let manifest_path = record_file_path(launch_directory.join(&options.path), &workspace_root);
    let config_files =
        record_config_files(&options.config_values, &launch_directory, &workspace_root)?;
    let target_directories = options
        .target_directories
        .iter()
        .map(|directory| {
            let anchored = launch_directory.join(directory);
            let resolved = resolve_target_directory(&anchored);
            record_build_path(anchored, resolved.as_deref(), &workspace_root)
        })
        .collect();
    Ok(ManifestReplay::Explicit(Box::new(ExplicitManifestReplay {
        launch_directory,
        workspace_root,
        manifest_path,
        config_files,
        target_directories,
    })))
}

pub(crate) fn rerun_paths(selection: &ManifestReplay) -> Result<ReplayPaths<'_>, RunRefusal> {
    match selection {
        ManifestReplay::NotRecorded => Ok(ReplayPaths::Original),
        ManifestReplay::Explicit(evidence) => {
            if launch_directory()? == evidence.launch_directory {
                return Ok(ReplayPaths::Original);
            }
            Ok(ReplayPaths::Workspace(ReplayWorkspace {
                manifest_path: evidence.manifest_path.argument(),
                launch_directory: &evidence.launch_directory,
                config_files: &evidence.config_files,
                target_directories: &evidence.target_directories,
            }))
        }
    }
}

fn record_config_files(
    config_values: &[String],
    launch_directory: &Utf8Path,
    workspace_root: &Utf8Path,
) -> Result<Vec<ConfigFileReplay>, RunRefusal> {
    let mut files = Vec::new();
    for (index, value) in config_values.iter().enumerate() {
        let anchored = launch_directory.join(value);
        // Cargo treats an existing path as a config file even if its name contains '='.
        if value.contains('=')
            && !anchored
                .try_exists()
                .map_err(|source| RunRefusal::CargoConfigPath {
                    path: anchored.clone(),
                    source,
                })?
        {
            continue;
        }
        let path = record_file_path(anchored, workspace_root);
        files.push(ConfigFileReplay { index, path });
    }
    Ok(files)
}

fn record_file_path(anchored: Utf8PathBuf, workspace_root: &Utf8Path) -> BuildPathReplay {
    let Some((parent, file_name)) = anchored.parent().zip(anchored.file_name()) else {
        return BuildPathReplay::LaunchAnchored { path: anchored };
    };
    match parent.canonicalize_utf8() {
        Ok(parent) => {
            let resolved = parent.join(file_name);
            record_build_path(anchored, Some(&resolved), workspace_root)
        }
        Err(_) => BuildPathReplay::LaunchAnchored { path: anchored },
    }
}

fn resolve_target_directory(path: &Utf8Path) -> Option<Utf8PathBuf> {
    match path.canonicalize_utf8() {
        Ok(resolved) => Some(resolved),
        Err(source) if source.kind() == ErrorKind::NotFound => {
            // A dangling symlink exists even when canonicalization cannot find its destination.
            match path.symlink_metadata() {
                Err(source) if source.kind() == ErrorKind::NotFound => {
                    let (parent, component) = path.parent().zip(path.file_name())?;
                    resolve_target_directory(parent).map(|directory| directory.join(component))
                }
                Ok(_) | Err(_) => None,
            }
        }
        Err(_) => None,
    }
}

fn record_build_path(
    anchored: Utf8PathBuf,
    resolved: Option<&Utf8Path>,
    workspace_root: &Utf8Path,
) -> BuildPathReplay {
    let Some(resolved) = resolved else {
        return BuildPathReplay::LaunchAnchored { path: anchored };
    };
    match resolved.strip_prefix(workspace_root) {
        Ok(path) if path.as_str().is_empty() => BuildPathReplay::WorkspaceRelative {
            path: Utf8PathBuf::from("."),
        },
        Ok(path) => BuildPathReplay::WorkspaceRelative {
            path: path.to_owned(),
        },
        Err(_) => BuildPathReplay::LaunchAnchored { path: anchored },
    }
}

fn launch_directory() -> Result<Utf8PathBuf, RunRefusal> {
    camino::absolute_utf8(".").map_err(RunRefusal::LaunchDirectory)
}

fn resolved_path(path: &Utf8Path) -> Result<Utf8PathBuf, RunRefusal> {
    path.canonicalize_utf8()
        .map_err(|source| RunRefusal::WorkspaceManifestPath {
            path: path.to_owned(),
            source,
        })
}
