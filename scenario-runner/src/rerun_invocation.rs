//! The native selectors for one case of a saved report.

use given_when_then_report::{NativeTest, RerunTarget};
use nextest_metadata::{RustBinaryId, RustBinaryIdNameAndKind};
use thiserror::Error;

use crate::libtest_arguments::append_libtest_exact_names;
use crate::nextest_arguments::append_nextest_exact_tests;
use crate::run_refusal::RunRefusal;
use crate::runner_invocation::{CargoRunner, ListedBinary, listed_native_tests};

pub(crate) fn verify_rerun_selection(
    target: &RerunTarget,
    binaries: &[ListedBinary],
) -> Result<(), RunRefusal> {
    let selected: Vec<_> = listed_native_tests(binaries).collect();
    match selected.as_slice() {
        [test] if test.binary == target.binary && test.name == target.native_test => Ok(()),
        [] | [_] | [_, _, ..] => Err(RunRefusal::RerunSelection {
            case: target.case.clone(),
            binary: target.binary.clone(),
            native_test: target.native_test.clone(),
            selected,
        }),
    }
}

pub(crate) fn rerun_arguments(
    runner: CargoRunner,
    build_arguments: &[String],
    target: &RerunTarget,
) -> Result<Vec<String>, RunRefusal> {
    let mut words = build_arguments.to_vec();
    match runner {
        CargoRunner::Test => {
            words.extend(cargo_target_arguments(&target.binary).map_err(|source| {
                RunRefusal::RerunTargetKind {
                    case: target.case.clone(),
                    native_test: target.native_test.clone(),
                    source,
                }
            })?);
            words.extend(["--".to_owned(), "--include-ignored".to_owned()]);
            append_libtest_exact_names(&mut words, [target.native_test.as_str()]);
        }
        CargoRunner::Nextest => {
            words.extend([
                "--ignore-default-filter".to_owned(),
                "--run-ignored".to_owned(),
                "all".to_owned(),
            ]);
            append_nextest_exact_tests(
                &mut words,
                [&NativeTest {
                    binary: target.binary.clone(),
                    name: target.native_test.clone(),
                }],
            );
        }
    }
    Ok(words)
}

#[derive(Debug, Error)]
#[error("Unsupported Cargo target kind {kind} for {binary}")]
pub(crate) struct CargoTargetRefusal {
    pub(crate) binary: RustBinaryId,
    pub(crate) kind: String,
}

/// The Cargo target flags for the native binary ID used by discovery and reruns.
pub(crate) fn cargo_target_arguments(
    binary: &RustBinaryId,
) -> Result<Vec<String>, CargoTargetRefusal> {
    let mut words = Vec::new();
    match binary.components().binary_name_and_kind {
        RustBinaryIdNameAndKind::None => words.push("--lib".to_owned()),
        RustBinaryIdNameAndKind::NameOnly { binary_name } => {
            words.extend(["--test".to_owned(), binary_name.to_owned()]);
        }
        RustBinaryIdNameAndKind::NameAndKind { kind, binary_name } => {
            let flag = match kind {
                "lib" | "proc-macro" => {
                    words.push("--lib".to_owned());
                    return Ok(words);
                }
                "test" => "--test",
                "bin" => "--bin",
                "example" => "--example",
                "bench" => "--bench",
                _ => {
                    return Err(CargoTargetRefusal {
                        binary: binary.clone(),
                        kind: kind.to_owned(),
                    });
                }
            };
            words.extend([flag.to_owned(), binary_name.to_owned()]);
        }
    }
    Ok(words)
}
