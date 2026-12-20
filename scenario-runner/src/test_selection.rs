use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use camino::Utf8PathBuf;
use given_when_then::scenario_catalog::CATALOG_TEST_NAME;
use nextest_metadata::{
    FilterMatch, MismatchReason, RustBinaryId, RustTestSuiteStatusSummary, TestListSummary,
};
use thiserror::Error;

#[derive(Debug)]
pub(crate) struct TestSelection {
    tests: TargetSelection,
}

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct NativeTest {
    pub(crate) binary: RustBinaryId,
    pub(crate) name: String,
}

impl std::fmt::Debug for NativeTest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:?} in {}", self.name, self.binary)
    }
}

#[derive(Debug)]
pub(crate) struct NextestBinary {
    pub(crate) id: RustBinaryId,
    pub(crate) path: Utf8PathBuf,
    pub(crate) cwd: Utf8PathBuf,
    pub(crate) selection: TestSelection,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LibtestListings<'list> {
    pub(crate) discovered: &'list str,
    pub(crate) selected: &'list str,
    pub(crate) ignored: &'list str,
    pub(crate) ignored_tests: IgnoredTests,
    pub(crate) run_kind: LibtestRunKind,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum LibtestRunKind {
    IncludesTests,
    BenchmarksOnly,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum IgnoredTests {
    Skipped,
    Included,
    Only,
}

#[derive(Debug)]
enum TargetSelection {
    Listed(BTreeMap<String, TestMatch>),
    Excluded(Exclusion),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum TestMatch {
    Selected,
    Excluded(Exclusion),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, strum::Display, strum::IntoStaticStr)]
pub(crate) enum Exclusion {
    #[strum(serialize = "Excluded by the test name filter")]
    NameFilter,
    #[strum(serialize = "Excluded by the run's ignored-test setting")]
    Ignored,
    #[strum(serialize = "Excluded by the nextest filter expression")]
    FilterExpression,
    #[strum(serialize = "Excluded by the scenario filters")]
    ScenarioFilter,
    #[strum(serialize = "Excluded by the default filter")]
    DefaultFilter,
    #[strum(serialize = "Assigned to another test partition")]
    Partition,
    #[strum(serialize = "Already passed in an earlier run")]
    AlreadyPassed,
    #[strum(serialize = "This run selected benchmarks")]
    NotBenchmark,
    #[strum(serialize = "The runner only listed tests")]
    ListOnly,
    #[strum(serialize = "The runner only printed test help")]
    HelpOnly,
}

#[derive(Debug, Error)]
pub(crate) enum TestSelectionRefusal {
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
    pub(crate) fn selected_test_names(&self) -> impl Iterator<Item = &str> {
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

    pub(crate) fn restrict_to_scenario_tests(&mut self, names: &BTreeSet<&str>) {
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

    #[must_use]
    pub(crate) fn exclude_all(exclusion: Exclusion) -> Self {
        Self {
            tests: TargetSelection::Excluded(exclusion),
        }
    }

    pub(crate) fn from_nextest(
        list: impl Read,
    ) -> Result<Vec<NextestBinary>, TestSelectionRefusal> {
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

    pub(crate) fn from_libtest(
        listings: LibtestListings<'_>,
    ) -> Result<Self, TestSelectionRefusal> {
        let discovered = libtest_test_names(LibtestListingText {
            listing: "discovered",
            output: listings.discovered,
        })?;
        let selected = libtest_test_names(LibtestListingText {
            listing: "selected",
            output: listings.selected,
        })?;
        let ignored = libtest_test_names(LibtestListingText {
            listing: "ignored",
            output: listings.ignored,
        })?;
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

    pub(crate) fn test(&self, native_name: &str) -> Option<TestMatch> {
        match &self.tests {
            TargetSelection::Listed(tests) => tests.get(native_name).copied(),
            TargetSelection::Excluded(reason) => Some(TestMatch::Excluded(*reason)),
        }
    }
}

pub(crate) fn catalog_tests(ignored_listing: &str) -> Result<Vec<String>, TestSelectionRefusal> {
    let module_suffix = format!("::{CATALOG_TEST_NAME}");
    Ok(libtest_test_names(LibtestListingText {
        listing: "ignored",
        output: ignored_listing,
    })?
    .into_iter()
    .filter(|name| name == CATALOG_TEST_NAME || name.ends_with(&module_suffix))
    .collect())
}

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

#[derive(Clone, Copy)]
struct LibtestListingText<'text> {
    listing: &'static str,
    output: &'text str,
}

fn libtest_test_names(
    text: LibtestListingText<'_>,
) -> Result<BTreeSet<String>, TestSelectionRefusal> {
    let listing = text.listing;
    let mut lines = text.output.lines().filter(|line| !line.trim().is_empty());
    let Some(summary) = lines.next_back() else {
        return Err(TestSelectionRefusal::LibtestListLine {
            listing,
            line: String::new(),
        });
    };
    let (tests_expected, benchmarks_expected) = match libtest_list_counts(summary) {
        Ok(counts) => counts,
        Err(SummaryLineInvalid) => {
            return Err(TestSelectionRefusal::LibtestListLine {
                listing,
                line: summary.to_owned(),
            });
        }
    };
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

struct SummaryLineInvalid;

fn libtest_list_counts(summary: &str) -> Result<(usize, usize), SummaryLineInvalid> {
    let Some((tests, benchmarks)) = summary.split_once(", ") else {
        return Err(SummaryLineInvalid);
    };
    let Some((test_count, test_unit)) = tests.split_once(' ') else {
        return Err(SummaryLineInvalid);
    };
    let Some((benchmark_count, benchmark_unit)) = benchmarks.split_once(' ') else {
        return Err(SummaryLineInvalid);
    };
    match (test_unit, benchmark_unit) {
        ("test" | "tests", "benchmark" | "benchmarks") => {
            let Ok(tests_expected) = test_count.parse() else {
                return Err(SummaryLineInvalid);
            };
            let Ok(benchmarks_expected) = benchmark_count.parse() else {
                return Err(SummaryLineInvalid);
            };
            Ok((tests_expected, benchmarks_expected))
        }
        _ => Err(SummaryLineInvalid),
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
