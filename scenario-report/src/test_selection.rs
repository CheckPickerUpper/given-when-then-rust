//! Which tests of each native test binary a run selects, read from the runner's lists.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use camino::Utf8PathBuf;
use given_when_then::scenario_catalog::CATALOG_TEST_NAME;
use given_when_then::scenario_run::ScenarioProgress;
use nextest_metadata::{
    FilterMatch, MismatchReason, RustBinaryId, RustTestSuiteStatusSummary, TestListSummary,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The runner's selection for the tests of one native test binary.
#[derive(Debug)]
pub struct TestSelection {
    tests: TargetSelection,
}

/// The exact identity of a native test, including the binary in which it runs.
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
pub struct NativeTest {
    pub binary: RustBinaryId,
    pub name: String,
}

impl std::fmt::Debug for NativeTest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:?} in {}", self.name, self.binary)
    }
}

/// A test binary from a nextest list, where it runs, and its selection.
#[derive(Debug)]
pub struct NextestBinary {
    pub id: RustBinaryId,
    pub path: Utf8PathBuf,
    pub cwd: Utf8PathBuf,
    pub selection: TestSelection,
}

/// The three lists libtest prints for one binary: `--list`, `--list` with the run's
/// test binary arguments, and `--list --ignored`, in its default pretty format.
#[derive(Clone, Copy, Debug)]
pub struct LibtestListings<'list> {
    pub discovered: &'list str,
    pub selected: &'list str,
    pub ignored: &'list str,
    pub ignored_tests: IgnoredTests,
    pub run_kind: LibtestRunKind,
}

/// Whether libtest will execute ordinary tests from its listing.
#[derive(Clone, Copy, Debug)]
pub enum LibtestRunKind {
    IncludesTests,
    BenchmarksOnly,
}

/// What the run's test binary arguments do with tests marked `#[ignore]`.
#[derive(Clone, Copy, Debug)]
pub enum IgnoredTests {
    /// Neither `--ignored` nor `--include-ignored`: ignored tests are skipped.
    Skipped,
    /// `--include-ignored`: ignored tests run with the others.
    Included,
    /// `--ignored`: only ignored tests run.
    Only,
}

#[derive(Debug)]
enum TargetSelection {
    Listed(BTreeMap<String, TestMatch>),
    Excluded(Exclusion),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum TestMatch {
    Selected,
    Excluded(Exclusion),
}

/// Why the runner's selection leaves a test out of the run, whichever runner reported it. Each
/// variant's sentence is the `serialize` text on it.
#[derive(
    Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, strum::Display, strum::IntoStaticStr,
)]
#[serde(rename_all = "snake_case")]
pub enum Exclusion {
    #[strum(serialize = "Skipped by the scenario author")]
    AuthoredSkip,
    #[strum(serialize = "Outside the exact case selection")]
    GoCaseSelection,
    #[strum(serialize = "Go skipped this case")]
    GoSkip { progress: ScenarioProgress },
    #[strum(serialize = "Go skipped an enclosing test")]
    GoParentSkip,
    /// The run loaded only the scenario modules its path arguments named, and not this case's.
    #[strum(serialize = "Outside the selected scenario modules")]
    SourceSelection,
    /// The run's test name filters left the test out.
    #[strum(serialize = "Excluded by the test name filter")]
    NameFilter,
    /// The test is marked `#[ignore]` and the run skips ignored tests.
    #[strum(serialize = "Excluded by the run’s ignored-test setting")]
    Ignored,
    /// A nextest filterset left the test, or its whole binary, out.
    #[strum(serialize = "Excluded by the nextest filter expression")]
    FilterExpression,
    /// The scenario did not match the domain filters requested for this run.
    #[strum(serialize = "Excluded by the scenario filters")]
    ScenarioFilter,
    /// The nextest profile's default filter left the test, or its whole binary, out.
    #[strum(serialize = "Excluded by the default filter")]
    DefaultFilter,
    #[strum(serialize = "Assigned to another test partition")]
    Partition,
    /// A nextest rerun skips the tests that passed in the run it repeats.
    #[strum(serialize = "Already passed in an earlier run")]
    AlreadyPassed,
    /// The run selected benchmarks and the test is not one.
    #[strum(serialize = "This run selected benchmarks")]
    NotBenchmark,
    /// Libtest was asked to list tests.
    #[strum(serialize = "The runner only listed tests")]
    ListOnly,
    /// Libtest was asked to print help.
    #[strum(serialize = "The runner only printed test help")]
    HelpOnly,
}

/// Why the runner's list could not establish test selection.
#[derive(Debug, Error)]
pub enum TestSelectionRefusal {
    #[error("Cannot read the nextest test list: {0}")]
    NextestList(#[source] serde_json::Error),
    #[error("Cannot interpret listing status {status:?} for {binary}")]
    NextestBinaryStatus {
        binary: RustBinaryId,
        status: RustTestSuiteStatusSummary,
    },
    #[error("Cannot interpret why nextest left {test} of {binary} out: {reason}")]
    NextestMismatch {
        binary: RustBinaryId,
        test: String,
        reason: MismatchReason,
    },
    #[error("Invalid {listing} libtest list at {line:?}")]
    LibtestListLine { listing: &'static str, line: String },
    #[error(
        "The {listing} libtest list reports {tests_expected} tests and {benchmarks_expected} benchmarks, but lists {tests_found} unique tests and {benchmarks_found} benchmarks"
    )]
    LibtestListCount {
        listing: &'static str,
        tests_expected: usize,
        benchmarks_expected: usize,
        tests_found: usize,
        benchmarks_found: usize,
    },
    #[error("The {listing} libtest list contains tests absent from the discovery list: {tests:?}")]
    LibtestUnknownTests {
        listing: &'static str,
        tests: Vec<String>,
    },
}

impl TestSelection {
    /// Records selected and excluded native cases when their runner has no discovery command.
    #[must_use]
    pub fn from_native_cases(
        selected: impl IntoIterator<Item = String>,
        excluded: impl IntoIterator<Item = (String, Exclusion)>,
    ) -> Self {
        let selected = selected.into_iter().map(|name| (name, TestMatch::Selected));
        let excluded = excluded
            .into_iter()
            .map(|(name, reason)| (name, TestMatch::Excluded(reason)));
        Self {
            tests: TargetSelection::Listed(selected.chain(excluded).collect()),
        }
    }

    /// The native test names this binary's runner positively selected.
    pub fn selected_test_names(&self) -> impl Iterator<Item = &str> {
        let listed = match &self.tests {
            TargetSelection::Listed(tests) => Some(tests.iter()),
            TargetSelection::Excluded(_) => None,
        };
        listed
            .into_iter()
            .flatten()
            .filter_map(|(name, matched)| match matched {
                TestMatch::Selected => Some(name.as_str()),
                TestMatch::Excluded(_) => None,
            })
    }

    /// Intersects the native selection with the scenario names, preserving native exclusions.
    pub(super) fn restrict_to_scenario_tests(&mut self, names: &BTreeSet<&str>) {
        match &mut self.tests {
            TargetSelection::Listed(tests) => {
                for (name, matched) in tests {
                    match matched {
                        TestMatch::Selected if !names.contains(name.as_str()) => {
                            *matched = TestMatch::Excluded(Exclusion::ScenarioFilter);
                        }
                        TestMatch::Selected | TestMatch::Excluded(_) => {}
                    }
                }
            }
            TargetSelection::Excluded(_) => {}
        }
    }

    /// The runner left out every test of this binary for the same reason.
    #[must_use]
    pub fn exclude_all(exclusion: Exclusion) -> Self {
        Self {
            tests: TargetSelection::Excluded(exclusion),
        }
    }

    /// Reads the JSON from `cargo nextest list --message-format json`, one entry per test binary.
    ///
    /// # Errors
    /// Returns a refusal if the list is unreadable or a binary has a status this version
    /// does not know.
    pub fn from_nextest(list: impl Read) -> Result<Vec<NextestBinary>, TestSelectionRefusal> {
        let list: TestListSummary =
            serde_json::from_reader(list).map_err(TestSelectionRefusal::NextestList)?;
        list.rust_suites
            .into_iter()
            .map(|(id, suite)| {
                let tests = match suite.status {
                    status if status == RustTestSuiteStatusSummary::LISTED => {
                        TargetSelection::Listed(
                            suite
                                .test_cases
                                .into_iter()
                                .map(|(name, test)| {
                                    let name = name.to_string();
                                    let matched = nextest_match(&id, &name, test.filter_match)?;
                                    Ok((name, matched))
                                })
                                .collect::<Result<_, TestSelectionRefusal>>()?,
                        )
                    }
                    status if status == RustTestSuiteStatusSummary::SKIPPED => {
                        TargetSelection::Excluded(Exclusion::FilterExpression)
                    }
                    status if status == RustTestSuiteStatusSummary::SKIPPED_DEFAULT_FILTER => {
                        TargetSelection::Excluded(Exclusion::DefaultFilter)
                    }
                    status => {
                        return Err(TestSelectionRefusal::NextestBinaryStatus {
                            binary: id,
                            status,
                        });
                    }
                };
                Ok(NextestBinary {
                    id,
                    path: suite.binary.binary_path,
                    cwd: suite.cwd,
                    selection: Self { tests },
                })
            })
            .collect()
    }

    /// Reads the three libtest lists of one binary.
    ///
    /// A test absent from the selected list was filtered out, and a selected test that
    /// is also in the ignored list is left out when the run skips ignored tests.
    ///
    /// # Errors
    /// Returns a refusal for incomplete lists or tests missing from discovery.
    pub fn from_libtest(listings: LibtestListings<'_>) -> Result<Self, TestSelectionRefusal> {
        let discovered = libtest_test_names(listings.discovered, "discovered")?;
        let selected = libtest_test_names(listings.selected, "selected")?;
        let ignored = libtest_test_names(listings.ignored, "ignored")?;
        for (listing, names) in [("selected", &selected), ("ignored", &ignored)] {
            let unknown: Vec<_> = names.difference(&discovered).cloned().collect();
            if !unknown.is_empty() {
                return Err(TestSelectionRefusal::LibtestUnknownTests {
                    listing,
                    tests: unknown,
                });
            }
        }
        let tests = discovered
            .into_iter()
            .map(|name| {
                if !selected.contains(&name) {
                    return (name, TestMatch::Excluded(Exclusion::NameFilter));
                }
                let matched = match listings.ignored_tests {
                    IgnoredTests::Skipped if ignored.contains(&name) => {
                        TestMatch::Excluded(Exclusion::Ignored)
                    }
                    IgnoredTests::Skipped | IgnoredTests::Included | IgnoredTests::Only => {
                        match listings.run_kind {
                            LibtestRunKind::IncludesTests => TestMatch::Selected,
                            LibtestRunKind::BenchmarksOnly => {
                                TestMatch::Excluded(Exclusion::NotBenchmark)
                            }
                        }
                    }
                };
                (name, matched)
            })
            .collect();
        Ok(Self {
            tests: TargetSelection::Listed(tests),
        })
    }

    pub(super) fn test(&self, native_name: &str) -> Option<TestMatch> {
        match &self.tests {
            TargetSelection::Listed(tests) => tests.get(native_name).copied(),
            TargetSelection::Excluded(reason) => Some(TestMatch::Excluded(*reason)),
        }
    }
}

/// The catalog tests in a binary's `--list --ignored` output: every test named
/// [`CATALOG_TEST_NAME`], at the crate root or in a module.
///
/// # Errors
/// Returns a refusal when the output is not a complete libtest list.
pub fn catalog_tests(ignored_listing: &str) -> Result<Vec<String>, TestSelectionRefusal> {
    let module_suffix = format!("::{CATALOG_TEST_NAME}");
    Ok(libtest_test_names(ignored_listing, "ignored")?
        .into_iter()
        .filter(|name| name == CATALOG_TEST_NAME || name.ends_with(&module_suffix))
        .collect())
}

/// Whether nextest selected a test, with the exclusion its mismatch reason names.
fn nextest_match(
    binary: &RustBinaryId,
    test: &str,
    filter_match: FilterMatch,
) -> Result<TestMatch, TestSelectionRefusal> {
    let reason = match filter_match {
        FilterMatch::Matches => return Ok(TestMatch::Selected),
        FilterMatch::Mismatch { reason } => reason,
    };
    let exclusion = match reason {
        MismatchReason::NotBenchmark => Exclusion::NotBenchmark,
        MismatchReason::Ignored => Exclusion::Ignored,
        MismatchReason::String => Exclusion::NameFilter,
        MismatchReason::Expression => Exclusion::FilterExpression,
        MismatchReason::Partition => Exclusion::Partition,
        MismatchReason::RerunAlreadyPassed => Exclusion::AlreadyPassed,
        MismatchReason::DefaultFilter => Exclusion::DefaultFilter,
        // nextest declares the reasons open to additions; a newer one is refused, not guessed.
        unknown => {
            return Err(TestSelectionRefusal::NextestMismatch {
                binary: binary.clone(),
                test: test.to_owned(),
                reason: unknown,
            });
        }
    };
    Ok(TestMatch::Excluded(exclusion))
}

fn libtest_test_names(
    output: &str,
    listing: &'static str,
) -> Result<BTreeSet<String>, TestSelectionRefusal> {
    let mut lines = output.lines().filter(|line| !line.trim().is_empty());
    let summary = lines.next_back().unwrap_or("");
    let (tests_expected, benchmarks_expected) =
        libtest_list_counts(summary).ok_or_else(|| TestSelectionRefusal::LibtestListLine {
            listing,
            line: summary.to_owned(),
        })?;
    let mut tests = BTreeSet::new();
    let mut benchmarks_found = 0;
    for line in lines {
        match line.rsplit_once(": ") {
            Some((name, "test")) if !name.is_empty() => {
                if !tests.insert(name.to_owned()) {
                    return Err(TestSelectionRefusal::LibtestListLine {
                        listing,
                        line: line.to_owned(),
                    });
                }
            }
            Some((name, "benchmark")) if !name.is_empty() => benchmarks_found += 1,
            Some(_) | None => {
                return Err(TestSelectionRefusal::LibtestListLine {
                    listing,
                    line: line.to_owned(),
                });
            }
        }
    }
    if tests.len() != tests_expected || benchmarks_found != benchmarks_expected {
        return Err(TestSelectionRefusal::LibtestListCount {
            listing,
            tests_expected,
            benchmarks_expected,
            tests_found: tests.len(),
            benchmarks_found,
        });
    }
    Ok(tests)
}

fn libtest_list_counts(summary: &str) -> Option<(usize, usize)> {
    let (tests, benchmarks) = summary.split_once(", ")?;
    let (test_count, test_unit) = tests.split_once(' ')?;
    let (benchmark_count, benchmark_unit) = benchmarks.split_once(' ')?;
    match (test_unit, benchmark_unit) {
        ("test" | "tests", "benchmark" | "benchmarks") => {
            Some((test_count.parse().ok()?, benchmark_count.parse().ok()?))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use nextest_metadata::{FilterMatch, MismatchReason, RustBinaryId};
    use serde_json::json;

    use super::{Exclusion, TestMatch, TestSelection, catalog_tests, nextest_match};

    fn suite(binary_id: &str, status: &str, testcases: &serde_json::Value) -> serde_json::Value {
        json!({
            "package-name": "shop",
            "binary-id": binary_id,
            "binary-name": binary_id,
            "package-id": "shop@0.1.0",
            "kind": "test",
            "binary-path": format!("/shop/target/debug/deps/{binary_id}"),
            "build-platform": "target",
            "cwd": "/shop",
            "status": status,
            "testcases": testcases,
        })
    }

    #[test]
    fn a_nextest_list_of_two_binaries_gives_each_its_own_selection() {
        let list = json!({
            "rust-build-meta": {
                "target-directory": "/shop/target",
                "base-output-directories": [],
                "non-test-binaries": {},
                "linked-paths": [],
            },
            "test-count": 2,
            "rust-suites": {
                "shop::checkout": suite("shop::checkout", "listed", &json!({
                    "scenario_checkout_dtotal": {"kind": "test", "ignored": false, "filter-match": {"status": "matches"}},
                    "scenario_checkout_dlarge": {"kind": "test", "ignored": false, "filter-match": {"status": "mismatch", "reason": "expression"}},
                })),
                "shop::receipts": suite("shop::receipts", "skipped", &json!({})),
            },
        });

        let binaries = TestSelection::from_nextest(list.to_string().as_bytes())
            .expect("A list of two binaries is accepted");

        let [checkout, receipts] = binaries.as_slice() else {
            panic!("Two binaries: {binaries:?}");
        };
        assert_eq!(checkout.id.as_str(), "shop::checkout");
        assert_eq!(checkout.cwd, "/shop");
        assert_eq!(checkout.path, "/shop/target/debug/deps/shop::checkout");
        assert!(matches!(
            checkout.selection.test("scenario_checkout_dtotal"),
            Some(TestMatch::Selected)
        ));
        assert!(matches!(
            checkout.selection.test("scenario_checkout_dlarge"),
            Some(TestMatch::Excluded(Exclusion::FilterExpression))
        ));
        assert!(matches!(
            receipts.selection.test("scenario_receipts_dtotal"),
            Some(TestMatch::Excluded(Exclusion::FilterExpression))
        ));
    }

    #[test]
    fn every_reason_nextest_gives_for_leaving_a_test_out_names_an_exclusion() {
        let binary = RustBinaryId::new("shop::checkout");
        for &reason in MismatchReason::ALL_VARIANTS {
            let matched = nextest_match(
                &binary,
                "scenario_checkout_dtotal",
                FilterMatch::Mismatch { reason },
            );
            assert!(
                matches!(matched, Ok(TestMatch::Excluded(_))),
                "{reason}: {matched:?}"
            );
        }
    }

    #[test]
    fn an_ignored_listing_gives_the_catalog_tests_at_the_root_and_in_modules_only() {
        let listing = "given_when_then_catalog: test\n\
                       checkout::given_when_then_catalog: test\n\
                       not_given_when_then_catalog: test\n\
                       checkout::slow_order: test\n\
                       \n\
                       4 tests, 0 benchmarks\n";

        assert_eq!(
            catalog_tests(listing).expect("A complete listing"),
            [
                "checkout::given_when_then_catalog",
                "given_when_then_catalog"
            ]
        );
    }
}
