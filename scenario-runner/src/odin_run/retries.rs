//! Run a failed Odin example again in its original test binary, without its sibling rows.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::BufReader;
use std::num::NonZeroUsize;
use std::process::Output;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_run::{ScenarioCase, ScenarioRecord};
use given_when_then::{JsonDirectoryEntry, json_directory_entries};
use given_when_then_report::{
    BinaryEvidence, NativeAttemptResult, OdinRetryGap, OdinRetryIssue, RunOutputs, RunnerExit,
    SelectedScenarioCase, native_attempt_result,
};

use super::OdinRunRefusal;
use super::package::{self, OdinPackage};
use crate::run_directory::RunDirectory;
use crate::run_refusal::{RunRefusal, runner_exit};

type AttemptNumbers = BTreeMap<Utf8PathBuf, NonZeroUsize>;
type InitialAttempts = BTreeMap<ScenarioCase<String>, Vec<RecordedVerdict>>;

struct RecordedVerdict {
    file: Utf8PathBuf,
    result: NativeAttemptResult,
}

enum RetryCompletion {
    Finished,
    Unverified(OdinRetryGap),
}

pub(super) fn retry_failures(
    packages: &[OdinPackage],
    run: &RunDirectory,
    retries: u32,
) -> Result<RunOutputs, RunRefusal> {
    let mut numbers = AttemptNumbers::new();
    let mut incomplete = BTreeMap::new();
    if retries > 0 {
        let initial = initial_attempts(&run.attempts)?;
        for package in packages {
            for candidate in package
                .evidence
                .iter()
                .flat_map(BinaryEvidence::selected_scenario_cases)
            {
                let case = ScenarioCase::from(candidate.case);
                let Some([first]) = initial.get(&case).map(Vec::as_slice) else {
                    continue;
                };
                if first.result == NativeAttemptResult::Failed {
                    numbers.insert(first.file.clone(), NonZeroUsize::MIN);
                    if let RetryCompletion::Unverified(gap) =
                        retry_case(package, &candidate, run, retries, &mut numbers)?
                    {
                        incomplete.insert(case, gap);
                    }
                }
            }
        }
    }
    Ok(RunOutputs::Odin {
        directory: run.root.clone(),
        numbers,
        incomplete,
    })
}

fn initial_attempts(directory: &Utf8Path) -> Result<InitialAttempts, OdinRunRefusal> {
    let mut attempts = InitialAttempts::new();
    for entry in attempt_files(directory)? {
        // Leave unreadable initial records in place for the shared join to report.
        if let JsonDirectoryEntry::File(file) = entry
            && let Ok(record) = read_attempt(directory, &file)
        {
            attempts
                .entry(record.case)
                .or_default()
                .push(RecordedVerdict {
                    file,
                    result: native_attempt_result(&record.outcome),
                });
        }
    }
    Ok(attempts)
}

fn retry_case(
    package: &OdinPackage,
    target: &SelectedScenarioCase<'_>,
    run: &RunDirectory,
    retries: u32,
    numbers: &mut AttemptNumbers,
) -> Result<RetryCompletion, RunRefusal> {
    let mut number = NonZeroUsize::MIN;
    for _ in 0..retries {
        number = number.saturating_add(1);
        let directory = retry_directory(&run.root)?;
        let attempts = directory.join("attempts");
        fs::create_dir(&attempts).map_err(|source| OdinRunRefusal::Artifact {
            path: attempts.clone(),
            source,
        })?;
        let mut command = package.command();
        command
            .arg(format!("-tests:{}", target.native_test))
            .env("GIVEN_WHEN_THEN_CASE", target.case.to_string())
            .env("GIVEN_WHEN_THEN_RECORD_DIR", &attempts);
        let output = package::capture(package, &mut command, &directory.join("odin"))?;
        let exit = runner_exit(output.status);
        let observed = match retry_attempt(&attempts, target.case, &exit) {
            Ok(observed) => observed,
            Err(issue) => {
                let gap = write_gap(directory, number, exit, &output, issue)?;
                return Ok(RetryCompletion::Unverified(gap));
            }
        };
        let path = run.attempts.join(&observed.file);
        fs::hard_link(attempts.join(&observed.file), &path)
            .map_err(|source| OdinRunRefusal::Artifact { path, source })?;
        numbers.insert(observed.file, number);
        if observed.result == NativeAttemptResult::Passed {
            return Ok(RetryCompletion::Finished);
        }
    }
    Ok(RetryCompletion::Finished)
}

fn retry_directory(run: &Utf8Path) -> Result<Utf8PathBuf, RunRefusal> {
    let directory = tempfile::Builder::new()
        .prefix("odin-retry-")
        .tempdir_in(run)
        .map_err(|source| RunRefusal::CreateDirectory {
            directory: run.join("odin-retry-*"),
            source,
        })?
        .keep();
    Utf8PathBuf::from_path_buf(directory).map_err(|path| RunRefusal::RunDirectoryName { path })
}

fn retry_attempt(
    directory: &Utf8Path,
    expected: ScenarioCase<&str>,
    exit: &RunnerExit,
) -> Result<RecordedVerdict, OdinRetryIssue> {
    let mut entries =
        json_directory_entries(directory).map_err(|source| OdinRetryIssue::UnreadableEntry {
            message: source.to_string(),
        })?;
    let first = entry_file(entries.next().ok_or(OdinRetryIssue::Missing)?)?;
    if let Some(second) = entries.next().map(entry_file).transpose()? {
        return Err(OdinRetryIssue::ExtraAttempt { first, second });
    }
    let record = read_attempt(directory, &first)?;
    if record.case != ScenarioCase::from(expected) {
        return Err(OdinRetryIssue::DifferentCase {
            file: first,
            expected: Box::new(expected.into()),
            observed: Box::new(record.case),
        });
    }
    let result = native_attempt_result(&record.outcome);
    match (exit, result) {
        (RunnerExit::Code { code: 0 }, NativeAttemptResult::Passed) => {}
        (RunnerExit::Code { code }, NativeAttemptResult::Failed) if *code != 0 => {}
        (RunnerExit::Code { .. } | RunnerExit::Signal { .. }, saved) => {
            return Err(OdinRetryIssue::NativeDisagreement { file: first, saved });
        }
    }
    Ok(RecordedVerdict {
        file: first,
        result,
    })
}

fn attempt_files(
    directory: &Utf8Path,
) -> Result<impl Iterator<Item = JsonDirectoryEntry>, OdinRunRefusal> {
    json_directory_entries(directory).map_err(|source| OdinRunRefusal::Artifact {
        path: directory.to_owned(),
        source,
    })
}

fn entry_file(entry: JsonDirectoryEntry) -> Result<Utf8PathBuf, OdinRetryIssue> {
    match entry {
        JsonDirectoryEntry::File(file) => Ok(file),
        JsonDirectoryEntry::Unreadable(error) => Err(OdinRetryIssue::UnreadableEntry {
            message: error.to_string(),
        }),
        JsonDirectoryEntry::NonUtf8Name(name) => Err(OdinRetryIssue::NonUtf8Name { name }),
    }
}

fn read_attempt(
    directory: &Utf8Path,
    file: &Utf8Path,
) -> Result<ScenarioRecord<String>, OdinRetryIssue> {
    let path = directory.join(file);
    let input = File::open(&path).map_err(|source| OdinRetryIssue::UnreadableFile {
        file: path.clone(),
        message: source.to_string(),
    })?;
    serde_json::from_reader(BufReader::new(input)).map_err(|source| {
        OdinRetryIssue::UnreadableFile {
            file: path,
            message: source.to_string(),
        }
    })
}

fn write_gap(
    directory: Utf8PathBuf,
    attempt: NonZeroUsize,
    exit: RunnerExit,
    output: &Output,
    issue: OdinRetryIssue,
) -> Result<OdinRetryGap, OdinRunRefusal> {
    let log = directory.join("odin.log");
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    package::write_artifact(&log, text.as_bytes())?;
    Ok(OdinRetryGap {
        attempt,
        exit,
        directory,
        log,
        output: text,
        issue,
    })
}
