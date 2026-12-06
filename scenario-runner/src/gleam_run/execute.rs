//! Run the initial Gleam suites and retry individual recorded failures.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufReader, Write};
use std::num::NonZeroUsize;
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::{AttemptNumber, AttemptOutcome, ScenarioRecord};
use given_when_then_report::{GleamRetryGap, RunOutputs, RunnerExit};
use serde::Deserialize;

use super::{GleamRunRefusal, Project, Selection};
use crate::run_directory::RunDirectory;
use crate::run_refusal::{CommandRefusal, RunRefusal, command_line, runner_exit};

pub(super) struct Execution {
    pub(super) exit: RunnerExit,
    pub(super) outputs: RunOutputs,
}

struct OutputLog {
    path: Utf8PathBuf,
    file: File,
}

struct Invocation {
    exit: RunnerExit,
    output: Vec<u8>,
}

#[derive(Deserialize)]
struct AttemptFile {
    #[serde(flatten)]
    record: ScenarioRecord<String>,
    stdout: String,
}

impl AttemptFile {
    fn failed(&self) -> bool {
        match self.record.outcome {
            AttemptOutcome::Passed
            | AttemptOutcome::Skipped { .. }
            | AttemptOutcome::NotYetProven(_) => false,
            AttemptOutcome::UnexpectedPass(_)
            | AttemptOutcome::Panicked(_)
            | AttemptOutcome::Failed { .. } => true,
        }
    }
}

pub(super) fn test_projects(
    projects: &[Project],
    selection: &Selection,
    run: &RunDirectory,
    retries: u32,
) -> Result<Execution, RunRefusal> {
    let mut log = OutputLog::create(run.root.join("gleam-test.log"))?;
    let mut exit = RunnerExit::Code { code: 0 };
    let positions = run.attempts.join(".positions");
    for project in projects {
        let selected = project
            .evidence
            .selected_test_names()
            .filter_map(|name| project.cases.get(name))
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        if selected.is_empty() && matches!(selection, Selection::Filters(_) | Selection::Exact(_)) {
            continue;
        }
        let invocation = run_project(
            project,
            &selected,
            &run.attempts,
            &positions,
            NonZeroUsize::MIN,
            &mut log,
        )?;
        if matches!(exit, RunnerExit::Code { code: 0 }) {
            exit = invocation.exit;
        }
    }
    let initial = read_attempts(&run.attempts)?;
    let failed = initial
        .values()
        .filter(|attempt| attempt.failed())
        .map(|attempt| attempt.record.case.to_string())
        .collect::<BTreeSet<_>>();
    let mut captures = initial
        .into_iter()
        .map(|(file, attempt)| (file, attempt.stdout))
        .collect();
    let mut incomplete = BTreeMap::new();
    if retries > 0 {
        for project in projects {
            for (native_test, address) in &project.cases {
                if failed.contains(address) {
                    let selection = RetryCase {
                        project,
                        address,
                        positions: &positions,
                        attempts: &run.attempts,
                    };
                    if let Some(gap) = retry_case(&selection, retries, &mut log, &mut captures)? {
                        incomplete
                            .insert((project.directory.to_string(), native_test.clone()), gap);
                    }
                }
            }
        }
    }
    Ok(Execution {
        exit,
        outputs: RunOutputs::Gleam {
            attempts: captures,
            incomplete,
        },
    })
}

struct RetryCase<'run> {
    project: &'run Project,
    address: &'run str,
    positions: &'run Utf8Path,
    attempts: &'run Utf8Path,
}

fn retry_case(
    selection: &RetryCase<'_>,
    retries: u32,
    log: &mut OutputLog,
    captures: &mut BTreeMap<String, String>,
) -> Result<Option<GleamRetryGap>, RunRefusal> {
    let mut number = NonZeroUsize::MIN;
    for _ in 0..retries {
        number = number.saturating_add(1);
        let incoming = tempfile::Builder::new()
            .prefix(".retry-")
            .tempdir_in(selection.attempts)
            .map_err(|source| GleamRunRefusal::Artifact {
                path: selection.attempts.to_owned(),
                source,
            })?;
        let directory =
            Utf8Path::from_path(incoming.path()).ok_or_else(|| RunRefusal::RunDirectoryName {
                path: incoming.path().to_path_buf(),
            })?;
        let invocation = run_project(
            selection.project,
            selection.address,
            directory,
            selection.positions,
            number,
            log,
        )?;
        let receipts = read_attempts(directory)?;
        publish_attempts(directory, selection.attempts)?;
        let mut matching = receipts.iter().filter(|(_, receipt)| {
            receipt.record.case.to_string() == selection.address
                && receipt.record.attempt == AttemptNumber::Gleam { number }
        });
        let outcome = match (matching.next(), matching.next()) {
            (Some((_, receipt)), None) => receipt.failed(),
            (None, None | Some(_)) | (Some(_), Some(_)) => {
                return Ok(Some(GleamRetryGap {
                    attempt: number,
                    exit: invocation.exit,
                    log: log.path.clone(),
                    output: String::from_utf8_lossy(&invocation.output).into_owned(),
                }));
            }
        };
        captures.extend(
            receipts
                .into_iter()
                .map(|(file, attempt)| (file, attempt.stdout)),
        );
        if !outcome {
            break;
        }
    }
    Ok(None)
}

fn run_project(
    project: &Project,
    selected: &str,
    attempts: &Utf8Path,
    positions: &Utf8Path,
    number: NonZeroUsize,
    log: &mut OutputLog,
) -> Result<Invocation, RunRefusal> {
    let mut command = Command::new("gleam");
    command
        .current_dir(&project.directory)
        .arg("test")
        .env("GIVEN_WHEN_THEN_CASE", selected)
        .env("GIVEN_WHEN_THEN_RECORD_DIR", attempts)
        .env("GIVEN_WHEN_THEN_POSITION_DIR", positions)
        .env("GIVEN_WHEN_THEN_PROJECT", &project.directory)
        .env("GIVEN_WHEN_THEN_ATTEMPT", number.to_string());
    let mut output = command.output().map_err(|source| CommandRefusal::Spawn {
        command: command_line(&command),
        source,
    })?;
    output.stdout.append(&mut output.stderr);
    log.write(&project.directory, number, &output.stdout)?;
    Ok(Invocation {
        exit: runner_exit(output.status),
        output: output.stdout,
    })
}

impl OutputLog {
    fn create(path: Utf8PathBuf) -> Result<Self, GleamRunRefusal> {
        let file = File::create(&path).map_err(|source| GleamRunRefusal::Artifact {
            path: path.clone(),
            source,
        })?;
        Ok(Self { path, file })
    }

    fn write(
        &mut self,
        project: &Utf8Path,
        attempt: NonZeroUsize,
        output: &[u8],
    ) -> Result<(), GleamRunRefusal> {
        writeln!(self.file, "{project} — gleam test, attempt {attempt}")
            .and_then(|()| self.file.write_all(output))
            .map_err(|source| GleamRunRefusal::Artifact {
                path: self.path.clone(),
                source,
            })
    }
}

fn read_attempts(directory: &Utf8Path) -> Result<BTreeMap<String, AttemptFile>, GleamRunRefusal> {
    let mut attempts = BTreeMap::new();
    for file in attempt_files(directory)? {
        // The shared join keeps the error for a record it cannot read.
        let attempt = File::open(directory.join(&file))
            .ok()
            .and_then(|file| serde_json::from_reader(BufReader::new(file)).ok());
        if let Some(attempt) = attempt {
            attempts.insert(file, attempt);
        }
    }
    Ok(attempts)
}

fn publish_attempts(incoming: &Utf8Path, attempts: &Utf8Path) -> Result<(), GleamRunRefusal> {
    for file in attempt_files(incoming)? {
        let path = attempts.join(&file);
        fs::hard_link(incoming.join(file), &path)
            .map_err(|source| GleamRunRefusal::Artifact { path, source })?;
    }
    Ok(())
}

fn attempt_files(directory: &Utf8Path) -> Result<Vec<String>, GleamRunRefusal> {
    let refusal = |source| GleamRunRefusal::Artifact {
        path: directory.to_owned(),
        source,
    };
    let mut files = Vec::new();
    for entry in fs::read_dir(directory).map_err(refusal)? {
        let entry = entry.map_err(refusal)?;
        if let Ok(name) = entry.file_name().into_string()
            && Utf8Path::new(&name).extension() == Some("json")
        {
            files.push(name);
        }
    }
    Ok(files)
}
