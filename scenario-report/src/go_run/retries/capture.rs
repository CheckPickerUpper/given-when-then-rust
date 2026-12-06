//! Read and verify the exact Go test invocations recorded in the retry manifest.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::num::NonZeroUsize;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Deserialize;

use super::super::capture::{CaptureDetails, GoInvocationRun, GoRun, read_run_capture};
use super::super::{
    CATALOG_FILE, GoRunRefusal, RUN_FILE, STDERR_FILE, STREAM_FILE, decode_artifact, read_artifact,
    read_go_invocations,
};
use super::{GoRetryCaptures, GoRetryHistory, GoRetryRefusal, refuse_retry};
use crate::go_catalog::GoCatalog;
use crate::go_test_events::{GoEventCase, GoEventCatalog, GoEventScope, GoTestEvents};
use crate::run_facts::GoInvocationOutcome;

const RETRY_FILE: &str = "go-retries.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetryManifest {
    schema_version: u64,
    attempts: Vec<RetryEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetryEntry {
    number: NonZeroUsize,
    case: String,
}

pub(super) struct GoRetryCapture {
    pub(super) index: NonZeroUsize,
    pub(super) number: NonZeroUsize,
    pub(super) stream: Utf8PathBuf,
    pub(super) run: GoRun,
    pub(super) execution: GoInvocationRun,
    pub(super) events: GoTestEvents,
    pub(super) stderr: String,
}

pub(in crate::go_run) fn read_go_retries(
    directory: &Utf8Path,
    retry_history: GoRetryHistory,
    initial: &GoRun,
    catalog: &GoCatalog,
    event_catalog: &GoEventCatalog<'_, '_>,
) -> Result<GoRetryCaptures, GoRunRefusal> {
    let mut captures = GoRetryCaptures {
        root: directory.to_owned(),
        cases: BTreeMap::new(),
        invocations: BTreeMap::new(),
    };
    let manifest_path = directory.join(RETRY_FILE);
    let manifest_bytes = match fs::read(&manifest_path) {
        Ok(bytes) => bytes,
        Err(source) => match retry_history {
            GoRetryHistory::IfPresent if source.kind() == io::ErrorKind::NotFound => {
                return Ok(captures);
            }
            GoRetryHistory::IfPresent | GoRetryHistory::Required => {
                return Err(GoRunRefusal::Read {
                    path: manifest_path,
                    source,
                });
            }
        },
    };
    let manifest: RetryManifest = decode_artifact(&manifest_path, &manifest_bytes)?;
    if manifest.schema_version != 1 {
        return Err(refuse_retry(GoRetryRefusal::Version {
            path: manifest_path,
            version: manifest.schema_version,
        }));
    }
    let source = RetryCaptureSource {
        directory,
        initial,
        catalog,
        event_catalog,
    };
    for (index, entry) in manifest.attempts.into_iter().enumerate() {
        let index = NonZeroUsize::MIN.saturating_add(index);
        let Some(native) = event_catalog.case(&entry.case) else {
            return Err(refuse_retry(GoRetryRefusal::UnknownCase {
                path: manifest_path,
                case: entry.case,
                index,
            }));
        };
        let attempts = captures.cases.entry(entry.case.clone()).or_default();
        let expected = NonZeroUsize::MIN.saturating_add(attempts.len() + 1);
        if entry.number != expected {
            return Err(refuse_retry(GoRetryRefusal::Number {
                path: manifest_path,
                case: entry.case,
                expected,
                observed: entry.number,
            }));
        }
        attempts.push(read_retry_capture(&source, &entry, native, index)?);
    }
    Ok(captures)
}

struct RetryCaptureSource<'run, 'tests, 'catalog> {
    directory: &'run Utf8Path,
    initial: &'run GoRun,
    catalog: &'catalog GoCatalog,
    event_catalog: &'run GoEventCatalog<'tests, 'catalog>,
}

fn read_retry_capture(
    source: &RetryCaptureSource<'_, '_, '_>,
    entry: &RetryEntry,
    native: GoEventCase<'_>,
    index: NonZeroUsize,
) -> Result<GoRetryCapture, GoRunRefusal> {
    let relative = Utf8Path::new("retries").join(index.to_string());
    let directory = source.directory.join(&relative);
    let metadata_path = directory.join(RUN_FILE);
    let missing_selection = || {
        refuse_retry(GoRetryRefusal::MissingExactSelection {
            path: metadata_path.clone(),
            case: entry.case.clone(),
        })
    };
    let (run, capture) = read_run_capture(&metadata_path)?;
    let CaptureDetails::Invocations(capture) = capture else {
        return Err(missing_selection());
    };
    check_retry_options(&metadata_path, source.initial, &run)?;
    let execution = read_go_invocations(
        capture,
        source.catalog,
        &run,
        &directory,
        &source.directory.join(CATALOG_FILE),
    )?;
    let (Some(selected), [invocation]) = (
        execution.selection.exact_case(),
        execution.invocations.as_slice(),
    ) else {
        return Err(missing_selection());
    };
    let selected = selected.to_string();
    if selected != entry.case {
        return Err(refuse_retry(GoRetryRefusal::Selection {
            path: metadata_path,
            expected: entry.case.clone(),
            selected,
        }));
    }
    check_retry_arguments(
        &metadata_path,
        &invocation.arguments,
        native,
        source.initial,
    )?;
    let stream = relative.join(STREAM_FILE);
    let stream_path = directory.join(STREAM_FILE);
    let stderr_path = directory.join(STDERR_FILE);
    match &invocation.outcome {
        GoInvocationOutcome::CouldNotStart { .. } => {
            require_empty_output(&stream_path)?;
            require_empty_output(&stderr_path)?;
        }
        GoInvocationOutcome::Exited { .. } => {}
    }
    let events = GoTestEvents::read(
        &stream_path,
        source.event_catalog,
        GoEventScope::Retry(native),
    )?;
    let stderr = read_artifact(&stderr_path)?;
    Ok(GoRetryCapture {
        index,
        number: entry.number,
        stream,
        run,
        execution,
        events,
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

fn check_retry_options(
    path: &Utf8Path,
    initial: &GoRun,
    retry: &GoRun,
) -> Result<(), GoRunRefusal> {
    if retry.workspace != initial.workspace {
        return Err(refuse_retry(GoRetryRefusal::Workspace {
            path: path.to_owned(),
            expected: initial.workspace.clone(),
            found: retry.workspace.clone(),
        }));
    }
    if retry.packages != initial.packages {
        return Err(refuse_retry(GoRetryRefusal::PackagePatterns {
            path: path.to_owned(),
            expected: initial.packages.clone(),
            found: retry.packages.clone(),
        }));
    }
    if retry.tags != initial.tags || retry.skip_policy != initial.skip_policy {
        return Err(refuse_retry(GoRetryRefusal::RunOptions {
            path: path.to_owned(),
            expected_tags: initial.tags.clone(),
            found_tags: retry.tags.clone(),
            expected_skip: initial.skip_policy,
            found_skip: retry.skip_policy,
        }));
    }
    Ok(())
}

fn check_retry_arguments(
    path: &Utf8Path,
    recorded: &[String],
    native: GoEventCase<'_>,
    initial: &GoRun,
) -> Result<(), GoRunRefusal> {
    let mut expected = vec!["test".to_owned(), "-json".to_owned()];
    if !initial.tags.is_empty() {
        expected.push(format!("-tags={}", initial.tags));
    }
    expected.push(exact_run_argument(native.test));
    expected.extend(["-skip=", "-list=", "-c=false", "-n=false"].map(str::to_owned));
    if native.package == "command-line-arguments"
        && !initial.packages.is_empty()
        && initial
            .packages
            .iter()
            .all(|file| Utf8Path::new(file).extension() == Some("go"))
    {
        expected.extend(initial.packages.iter().cloned());
    } else {
        expected.push(native.package.to_owned());
    }
    expected.extend(["-args", "--"].map(str::to_owned));
    if recorded != expected {
        return Err(refuse_retry(GoRetryRefusal::Arguments {
            path: path.to_owned(),
            expected,
            recorded: recorded.to_vec(),
        }));
    }
    Ok(())
}

fn exact_run_argument(test: &str) -> String {
    let mut argument = String::from("-run=");
    for (index, component) in test.split('/').enumerate() {
        if index > 0 {
            argument.push('/');
        }
        argument.push('^');
        for character in component.chars() {
            if r"\.+*?()|[]{}^$".contains(character) {
                argument.push('\\');
            }
            argument.push(character);
        }
        argument.push('$');
    }
    argument
}

fn require_empty_output(path: &Utf8Path) -> Result<(), GoRunRefusal> {
    let bytes = fs::metadata(path)
        .map_err(|source| GoRunRefusal::Read {
            path: path.to_owned(),
            source,
        })?
        .len();
    if bytes != 0 {
        return Err(refuse_retry(GoRetryRefusal::OutputBeforeStart {
            path: path.to_owned(),
            bytes,
        }));
    }
    Ok(())
}
