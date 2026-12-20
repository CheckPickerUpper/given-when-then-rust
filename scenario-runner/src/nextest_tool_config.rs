use camino::Utf8Path;

use crate::run_directory::RunDirectory;
use crate::run_refusal::RunRefusal;

const TOOL: &str = "given-when-then";

pub(crate) fn write_nextest_tool_config(run: &RunDirectory) -> Result<(), RunRefusal> {
    let path = &run.nextest_tool_config;
    let encoded_junit = serde_json::to_string(run.junit.as_str()).map_err(|source| {
        RunRefusal::EncodeToolConfig {
            path: path.clone(),
            source,
        }
    })?;
    let toml_junit = encoded_junit.replace('\u{7f}', "\\u007F");
    let config = format!("[profile.default.junit]\npath = {toml_junit}\n");
    std::fs::write(path, config).map_err(|source| RunRefusal::WriteToolConfig {
        path: path.clone(),
        source,
    })
}

pub(crate) fn tool_config_arguments(path: &Utf8Path) -> [String; 2] {
    ["--tool-config-file".to_owned(), format!("{TOOL}:{path}")]
}
