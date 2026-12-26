use camino::Utf8Path;

use crate::binary_digest::read_binary_digest;
use crate::catalog_tests::{BinaryEvidence, CatalogedBinary};
use crate::provenance_wire::{
    ArtifactDigest, ArtifactReadFailure, RunReadings, RunnerExit, SourceProvenance,
    compare_run_readings,
};
use crate::run_refusal::{CommandRefusal, command_line, runner_exit};
use crate::runner_invocation::{RunnerExecution, ScopedCargoCommand};
use crate::rust_metadata::{CargoTargetExecution, CargoTargetExecutions, CargoTargetOutcome};
use crate::source_revision::{CheckoutReadings, read_checkout};

pub(crate) struct ObservedRun {
    pub(crate) exit: RunnerExit,
    pub(crate) arguments: Vec<String>,
    pub(crate) cargo_targets: Option<CargoTargetExecutions>,
    pub(crate) source: SourceProvenance,
    pub(crate) binaries: Vec<ObservedBinary>,
}

pub(crate) struct ObservedBinary {
    pub(crate) evidence: BinaryEvidence,
    pub(crate) digest: ArtifactDigest,
}

struct Readings<Binary> {
    source: CheckoutReadings,
    binaries: Vec<Binary>,
}

struct StartingBinary {
    binary: CatalogedBinary,
    sha256: Result<String, ArtifactReadFailure>,
}

pub(crate) fn run_with_provenance(
    tests: RunnerExecution,
    workspace_root: &Utf8Path,
    binaries: Vec<CatalogedBinary>,
) -> Result<ObservedRun, CommandRefusal> {
    let before = read_inputs(workspace_root, binaries, |binary| {
        let sha256 = read_binary_digest(&binary.path);
        StartingBinary { binary, sha256 }
    });
    let ExecutionEvidence {
        exit,
        arguments,
        cargo_targets,
    } = execute_tests(tests)?;
    let after = read_inputs(workspace_root, before.binaries, |start| {
        let CatalogedBinary { path, evidence } = start.binary;
        let end = read_binary_digest(&path);
        let digest = ArtifactDigest {
            id: evidence.id.clone(),
            path,
            sha256: compare_run_readings(RunReadings {
                start: start.sha256,
                end,
            }),
        };
        ObservedBinary { evidence, digest }
    });
    Ok(ObservedRun {
        exit,
        arguments,
        cargo_targets,
        source: SourceProvenance {
            commit: compare_run_readings(RunReadings {
                start: before.source.commit,
                end: after.source.commit,
            }),
            worktree: compare_run_readings(RunReadings {
                start: before.source.worktree,
                end: after.source.worktree,
            }),
        },
        binaries: after.binaries,
    })
}

struct ExecutionEvidence {
    exit: RunnerExit,
    arguments: Vec<String>,
    cargo_targets: Option<CargoTargetExecutions>,
}

fn execute_tests(tests: RunnerExecution) -> Result<ExecutionEvidence, CommandRefusal> {
    match tests {
        RunnerExecution::Single {
            mut command,
            arguments,
        } => {
            let status = command.status().map_err(|source| CommandRefusal::Spawn {
                command: command_line(&command),
                source,
            })?;
            Ok(ExecutionEvidence {
                exit: runner_exit(status),
                arguments,
                cargo_targets: None,
            })
        }
        RunnerExecution::CargoTargets {
            commands,
            original_arguments,
        } => {
            let targets: Vec<_> = commands.into_iter().map(execute_cargo_target).collect();
            let exit = aggregate_cargo_exits(&targets);
            Ok(ExecutionEvidence {
                exit,
                arguments: original_arguments,
                cargo_targets: Some(CargoTargetExecutions { targets }),
            })
        }
    }
}

fn execute_cargo_target(target: ScopedCargoCommand) -> CargoTargetExecution {
    let ScopedCargoCommand {
        binary,
        mut command,
    } = target;
    let arguments = command
        .get_args()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let outcome = match command.status() {
        Ok(status) => CargoTargetOutcome::Exited {
            exit: runner_exit(status),
        },
        Err(source) => {
            eprintln!("Cannot start {}: {source}", command_line(&command));
            CargoTargetOutcome::CouldNotStart {
                source: source.into(),
            }
        }
    };
    CargoTargetExecution {
        binary,
        arguments,
        outcome,
    }
}

fn aggregate_cargo_exits(targets: &[CargoTargetExecution]) -> RunnerExit {
    let mut aggregate = RunnerExit::Code { code: 0 };
    for target in targets {
        match (&aggregate, &target.outcome) {
            (
                RunnerExit::Code { .. },
                CargoTargetOutcome::Exited {
                    exit: exit @ RunnerExit::Signal { .. },
                },
            )
            | (RunnerExit::Code { code: 0 }, CargoTargetOutcome::Exited { exit }) => {
                aggregate = *exit;
            }
            (RunnerExit::Code { code: 0 }, CargoTargetOutcome::CouldNotStart { .. }) => {
                aggregate = RunnerExit::Code { code: 2 };
            }
            (
                RunnerExit::Code { .. } | RunnerExit::Signal { .. },
                CargoTargetOutcome::Exited { .. } | CargoTargetOutcome::CouldNotStart { .. },
            ) => {}
        }
    }
    aggregate
}

fn read_inputs<Binary, Reading>(
    workspace_root: &Utf8Path,
    binaries: Vec<Binary>,
    read_binary: impl FnMut(Binary) -> Reading,
) -> Readings<Reading> {
    Readings {
        source: read_checkout(workspace_root),
        binaries: binaries.into_iter().map(read_binary).collect(),
    }
}
