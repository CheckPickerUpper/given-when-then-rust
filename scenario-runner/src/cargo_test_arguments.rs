//! Cargo's test arguments and the options nextest shares with it.

use std::borrow::Cow;

use camino::Utf8PathBuf;
use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::libtest_arguments::{LibtestSelection, parse_libtest_arguments};
use crate::run_refusal::RunRefusal;
use crate::runner_invocation::CargoRunner;
use crate::workspace_manifest::ReplayPaths;

const TEST_NAME: &str = "TESTNAME";
const CONFIG_OPTION: TestOption =
    TestOption::long("config", OptionValue::Required).replay_path(ReplayPath::ConfigFile);
const TARGET_DIR_OPTION: TestOption =
    TestOption::long("target-dir", OptionValue::Required).replay_path(ReplayPath::TargetDirectory);
pub(crate) const MANIFEST_PATH_OPTION: TestOption =
    TestOption::long("manifest-path", OptionValue::RequiredOnce).replay_path(ReplayPath::Manifest);
const CARGO_MANIFEST_PATH_OPTION: TestOption = MANIFEST_PATH_OPTION.with_short('m');

pub(crate) enum OptionValue {
    Flag,
    Required,
    RequiredOnce,
    Optional,
    HyphenValue,
    OptionalEquals,
}

enum OptionSpelling {
    Long,
    LongAndShort(char),
    Short(char),
}

enum RerunOption {
    Replace,
    Retain,
    Path(ReplayPath),
    NextestBuildTarget,
    CargoBuildTarget,
    CargoPackageSelection,
}

enum ReplayPath {
    Manifest,
    ConfigFile,
    TargetDirectory,
}

/// Explicit manifest and the ordered Cargo config arguments used with it.
pub(crate) struct ManifestOptions {
    pub(crate) path: Utf8PathBuf,
    pub(crate) config_values: Vec<String>,
    pub(crate) target_directories: Vec<String>,
}

pub(crate) struct TestOption {
    id: &'static str,
    spelling: OptionSpelling,
    value: OptionValue,
    rerun: RerunOption,
}

impl TestOption {
    pub(crate) const fn long(id: &'static str, value: OptionValue) -> Self {
        Self {
            id,
            spelling: OptionSpelling::Long,
            value,
            rerun: RerunOption::Replace,
        }
    }

    pub(crate) const fn with_short(self, letter: char) -> Self {
        Self {
            spelling: OptionSpelling::LongAndShort(letter),
            ..self
        }
    }

    pub(crate) const fn id(&self) -> &'static str {
        self.id
    }

    /// Checks whether a word could name the option. The runner's grammar decides what it means.
    pub(crate) fn may_be_supplied(&self, arguments: &[String]) -> bool {
        arguments.iter().any(|argument| {
            let option = argument
                .split_once('=')
                .map_or(argument.as_str(), |(option, _)| option);
            if let Some(long) = option.strip_prefix("--") {
                return match self.spelling {
                    OptionSpelling::Long | OptionSpelling::LongAndShort(_) => long == self.id,
                    OptionSpelling::Short(_) => false,
                };
            }
            match self.spelling {
                OptionSpelling::Long => false,
                OptionSpelling::LongAndShort(letter) | OptionSpelling::Short(letter) => option
                    .strip_prefix('-')
                    .is_some_and(|short| short.contains(letter)),
            }
        })
    }

    pub(crate) const fn retain_for_rerun(self) -> Self {
        Self {
            rerun: RerunOption::Retain,
            ..self
        }
    }

    const fn replay_path(self, path: ReplayPath) -> Self {
        Self {
            rerun: RerunOption::Path(path),
            ..self
        }
    }

    const fn retain_for_nextest(self) -> Self {
        Self {
            rerun: RerunOption::NextestBuildTarget,
            ..self
        }
    }

    const fn selects_cargo_target(self) -> Self {
        Self {
            rerun: RerunOption::CargoBuildTarget,
            ..self
        }
    }

    const fn selects_cargo_packages(self) -> Self {
        Self {
            rerun: RerunOption::CargoPackageSelection,
            ..self
        }
    }

    fn append_target_build_arguments(&self, options: &ArgMatches, arguments: &mut Vec<String>) {
        match self.rerun {
            RerunOption::NextestBuildTarget
            | RerunOption::CargoBuildTarget
            | RerunOption::CargoPackageSelection => {}
            RerunOption::Replace | RerunOption::Retain | RerunOption::Path(_) => {
                self.append_arguments(options, arguments);
            }
        }
    }

    pub(crate) fn clap_argument(&self) -> Arg {
        let argument = Arg::new(self.id);
        let argument = match self.spelling {
            OptionSpelling::Long => argument.long(self.id),
            OptionSpelling::LongAndShort(letter) => argument.long(self.id).short(letter),
            OptionSpelling::Short(letter) => argument.short(letter),
        };
        match self.value {
            OptionValue::Flag => argument.action(ArgAction::Count),
            OptionValue::Required => argument.action(ArgAction::Append),
            OptionValue::RequiredOnce => argument.action(ArgAction::Set),
            OptionValue::Optional => argument.action(ArgAction::Append).num_args(0..=1),
            OptionValue::HyphenValue => {
                argument.action(ArgAction::Append).allow_hyphen_values(true)
            }
            OptionValue::OptionalEquals => argument
                .action(ArgAction::Append)
                .num_args(0..=1)
                .require_equals(true),
        }
    }

    pub(crate) fn append_rerun_arguments(
        &self,
        runner: CargoRunner,
        options: &ArgMatches,
        replay: &ReplayPaths<'_>,
        arguments: &mut Vec<String>,
    ) {
        match (runner, &self.rerun) {
            (
                CargoRunner::Test | CargoRunner::Nextest,
                RerunOption::Replace | RerunOption::CargoBuildTarget,
            )
            | (CargoRunner::Test, RerunOption::NextestBuildTarget) => return,
            (
                CargoRunner::Test | CargoRunner::Nextest,
                RerunOption::Retain | RerunOption::CargoPackageSelection | RerunOption::Path(_),
            )
            | (CargoRunner::Nextest, RerunOption::NextestBuildTarget) => {}
        }
        self.append_arguments_with_replay(options, replay, arguments);
    }

    fn argument_word(&self) -> String {
        match self.spelling {
            OptionSpelling::Long | OptionSpelling::LongAndShort(_) => format!("--{}", self.id),
            OptionSpelling::Short(letter) => format!("-{letter}"),
        }
    }

    fn argument_with_value(&self, word: &str, value: &str) -> String {
        let separator = match self.spelling {
            OptionSpelling::Long | OptionSpelling::LongAndShort(_) => "=",
            OptionSpelling::Short(_) => "",
        };
        format!("{word}{separator}{value}")
    }

    pub(crate) fn append_arguments(&self, options: &ArgMatches, arguments: &mut Vec<String>) {
        self.append_arguments_with_replay(options, &ReplayPaths::Original, arguments);
    }

    fn append_arguments_with_replay(
        &self,
        options: &ArgMatches,
        replay: &ReplayPaths<'_>,
        arguments: &mut Vec<String>,
    ) {
        let word = self.argument_word();
        match self.value {
            OptionValue::Flag => arguments.extend(std::iter::repeat_n(
                word,
                usize::from(options.get_count(self.id)),
            )),
            OptionValue::Optional
            | OptionValue::Required
            | OptionValue::RequiredOnce
            | OptionValue::HyphenValue
            | OptionValue::OptionalEquals => {
                for (index, mut occurrence) in options
                    .get_occurrences::<String>(self.id)
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    match occurrence.next() {
                        Some(value) => {
                            arguments.push(self.argument_with_value(
                                &word,
                                &self.replay_value(value, index, replay),
                            ));
                        }
                        None => arguments.push(word.clone()),
                    }
                }
            }
        }
    }

    fn replay_value<'value>(
        &self,
        value: &'value str,
        index: usize,
        replay: &'value ReplayPaths<'_>,
    ) -> Cow<'value, str> {
        match (&self.rerun, replay) {
            (RerunOption::Path(ReplayPath::Manifest), ReplayPaths::Workspace(workspace)) => {
                Cow::Borrowed(workspace.manifest_path)
            }
            (RerunOption::Path(ReplayPath::TargetDirectory), ReplayPaths::Workspace(workspace)) => {
                workspace.target_directory(index, value)
            }
            (RerunOption::Path(ReplayPath::ConfigFile), ReplayPaths::Workspace(workspace)) => {
                Cow::Borrowed(workspace.config_argument(index, value))
            }
            (
                RerunOption::Replace
                | RerunOption::Retain
                | RerunOption::NextestBuildTarget
                | RerunOption::CargoBuildTarget
                | RerunOption::CargoPackageSelection,
                ReplayPaths::Original | ReplayPaths::Workspace(_),
            )
            | (RerunOption::Path(_), ReplayPaths::Original) => Cow::Borrowed(value),
        }
    }
}

/// Options with the same shape in the Cargo and nextest test commands.
pub(crate) const SHARED_RUNNER_OPTIONS: &[TestOption] = &[
    TestOption::long("all", OptionValue::Flag).selects_cargo_packages(),
    TestOption::long("all-targets", OptionValue::Flag).retain_for_nextest(),
    TestOption::long("benches", OptionValue::Flag).retain_for_nextest(),
    TestOption::long("bins", OptionValue::Flag).retain_for_nextest(),
    TestOption::long("color", OptionValue::Required),
    TestOption::long("examples", OptionValue::Flag).retain_for_nextest(),
    TestOption::long("exclude", OptionValue::Required).selects_cargo_packages(),
    TestOption::long("future-incompat-report", OptionValue::Flag),
    TestOption::long("lib", OptionValue::Flag).retain_for_nextest(),
    TestOption::long("tests", OptionValue::Flag).retain_for_nextest(),
    TestOption::long("unit-graph", OptionValue::Flag),
    TestOption::long("verbose", OptionValue::Flag).with_short('v'),
    TestOption::long("workspace", OptionValue::Flag).selects_cargo_packages(),
    TestOption::long("all-features", OptionValue::Flag).retain_for_rerun(),
    CONFIG_OPTION,
    TestOption::long("features", OptionValue::Required)
        .with_short('F')
        .retain_for_rerun(),
    TestOption::long("frozen", OptionValue::Flag).retain_for_rerun(),
    TestOption::long("ignore-rust-version", OptionValue::Flag).retain_for_rerun(),
    TestOption::long("locked", OptionValue::Flag).retain_for_rerun(),
    TestOption::long("no-default-features", OptionValue::Flag).retain_for_rerun(),
    TestOption::long("offline", OptionValue::Flag).retain_for_rerun(),
    TestOption::long("release", OptionValue::Flag)
        .with_short('r')
        .retain_for_rerun(),
    TARGET_DIR_OPTION,
    TestOption {
        id: "unstable-features",
        spelling: OptionSpelling::Short('Z'),
        value: OptionValue::Required,
        rerun: RerunOption::Retain,
    },
];

// Cargo options used to identify the workspace, interpret native selection, and retain
// build settings for reruns.
const CARGO_TEST_OPTIONS: &[TestOption] = &[
    TestOption::long("bench", OptionValue::Optional).selects_cargo_target(),
    TestOption::long("bin", OptionValue::Optional).selects_cargo_target(),
    TestOption::long("doc", OptionValue::Flag).selects_cargo_target(),
    TestOption::long("example", OptionValue::Optional).selects_cargo_target(),
    TestOption::long("jobs", OptionValue::HyphenValue)
        .with_short('j')
        .retain_for_rerun(),
    CARGO_MANIFEST_PATH_OPTION,
    TestOption::long("message-format", OptionValue::Required),
    TestOption::long("no-fail-fast", OptionValue::Flag),
    TestOption::long("no-run", OptionValue::Flag),
    TestOption::long("package", OptionValue::Optional)
        .with_short('p')
        .selects_cargo_packages(),
    TestOption::long("profile", OptionValue::Required).retain_for_rerun(),
    TestOption::long("quiet", OptionValue::Flag).with_short('q'),
    TestOption::long("target", OptionValue::Optional).retain_for_rerun(),
    TestOption::long("test", OptionValue::Optional).selects_cargo_target(),
    TestOption::long("timings", OptionValue::Flag),
];

struct CargoTestArguments {
    options: ArgMatches,
}

fn parse_cargo_test_arguments(arguments: &[String]) -> Result<CargoTestArguments, RunRefusal> {
    let options = Command::new("cargo test")
        .no_binary_name(true)
        .arg(Arg::new(TEST_NAME))
        .args(cargo_options().map(TestOption::clap_argument))
        .try_get_matches_from(arguments)
        .map_err(|source| RunRefusal::CargoTestArguments {
            arguments: arguments.to_vec(),
            source,
        })?;
    Ok(CargoTestArguments { options })
}

fn cargo_options() -> impl Iterator<Item = &'static TestOption> {
    SHARED_RUNNER_OPTIONS.iter().chain(CARGO_TEST_OPTIONS)
}

/// The manifest selected by Cargo's build options, or the working directory's manifest.
pub(crate) fn cargo_manifest_options(
    arguments: &[String],
) -> Result<Option<ManifestOptions>, RunRefusal> {
    if !CARGO_MANIFEST_PATH_OPTION.may_be_supplied(arguments) {
        return Ok(None);
    }
    let cargo = parse_cargo_test_arguments(arguments)?;
    Ok(manifest_options(&cargo.options))
}

pub(crate) fn manifest_options(options: &ArgMatches) -> Option<ManifestOptions> {
    options
        .get_one::<String>(CARGO_MANIFEST_PATH_OPTION.id())
        .map(|path| ManifestOptions {
            path: Utf8PathBuf::from(path),
            config_values: options
                .get_many::<String>(CONFIG_OPTION.id())
                .into_iter()
                .flatten()
                .cloned()
                .collect(),
            target_directories: options
                .get_many::<String>(TARGET_DIR_OPTION.id())
                .into_iter()
                .flatten()
                .cloned()
                .collect(),
        })
}

pub(crate) fn retained_cargo_arguments(
    arguments: &[String],
    replay: &ReplayPaths<'_>,
) -> Result<Vec<String>, RunRefusal> {
    let cargo = parse_cargo_test_arguments(arguments)?;
    let mut retained = Vec::new();
    for option in cargo_options() {
        option.append_rerun_arguments(CargoRunner::Test, &cargo.options, replay, &mut retained);
    }
    Ok(retained)
}

/// Keeps Cargo's options after TESTNAME has been applied by the original native listing.
pub(crate) fn cargo_arguments_without_test_name(
    arguments: &[String],
    scope: CargoBuildScope<'_>,
) -> Result<Vec<String>, RunRefusal> {
    let cargo = parse_cargo_test_arguments(arguments)?;
    if cargo.options.get_count("no-run") > 0 {
        return Err(RunRefusal::ScenarioFilterNoRun {
            arguments: arguments.to_vec(),
        });
    }
    let mut retained = Vec::new();
    match scope {
        CargoBuildScope::Original => {
            for option in cargo_options() {
                option.append_arguments(&cargo.options, &mut retained);
            }
        }
        CargoBuildScope::Target { package, arguments } => {
            for option in cargo_options() {
                option.append_target_build_arguments(&cargo.options, &mut retained);
            }
            retained.extend(["--package".to_owned(), package.to_owned()]);
            retained.extend(arguments);
        }
    }
    Ok(retained)
}

pub(crate) enum CargoBuildScope<'target> {
    Original,
    Target {
        package: &'target str,
        arguments: Vec<String>,
    },
}

impl CargoTestArguments {
    /// Cargo passes TESTNAME to libtest ahead of the arguments after `--`.
    fn into_native_arguments(mut self, test_binary_arguments: &[String]) -> Vec<String> {
        self.options
            .remove_one::<String>(TEST_NAME)
            .into_iter()
            .chain(test_binary_arguments.iter().cloned())
            .collect()
    }
}

/// Projects Cargo's accepted arguments onto the native harness it will call.
pub(crate) fn cargo_test_selection(
    cargo_arguments: &[String],
    test_binary_arguments: &[String],
) -> Result<LibtestSelection, RunRefusal> {
    let cargo = parse_cargo_test_arguments(cargo_arguments)?;
    parse_libtest_arguments(&cargo.into_native_arguments(test_binary_arguments))
}
