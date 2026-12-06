//! The libtest argument rules needed to tell which tests the harness will run.

use getopts::{Matches, Options};
use given_when_then_report::{Exclusion, IgnoredTests, LibtestRunKind};

use crate::run_refusal::RunRefusal;

const BENCH: &str = "bench";
const HELP: &str = "help";
const IGNORED: &str = "ignored";
const INCLUDE_IGNORED: &str = "include-ignored";
const LIST: &str = "list";
const TEST: &str = "test";

enum OptionValue {
    Flag,
    One,
    Repeatable,
}

#[derive(Clone, Copy)]
enum SelectionEffect {
    ExecutionOnly,
    Retain,
    Replace,
}

struct LibtestOption {
    short: &'static str,
    long: &'static str,
    value: OptionValue,
    selection: SelectionEffect,
}

impl LibtestOption {
    const fn long(long: &'static str, value: OptionValue) -> Self {
        Self {
            short: "",
            long,
            value,
            selection: SelectionEffect::ExecutionOnly,
        }
    }

    const fn with_short(self, short: &'static str) -> Self {
        Self { short, ..self }
    }

    const fn with_selection(self, selection: SelectionEffect) -> Self {
        Self { selection, ..self }
    }

    fn register(&self, options: &mut Options) {
        match self.value {
            OptionValue::Flag => options.optflag(self.short, self.long, ""),
            OptionValue::One => options.optopt(self.short, self.long, "", ""),
            OptionValue::Repeatable => options.optmulti(self.short, self.long, "", ""),
        };
    }

    fn append_arguments(&self, matches: &Matches, arguments: &mut Vec<(usize, String)>) {
        let (name, flag, separator) = match self.long {
            "" => (self.short, format!("-{}", self.short), ""),
            long => (long, format!("--{long}"), "="),
        };
        match self.value {
            OptionValue::Flag => arguments.extend(
                matches
                    .opt_positions(name)
                    .into_iter()
                    .map(|position| (position, flag.clone())),
            ),
            OptionValue::One | OptionValue::Repeatable => arguments.extend(
                matches
                    .opt_strs_pos(name)
                    .into_iter()
                    .map(|(position, value)| (position, format!("{flag}{separator}{value}"))),
            ),
        }
    }
}

// libtest's getopts grammar from Rust's library/test/src/cli.rs. Keep value-taking
// options even when they do not change selection: their values can look like switches.
const LIBTEST_OPTIONS: &[LibtestOption] = &[
    LibtestOption::long(BENCH, OptionValue::Flag).with_selection(SelectionEffect::Retain),
    LibtestOption::long("color", OptionValue::Repeatable),
    LibtestOption::long("ensure-time", OptionValue::Flag),
    LibtestOption::long("exact", OptionValue::Flag).with_selection(SelectionEffect::Replace),
    LibtestOption::long("exclude-should-panic", OptionValue::Flag)
        .with_selection(SelectionEffect::Retain),
    LibtestOption::long("fail-fast", OptionValue::Flag),
    LibtestOption::long("force-run-in-process", OptionValue::Flag),
    LibtestOption::long("format", OptionValue::One),
    LibtestOption::long(HELP, OptionValue::Flag).with_short("h"),
    LibtestOption::long(IGNORED, OptionValue::Flag).with_selection(SelectionEffect::Retain),
    LibtestOption::long(INCLUDE_IGNORED, OptionValue::Flag).with_selection(SelectionEffect::Retain),
    LibtestOption::long(LIST, OptionValue::Flag),
    LibtestOption::long("logfile", OptionValue::One),
    LibtestOption::long("no-capture", OptionValue::Flag),
    LibtestOption::long("nocapture", OptionValue::Flag),
    LibtestOption::long("quiet", OptionValue::Flag).with_short("q"),
    LibtestOption::long("report-time", OptionValue::Flag),
    LibtestOption::long("show-output", OptionValue::Flag),
    LibtestOption::long("shuffle", OptionValue::Flag),
    LibtestOption::long("shuffle-seed", OptionValue::One),
    LibtestOption::long("skip", OptionValue::Repeatable).with_selection(SelectionEffect::Replace),
    LibtestOption::long(TEST, OptionValue::Flag).with_selection(SelectionEffect::Retain),
    LibtestOption::long("test-threads", OptionValue::Repeatable),
    LibtestOption::long("", OptionValue::One)
        .with_short("Z")
        .with_selection(SelectionEffect::Retain),
];

pub(crate) enum LibtestSelection {
    WithFilters {
        arguments: Vec<String>,
        eligibility_arguments: Vec<String>,
        ignored_tests: IgnoredTests,
        run_kind: LibtestRunKind,
    },
    NoExecution {
        exclusion: Exclusion,
    },
}

pub(crate) fn parse_libtest_arguments(
    arguments: &[String],
) -> Result<LibtestSelection, RunRefusal> {
    let matches = parse_libtest_options(arguments)?;
    if matches.opt_present(HELP) {
        return Ok(LibtestSelection::NoExecution {
            exclusion: Exclusion::HelpOnly,
        });
    }
    if matches.opt_present(LIST) {
        return Ok(LibtestSelection::NoExecution {
            exclusion: Exclusion::ListOnly,
        });
    }
    let ignored_tests = match (
        matches.opt_present(IGNORED),
        matches.opt_present(INCLUDE_IGNORED),
    ) {
        (true, _) => IgnoredTests::Only,
        (false, true) => IgnoredTests::Included,
        (false, false) => IgnoredTests::Skipped,
    };
    let run_kind = match (matches.opt_present(BENCH), matches.opt_present(TEST)) {
        (true, false) => LibtestRunKind::BenchmarksOnly,
        (false, _) | (true, true) => LibtestRunKind::IncludesTests,
    };
    let mut listing_arguments = libtest_options(&matches, |selection| match selection {
        SelectionEffect::Retain | SelectionEffect::Replace => true,
        SelectionEffect::ExecutionOnly => false,
    });
    listing_arguments.push("--".to_owned());
    listing_arguments.extend(matches.free.iter().cloned());
    let eligibility_arguments = libtest_options(&matches, |selection| match selection {
        SelectionEffect::Retain => true,
        SelectionEffect::Replace | SelectionEffect::ExecutionOnly => false,
    });
    Ok(LibtestSelection::WithFilters {
        arguments: listing_arguments,
        eligibility_arguments,
        ignored_tests,
        run_kind,
    })
}

/// Keeps native options that still apply after the original listing has selected its test names.
pub(crate) fn libtest_arguments_without_test_names(
    arguments: &[String],
) -> Result<Vec<String>, RunRefusal> {
    let matches = parse_libtest_options(arguments)?;
    Ok(libtest_options(&matches, |selection| match selection {
        SelectionEffect::Retain | SelectionEffect::ExecutionOnly => true,
        SelectionEffect::Replace => false,
    }))
}

fn parse_libtest_options(arguments: &[String]) -> Result<Matches, RunRefusal> {
    let mut options = Options::new();
    for option in LIBTEST_OPTIONS {
        option.register(&mut options);
    }
    options
        .parse(arguments)
        .map_err(|source| RunRefusal::LibtestArguments {
            arguments: arguments.to_vec(),
            source,
        })
}

fn libtest_options(matches: &Matches, retain: impl Fn(SelectionEffect) -> bool) -> Vec<String> {
    let mut kept = Vec::new();
    for option in LIBTEST_OPTIONS {
        if retain(option.selection) {
            option.append_arguments(matches, &mut kept);
        }
    }
    kept.sort_by_key(|(position, _)| *position);
    kept.into_iter().map(|(_, argument)| argument).collect()
}

/// Selects exact native names, including names beginning with a hyphen.
pub(crate) fn append_libtest_exact_names<'name>(
    arguments: &mut Vec<String>,
    names: impl IntoIterator<Item = &'name str>,
) {
    arguments.extend(["--exact".to_owned(), "--".to_owned()]);
    arguments.extend(names.into_iter().map(str::to_owned));
}
