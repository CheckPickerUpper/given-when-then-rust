//! Run the initial Gleam suites and retry individual recorded failures.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufReader, Write};
use std::num::{NonZeroU32, NonZeroUsize};
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::{AttemptNumber, ScenarioRecord};
use given_when_then_report::{
    GleamAttemptOutput, GleamRetryGap, NativeAttemptResult, RunOutputs, RunnerExit,
    native_attempt_result,
};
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
    #[serde(default)]
    stderr: String,
}

#[derive(Clone, Copy)]
enum AttemptReadCompleteness {
    AllReadable,
    HasUnreadable,
}

struct ReadAttempts {
    attempts: BTreeMap<String, AttemptFile>,
    completeness: AttemptReadCompleteness,
}

struct ProjectRun<'run> {
    project: &'run Project,
    initial_exit: RunnerExit,
}

struct InitialAttempts {
    completeness: AttemptReadCompleteness,
    recorded_cases: BTreeSet<String>,
    failed_cases: BTreeSet<String>,
}

struct RetryEvidence {
    log: OutputLog,
    captures: BTreeMap<String, GleamAttemptOutput>,
    incomplete: BTreeMap<(String, String), GleamRetryGap>,
}

#[derive(Clone, Copy)]
enum ProjectRetryRecovery {
    NoFailedCases,
    AllRecovered,
    NotRecovered,
}

#[derive(Clone, Copy)]
enum SelectedInitialAttempts {
    AllRecorded,
    Missing,
}

struct RetriedProject {
    initial_exit: RunnerExit,
    recovery: ProjectRetryRecovery,
    selected_initial: SelectedInitialAttempts,
}

#[derive(Clone, Copy)]
enum InitialFailureCoverage {
    Complete,
    Incomplete,
}

enum CaseRetryOutcome {
    Recovered,
    NotRecovered,
    Incomplete(GleamRetryGap),
}

pub(super) fn test_projects(
    projects: &[Project],
    selection: &Selection,
    run: &RunDirectory,
    retries: u32,
) -> Result<Execution, RunRefusal> {
    let mut log = OutputLog::create(run.root.join("gleam-test.log"))?;
    let positions = run.attempts.join(".positions");
    let mut project_runs = Vec::with_capacity(projects.len());
    for project in projects {
        let selected = project
            .evidence
            .selected_test_names()
            .filter_map(|name| project.cases.get(name))
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        match selection {
            Selection::Filters(_) | Selection::Exact(_) if selected.is_empty() => continue,
            Selection::All | Selection::Filters(_) | Selection::Exact(_) => {}
        }
        let invocation = run_project(
            project,
            &selected,
            &run.attempts,
            &positions,
            NonZeroUsize::MIN,
            &mut log,
        )?;
        project_runs.push(ProjectRun {
            project,
            initial_exit: invocation.exit,
        });
    }
    let read = read_attempts(&run.attempts)?;
    match NonZeroU32::new(retries) {
        None => Ok(Execution {
            exit: combine_initial_exits(project_runs),
            outputs: RunOutputs::Gleam {
                attempts: read.attempts.into_iter().map(attempt_capture).collect(),
                incomplete: BTreeMap::new(),
            },
        }),
        Some(retries) => {
            let initial = summarize_initial_attempts(&read);
            let mut evidence = RetryEvidence {
                log,
                captures: read.attempts.into_iter().map(attempt_capture).collect(),
                incomplete: BTreeMap::new(),
            };
            let exit = retry_projects(
                project_runs,
                retries,
                initial,
                &positions,
                &run.attempts,
                &mut evidence,
            )?;
            Ok(Execution {
                exit,
                outputs: RunOutputs::Gleam {
                    attempts: evidence.captures,
                    incomplete: evidence.incomplete,
                },
            })
        }
    }
}

fn attempt_capture((file, attempt): (String, AttemptFile)) -> (String, GleamAttemptOutput) {
    (
        file,
        GleamAttemptOutput {
            stdout: attempt.stdout,
            stderr: attempt.stderr,
        },
    )
}

fn summarize_initial_attempts(read: &ReadAttempts) -> InitialAttempts {
    let mut recorded_cases = BTreeSet::new();
    let mut failed_cases = BTreeSet::new();
    for attempt in read.attempts.values() {
        let address = attempt.record.case.to_string();
        match native_attempt_result(&attempt.record.outcome) {
            NativeAttemptResult::Passed => {}
            NativeAttemptResult::Failed => {
                failed_cases.insert(address.clone());
            }
        }
        recorded_cases.insert(address);
    }
    InitialAttempts {
        completeness: read.completeness,
        recorded_cases,
        failed_cases,
    }
}

fn retry_projects(
    project_runs: Vec<ProjectRun<'_>>,
    retries: NonZeroU32,
    mut initial: InitialAttempts,
    positions: &Utf8Path,
    attempts_directory: &Utf8Path,
    evidence: &mut RetryEvidence,
) -> Result<RunnerExit, RunRefusal> {
    let mut project_outcomes = Vec::with_capacity(project_runs.len());
    for project_run in project_runs {
        let selected_initial =
            all_selected_cases_recorded(project_run.project, &initial.recorded_cases);
        let mut recovery = ProjectRetryRecovery::NoFailedCases;
        for (native_test, address) in &project_run.project.cases {
            if !initial.failed_cases.remove(address) {
                continue;
            }
            let retry_target = RetryCase {
                project: project_run.project,
                address,
                positions,
                attempts: attempts_directory,
            };
            match retry_case(
                &retry_target,
                retries,
                &mut evidence.log,
                &mut evidence.captures,
            )? {
                CaseRetryOutcome::Recovered => {
                    recovery = match recovery {
                        ProjectRetryRecovery::NoFailedCases
                        | ProjectRetryRecovery::AllRecovered => ProjectRetryRecovery::AllRecovered,
                        ProjectRetryRecovery::NotRecovered => ProjectRetryRecovery::NotRecovered,
                    };
                }
                CaseRetryOutcome::NotRecovered => {
                    recovery = ProjectRetryRecovery::NotRecovered;
                }
                CaseRetryOutcome::Incomplete(gap) => {
                    evidence.incomplete.insert(
                        (
                            project_run.project.directory.to_string(),
                            native_test.clone(),
                        ),
                        gap,
                    );
                    recovery = ProjectRetryRecovery::NotRecovered;
                }
            }
        }
        project_outcomes.push(RetriedProject {
            initial_exit: project_run.initial_exit,
            recovery,
            selected_initial,
        });
    }
    let coverage = match (initial.completeness, initial.failed_cases.is_empty()) {
        (AttemptReadCompleteness::AllReadable, true) => InitialFailureCoverage::Complete,
        (AttemptReadCompleteness::HasUnreadable, _)
        | (AttemptReadCompleteness::AllReadable, false) => InitialFailureCoverage::Incomplete,
    };
    Ok(project_outcomes
        .into_iter()
        .fold(RunnerExit::Code { code: 0 }, |exit, project| {
            combine_exit(exit, effective_project_exit(project, coverage))
        }))
}

fn all_selected_cases_recorded(
    project: &Project,
    recorded_initial: &BTreeSet<String>,
) -> SelectedInitialAttempts {
    for candidate in project.evidence.selected_scenario_cases() {
        let Some(address) = project.cases.get(candidate.native_test) else {
            return SelectedInitialAttempts::Missing;
        };
        if !recorded_initial.contains(address) {
            return SelectedInitialAttempts::Missing;
        }
    }
    SelectedInitialAttempts::AllRecorded
}

fn effective_project_exit(project: RetriedProject, coverage: InitialFailureCoverage) -> RunnerExit {
    match (
        project.initial_exit,
        project.recovery,
        project.selected_initial,
        coverage,
    ) {
        (
            RunnerExit::Code { code },
            ProjectRetryRecovery::AllRecovered,
            SelectedInitialAttempts::AllRecorded,
            InitialFailureCoverage::Complete,
        ) if code != 0 => RunnerExit::Code { code: 0 },
        (
            exit @ (RunnerExit::Code { .. } | RunnerExit::Signal { .. }),
            ProjectRetryRecovery::NoFailedCases
            | ProjectRetryRecovery::AllRecovered
            | ProjectRetryRecovery::NotRecovered,
            SelectedInitialAttempts::AllRecorded | SelectedInitialAttempts::Missing,
            InitialFailureCoverage::Complete | InitialFailureCoverage::Incomplete,
        ) => exit,
    }
}

fn combine_initial_exits(project_runs: Vec<ProjectRun<'_>>) -> RunnerExit {
    project_runs
        .into_iter()
        .fold(RunnerExit::Code { code: 0 }, |exit, project_run| {
            combine_exit(exit, project_run.initial_exit)
        })
}

fn combine_exit(current: RunnerExit, observed: RunnerExit) -> RunnerExit {
    match (current, observed) {
        (RunnerExit::Signal { status }, RunnerExit::Code { .. } | RunnerExit::Signal { .. })
        | (RunnerExit::Code { .. }, RunnerExit::Signal { status }) => RunnerExit::Signal { status },
        (RunnerExit::Code { code: 0 }, RunnerExit::Code { code })
        | (RunnerExit::Code { code }, RunnerExit::Code { .. }) => RunnerExit::Code { code },
    }
}

struct RetryCase<'run> {
    project: &'run Project,
    address: &'run str,
    positions: &'run Utf8Path,
    attempts: &'run Utf8Path,
}

fn retry_case(
    selection: &RetryCase<'_>,
    retries: NonZeroU32,
    log: &mut OutputLog,
    captures: &mut BTreeMap<String, GleamAttemptOutput>,
) -> Result<CaseRetryOutcome, RunRefusal> {
    let mut number = NonZeroUsize::MIN;
    let mut completeness = AttemptReadCompleteness::AllReadable;
    for _ in 0..retries.get() {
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
        match receipts.completeness {
            AttemptReadCompleteness::AllReadable => {}
            AttemptReadCompleteness::HasUnreadable => {
                completeness = AttemptReadCompleteness::HasUnreadable;
            }
        }
        publish_attempts(directory, selection.attempts)?;
        let mut matching = receipts.attempts.iter().filter(|(_, receipt)| {
            receipt.record.case.to_string() == selection.address
                && receipt.record.attempt == AttemptNumber::Gleam { number }
        });
        let result = match (matching.next(), matching.next()) {
            (Some((_, receipt)), None) => native_attempt_result(&receipt.record.outcome),
            (None, None | Some(_)) | (Some(_), Some(_)) => {
                return Ok(CaseRetryOutcome::Incomplete(GleamRetryGap {
                    attempt: number,
                    exit: invocation.exit,
                    log: log.path.clone(),
                    output: String::from_utf8_lossy(&invocation.output).into_owned(),
                }));
            }
        };
        captures.extend(receipts.attempts.into_iter().map(attempt_capture));
        match result {
            NativeAttemptResult::Passed => {
                return match (invocation.exit, completeness) {
                    (RunnerExit::Code { code: 0 }, AttemptReadCompleteness::AllReadable) => {
                        Ok(CaseRetryOutcome::Recovered)
                    }
                    (
                        RunnerExit::Code { .. } | RunnerExit::Signal { .. },
                        AttemptReadCompleteness::AllReadable
                        | AttemptReadCompleteness::HasUnreadable,
                    ) => Ok(CaseRetryOutcome::NotRecovered),
                };
            }
            NativeAttemptResult::Failed => {}
        }
    }
    Ok(CaseRetryOutcome::NotRecovered)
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

fn read_attempts(directory: &Utf8Path) -> Result<ReadAttempts, GleamRunRefusal> {
    let mut attempts = BTreeMap::new();
    let mut completeness = AttemptReadCompleteness::AllReadable;
    for file in attempt_files(directory)? {
        // The shared join keeps the error for a record it cannot read.
        let Ok(input) = File::open(directory.join(&file)) else {
            completeness = AttemptReadCompleteness::HasUnreadable;
            continue;
        };
        let Ok(attempt) = serde_json::from_reader(BufReader::new(input)) else {
            completeness = AttemptReadCompleteness::HasUnreadable;
            continue;
        };
        attempts.insert(file, attempt);
    }
    Ok(ReadAttempts {
        attempts,
        completeness,
    })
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
