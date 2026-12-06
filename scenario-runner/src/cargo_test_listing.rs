//! The test binaries `cargo test --no-run` builds and the selection libtest lists for each.

use std::collections::BTreeSet;
use std::process::Command;

use camino::Utf8Path;
use cargo_metadata::{Message, Metadata, TargetKind};
use given_when_then_report::{LibtestListings, NativeTest, TestSelection, catalog_tests};
use nextest_metadata::{RustBinaryId, RustTestBinaryKind};

use crate::cargo_test_arguments::cargo_test_selection;
use crate::libtest_arguments::LibtestSelection;
use crate::run_refusal::{RunRefusal, captured_output, command_line};
use crate::runner_invocation::{ListedBinary, cargo};

/// Whether the listing also needs the tests eligible after removing name filters.
#[derive(Clone, Copy)]
pub(crate) enum CargoListingPurpose {
    Selection,
    ScenarioDiscovery,
}

pub(crate) struct CargoTestListing {
    pub(crate) binaries: Vec<ListedBinary>,
    pub(crate) eligible_tests: BTreeSet<NativeTest>,
}

/// Builds the test binaries and lists each one's tests with the run's test binary arguments.
pub(crate) fn list_cargo_test_binaries(
    metadata: &Metadata,
    cargo_arguments: &[String],
    test_binary_arguments: &[String],
    purpose: CargoListingPurpose,
) -> Result<CargoTestListing, RunRefusal> {
    let mut build = cargo();
    build
        .args([
            "test",
            "--no-run",
            "--message-format",
            "json-render-diagnostics",
        ])
        .args(cargo_arguments);
    let messages = captured_output(&mut build)?;
    let mut parsed_arguments = None;
    let mut binaries = Vec::new();
    let mut eligible_tests = BTreeSet::new();
    for message in Message::parse_stream(messages.as_bytes()) {
        let message = message.map_err(|source| RunRefusal::BuildMessages {
            command: command_line(&build),
            source,
        })?;
        let Message::CompilerArtifact(artifact) = message else {
            continue;
        };
        let Some(path) = artifact.executable.filter(|_| artifact.profile.test) else {
            continue;
        };
        let native = match &parsed_arguments {
            Some(native) => native,
            None => parsed_arguments.insert(cargo_test_selection(
                cargo_arguments,
                test_binary_arguments,
            )?),
        };
        let package = metadata
            .packages
            .iter()
            .find(|package| package.id == artifact.package_id)
            .ok_or_else(|| RunRefusal::UnknownPackage {
                command: command_line(&build),
                package_id: artifact.package_id.to_string(),
            })?;
        let Some(cwd) = package.manifest_path.parent() else {
            return Err(RunRefusal::ManifestDirectory {
                manifest_path: package.manifest_path.clone(),
            });
        };
        let cwd = cwd.to_owned();
        let Some(kind) = artifact.target.kind.first() else {
            return Err(RunRefusal::TargetKind {
                command: command_line(&build),
                target: artifact.target.name,
            });
        };
        let id = RustBinaryId::from_parts(&package.name, &binary_kind(kind), &artifact.target.name);
        let LibtestListing {
            selection,
            catalog_tests,
            eligible_names,
        } = libtest_selection(&path, &cwd, native, purpose)?;
        eligible_tests.extend(eligible_names.into_iter().map(|name| NativeTest {
            binary: id.clone(),
            name,
        }));
        binaries.push(ListedBinary {
            id,
            path,
            cwd,
            selection,
            catalog_tests,
        });
    }
    Ok(CargoTestListing {
        binaries,
        eligible_tests,
    })
}

/// The kind nextest names a test binary by: a library for every library crate type,
/// otherwise Cargo's own name for the target kind.
fn binary_kind(kind: &TargetKind) -> RustTestBinaryKind {
    let library = matches!(
        kind,
        TargetKind::Lib
            | TargetKind::RLib
            | TargetKind::DyLib
            | TargetKind::CDyLib
            | TargetKind::StaticLib
    );
    if library {
        RustTestBinaryKind::LIB
    } else if matches!(kind, TargetKind::ProcMacro) {
        RustTestBinaryKind::PROC_MACRO
    } else {
        RustTestBinaryKind::new(kind.to_string())
    }
}

/// The binary's selection for the run's test binary arguments, and its catalog tests.
struct LibtestListing {
    selection: TestSelection,
    catalog_tests: Vec<String>,
    eligible_names: Vec<String>,
}

fn libtest_selection(
    binary: &Utf8Path,
    cwd: &Utf8Path,
    native: &LibtestSelection,
    purpose: CargoListingPurpose,
) -> Result<LibtestListing, RunRefusal> {
    let list = |arguments: &[&str]| {
        let mut command = Command::new(binary);
        command.current_dir(cwd).arg("--list").args(arguments);
        captured_output(&mut command)
    };
    let ignored = list(&["--ignored"])?;
    let catalog_tests = catalog_tests(&ignored).map_err(|source| RunRefusal::TestList {
        command: format!("{binary} --list --ignored"),
        source,
    })?;
    let (selection, eligible_names) = match native {
        LibtestSelection::WithFilters {
            arguments,
            eligibility_arguments,
            ignored_tests,
            run_kind,
        } => {
            let discovered = list(&[])?;
            let selected_arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
            let selected = list(&selected_arguments)?;
            let listings = LibtestListings {
                discovered: &discovered,
                selected: &selected,
                ignored: &ignored,
                ignored_tests: *ignored_tests,
                run_kind: *run_kind,
            };
            let selection =
                TestSelection::from_libtest(listings).map_err(|source| RunRefusal::TestList {
                    command: format!("{binary} --list {}", arguments.join(" ")),
                    source,
                })?;
            let eligible = match purpose {
                CargoListingPurpose::Selection => Vec::new(),
                CargoListingPurpose::ScenarioDiscovery => {
                    let options: Vec<_> =
                        eligibility_arguments.iter().map(String::as_str).collect();
                    let selection;
                    let mut output = &discovered;
                    if !options.is_empty() {
                        selection = list(&options)?;
                        output = &selection;
                    }
                    TestSelection::from_libtest(LibtestListings {
                        selected: output,
                        ..listings
                    })
                    .map_err(|source| RunRefusal::TestList {
                        command: format!("{binary} --list {}", eligibility_arguments.join(" ")),
                        source,
                    })?
                    .selected_test_names()
                    .map(str::to_owned)
                    .collect()
                }
            };
            (selection, eligible)
        }
        LibtestSelection::NoExecution { exclusion } => {
            (TestSelection::exclude_all(*exclusion), Vec::new())
        }
    };
    Ok(LibtestListing {
        selection,
        catalog_tests,
        eligible_names,
    })
}
