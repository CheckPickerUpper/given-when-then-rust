//! The accepted nextest list arguments, with the settings a one-case rerun retains.

use clap::{Arg, ArgAction, ArgMatches, Command};
use given_when_then_report::NativeTest;

use crate::cargo_test_arguments::{
    MANIFEST_PATH_OPTION, ManifestOptions, OptionValue, SHARED_RUNNER_OPTIONS, TestOption,
    manifest_options,
};
use crate::libtest_arguments::libtest_arguments_without_test_names;
use crate::run_directory::RunDirectory;
use crate::run_refusal::RunRefusal;
use crate::runner_invocation::{CargoRunner, cargo_arguments, test_binary_arguments};
use crate::workspace_manifest::ReplayPaths;

const ARCHIVE_FILE: &str = "archive-file";
const FILTERSET: &str = "filterset";
const PARTITION: &str = "partition";

const NEXTEST_OPTIONS: &[TestOption] = &[
    TestOption::long(ARCHIVE_FILE, OptionValue::Required).retain_for_rerun(),
    TestOption::long("archive-format", OptionValue::Required).retain_for_rerun(),
    TestOption::long("bench", OptionValue::Required).retain_for_rerun(),
    TestOption::long("bin", OptionValue::Required).retain_for_rerun(),
    TestOption::long("binaries-metadata", OptionValue::Required).retain_for_rerun(),
    TestOption::long("build-dir-remap", OptionValue::Required).retain_for_rerun(),
    TestOption::long("build-jobs", OptionValue::HyphenValue).retain_for_rerun(),
    TestOption::long("cargo-message-format", OptionValue::Required),
    TestOption::long("cargo-metadata", OptionValue::Required).retain_for_rerun(),
    TestOption::long("cargo-profile", OptionValue::Required).retain_for_rerun(),
    TestOption::long("cargo-quiet", OptionValue::Flag),
    TestOption::long("cargo-verbose", OptionValue::Flag),
    TestOption::long("config-file", OptionValue::Required).retain_for_rerun(),
    TestOption::long("example", OptionValue::Required).retain_for_rerun(),
    TestOption::long("extract-overwrite", OptionValue::Flag),
    TestOption::long("extract-to", OptionValue::Required),
    TestOption::long(FILTERSET, OptionValue::Required).with_short('E'),
    TestOption::long("ignore-default-filter", OptionValue::Flag),
    TestOption::long("list-type", OptionValue::Required),
    MANIFEST_PATH_OPTION,
    TestOption::long("message-format", OptionValue::Required).with_short('T'),
    TestOption::long("no-pager", OptionValue::Flag),
    TestOption::long("override-version-check", OptionValue::Flag).retain_for_rerun(),
    TestOption::long("package", OptionValue::Required)
        .with_short('p')
        .retain_for_rerun(),
    TestOption::long(PARTITION, OptionValue::Required),
    TestOption::long("persist-extract-tempdir", OptionValue::Flag),
    TestOption::long("platform-filter", OptionValue::Required),
    TestOption::long("profile", OptionValue::Required)
        .with_short('P')
        .retain_for_rerun(),
    TestOption::long("run-ignored", OptionValue::Required),
    TestOption::long("show-progress", OptionValue::Required),
    TestOption::long("target", OptionValue::Required).retain_for_rerun(),
    TestOption::long("target-dir-remap", OptionValue::Required).retain_for_rerun(),
    TestOption::long("test", OptionValue::Required).retain_for_rerun(),
    TestOption::long("timings", OptionValue::OptionalEquals),
    TestOption::long("tool-config-file", OptionValue::Required).retain_for_rerun(),
    TestOption::long("user-config-file", OptionValue::Required).retain_for_rerun(),
    TestOption::long("workspace-remap", OptionValue::Required).retain_for_rerun(),
];

pub(crate) enum ArchiveExtraction {
    Unneeded,
    ExtractInRunDirectory,
}

pub(crate) struct SavedNextestArguments {
    pub(crate) arguments: Vec<String>,
    pub(crate) archive: ArchiveExtraction,
}

/// The manifest selected by nextest's build options, or the working directory's manifest.
pub(crate) fn nextest_manifest_options(
    arguments: &[String],
) -> Result<Option<ManifestOptions>, RunRefusal> {
    if !MANIFEST_PATH_OPTION.may_be_supplied(arguments) {
        return Ok(None);
    }
    let matched = parse_nextest_arguments(arguments).map_err(|source| {
        RunRefusal::NextestManifestArguments {
            arguments: arguments.to_vec(),
            source,
        }
    })?;
    Ok(manifest_options(&matched))
}

pub(crate) fn retained_nextest_arguments(
    arguments: &[String],
    replay: &ReplayPaths<'_>,
) -> Result<SavedNextestArguments, RunRefusal> {
    let matched =
        parse_nextest_arguments(arguments).map_err(|source| RunRefusal::SavedNextestArguments {
            arguments: arguments.to_vec(),
            source,
        })?;
    let mut retained = Vec::new();
    for option in nextest_options() {
        option.append_rerun_arguments(CargoRunner::Nextest, &matched, replay, &mut retained);
    }
    let archive = match matched.get_one::<String>(ARCHIVE_FILE) {
        Some(_) => ArchiveExtraction::ExtractInRunDirectory,
        None => ArchiveExtraction::Unneeded,
    };
    Ok(SavedNextestArguments {
        arguments: retained,
        archive,
    })
}

/// Replaces nextest's test name filters, filtersets, and partition with the exact tests that
/// survived those selectors. A second filterset would be combined with the original ones by `or`.
pub(crate) fn nextest_arguments_for_scenarios<'test>(
    arguments: &[String],
    tests: impl IntoIterator<Item = &'test NativeTest>,
) -> Result<Vec<String>, RunRefusal> {
    let matched = parse_nextest_arguments(cargo_arguments(arguments)).map_err(|source| {
        RunRefusal::NextestScenarioArguments {
            arguments: arguments.to_vec(),
            source,
        }
    })?;
    let mut retained = Vec::new();
    for option in nextest_options() {
        if !matches!(option.id(), FILTERSET | PARTITION) {
            option.append_arguments(&matched, &mut retained);
        }
    }
    append_nextest_exact_tests(&mut retained, tests);
    let trailing = libtest_arguments_without_test_names(test_binary_arguments(arguments))?;
    if !trailing.is_empty() {
        retained.push("--".to_owned());
        retained.extend(trailing);
    }
    Ok(retained)
}

fn parse_nextest_arguments(arguments: &[String]) -> Result<ArgMatches, clap::Error> {
    Command::new("cargo nextest list")
        .no_binary_name(true)
        .arg(Arg::new("FILTERS").action(ArgAction::Append).num_args(0..))
        .args(nextest_options().map(TestOption::clap_argument))
        .mut_arg(FILTERSET, |argument| argument.alias("filter-expr"))
        .try_get_matches_from(arguments)
}

fn nextest_options() -> impl Iterator<Item = &'static TestOption> {
    SHARED_RUNNER_OPTIONS.iter().chain(NEXTEST_OPTIONS)
}

/// Renders one filterset selecting only the given binary and name pairs.
pub(crate) fn append_nextest_exact_tests<'test>(
    arguments: &mut Vec<String>,
    tests: impl IntoIterator<Item = &'test NativeTest>,
) {
    let patterns: Vec<_> = tests
        .into_iter()
        .map(|test| {
            let binary = nextest_exact_literal(test.binary.as_str());
            let name = nextest_exact_literal(&test.name);
            format!("(binary_id(={binary}) & test(={name}))")
        })
        .collect();
    arguments.extend(["-E".to_owned(), patterns.join(" | ")]);
}

fn nextest_exact_literal(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '\\' | ')' | ',') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

pub(crate) fn prepare_archive_extraction(run: &RunDirectory) -> Result<Vec<String>, RunRefusal> {
    let directory = run.root.join("nextest-archive");
    std::fs::create_dir(&directory).map_err(|source| RunRefusal::CreateDirectory {
        directory: directory.clone(),
        source,
    })?;
    // Nextest's temporary extraction ends when the listing process exits. Keep
    // its binaries at the same path for catalog collection, sampling and execution.
    Ok(vec![
        format!("--extract-to={directory}"),
        "--extract-overwrite".to_owned(),
    ])
}
