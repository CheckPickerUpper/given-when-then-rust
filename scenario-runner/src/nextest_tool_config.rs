//! The nextest tool config that points the run's JUnit report into its run directory.

use camino::Utf8Path;
use serde::Serialize;

use crate::run_directory::RunDirectory;
use crate::run_refusal::RunRefusal;

/// The tool name nextest shows for settings that come from this config.
const TOOL: &str = "given-when-then";

#[derive(Serialize)]
struct ToolConfig<'run> {
    profile: Profiles<'run>,
}

#[derive(Serialize)]
struct Profiles<'run> {
    default: Profile<'run>,
}

#[derive(Serialize)]
struct Profile<'run> {
    junit: Junit<'run>,
}

#[derive(Serialize)]
struct Junit<'run> {
    path: &'run str,
}

/// Writes the tool config that sends the default profile's JUnit report to the run's
/// `junit.xml`. A JUnit path the repository's own nextest config sets takes its place.
pub(crate) fn write_nextest_tool_config(run: &RunDirectory) -> Result<(), RunRefusal> {
    let path = &run.nextest_tool_config;
    let config = toml::to_string(&ToolConfig {
        profile: Profiles {
            default: Profile {
                junit: Junit {
                    path: run.junit.as_str(),
                },
            },
        },
    })
    .map_err(|source| RunRefusal::EncodeToolConfig {
        path: path.clone(),
        source,
    })?;
    std::fs::write(path, config).map_err(|source| RunRefusal::WriteToolConfig {
        path: path.clone(),
        source,
    })
}

/// The arguments that make a nextest command read the config at `path`.
pub(crate) fn tool_config_arguments(path: &Utf8Path) -> [String; 2] {
    ["--tool-config-file".to_owned(), format!("{TOOL}:{path}")]
}
