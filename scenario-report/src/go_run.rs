//! Import the four files written by `gwt test` into the report used by both renderers.

mod capture;
mod filter_capture;
mod retries;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::scenario_catalog::{Feature, FeatureSection, ScenarioRun, ScenarioSteps};
use given_when_then::scenario_run::{
    AttemptNumber, AttemptOutcome, NativeAssertion, NativeFailure, NativeStepTrace, RecordedStep,
    ScenarioCase, ScenarioRecord,
};
use serde::de::DeserializeOwned;
use thiserror::Error;

use self::capture::{
    CaptureDetails, GoInvocationCaptureRefusal, GoInvocationRun, GoRun, InvocationCapture,
    NativeCapture, read_invocation_capture, read_run_capture,
};
pub use self::retries::GoRetryHistory;
use self::retries::{GoRetryCaptures, GoRetryRefusal, read_go_retries};
use super::attempt_records::{AttemptSequence, SavedAttempt};
use super::case_join::{
    CaseJoin, RecordedStart, StepInterruption, incomplete, join_case, unfinished,
};
use super::code_frame::FramedPosition;
use super::go_assertions::{
    CheckedGoAssertions, GoAssertionOutcome, GoAssertionRefusal, GoAssertionSource, GoAssertions,
    GoMarkedCaseEnd,
};
use super::go_case_evidence::{GoCaseEvidence, GoVerdict};
use super::go_catalog::{
    GoCatalog, GoCatalogRefusal, GoCatalogWire, GoFeature, GoRule, GoScenario, GoScenarioBody,
    GoTests, GoWrittenScenario, native_name,
};
use super::go_interrupted_step::{BoundGoInterruption, GoInterruptionEnd, GoInterruptionRefusal};
use super::go_test_events::{
    GoEventCatalog, GoEventScope, GoRuntimeObservation, GoStreamRefusal, GoTestEvents,
};
use super::native_case_events::{
    CaseEnd, CaseEvents, CaseTerminal, NativeStepsRefusal, StepEvidence,
};
use super::native_catalog::{NativeCases, NativeExample, step_sentences};
use super::report_settings::ReportSettings;
use super::run_facts::{
    DiscoveryEvidence, GoInvocationOutcome, GoInvocationScope, GoInvocationSelection, GoRunContext,
    GoRunOutput, GoRunScope, GoSelection, GoSkipPolicy, GoTestAssertions, RunFacts, RunIdentity,
    RunScope, TestRunner,
};
use super::run_provenance::{RunObservation, SourceProvenance};
use super::run_report::{
    CaseOutcome, IncompleteReason, InterruptionCause, RecordedAttempt, RecordedAttempts,
    ReportCase, ReportCases, ReportExampleCase, ReportScenario, ReportScenarioBody, RunReport,
    WrittenScenario,
};
use super::test_output::TestOutput;
use super::test_selection::Exclusion;

const RUN_FILE: &str = "go-run.json";
const CATALOG_FILE: &str = "catalog.json";
const STREAM_FILE: &str = "go-test.jsonl";
const STDERR_FILE: &str = "go-test.stderr";

enum GoExecution {
    Native(NativeCapture),
    Invocations(GoInvocationRun),
}

impl GoSelection {
    pub(super) fn includes(&self, case: ScenarioCase<&str>) -> bool {
        match (self, case) {
            (Self::All, _) => true,
            (
                Self::Case {
                    behavior: selected_behavior,
                    key: selected_key,
                },
                ScenarioCase::Example { behavior, key },
            ) => behavior == selected_behavior && key == selected_key,
            (Self::Case { .. }, ScenarioCase::Single { .. }) => false,
        }
    }
}

/// Why the evidence saved by `gwt test` could not establish a report.
#[derive(Debug, Error)]
pub enum GoRunRefusal {
    #[error(transparent)]
    Retry(#[from] Box<GoRetryRefusal>),
    #[error("Cannot read Go run artifact {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot decode Go run artifact {path}: {source}")]
    Decode {
        path: Utf8PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "Go run artifact {path} uses schema version {version}. This renderer reads versions 1 and 2."
    )]
    Version { path: Utf8PathBuf, version: u64 },
    #[error("Go run artifact {path} has {field:?}, which is outside schema version {version}")]
    VersionField {
        path: Utf8PathBuf,
        version: u64,
        field: &'static str,
    },
    #[error("Go run artifact {path} has a non-absolute workspace {workspace:?}")]
    Workspace {
        path: Utf8PathBuf,
        workspace: Utf8PathBuf,
    },
    #[error(
        "Go run artifact {path} must start its recorded go test arguments with -json, got {arguments:?}"
    )]
    Arguments {
        path: Utf8PathBuf,
        arguments: Vec<String>,
    },
    #[error("Cannot use {path:?} as a Go run directory with a name")]
    RunName { path: Utf8PathBuf },
    #[error("Invalid Go catalog {path}: {source}")]
    Catalog {
        path: Utf8PathBuf,
        #[source]
        source: Box<GoCatalogRefusal>,
    },
    #[error("Invalid Go invocation capture {path} with catalog {catalog}: {source}")]
    InvocationCapture {
        path: Utf8PathBuf,
        catalog: Utf8PathBuf,
        #[source]
        source: Box<GoInvocationCaptureRefusal>,
    },
    #[error(transparent)]
    Stream(#[from] GoStreamRefusal),
    #[error("Invalid Go assertion evidence in {path} for {test} in {package}: {source}")]
    Assertion {
        path: Utf8PathBuf,
        package: String,
        test: String,
        #[source]
        source: Box<GoAssertionRefusal>,
    },
    #[error("Invalid Go interruption evidence in {path} for {test} in {package}: {source}")]
    Interruption {
        path: Utf8PathBuf,
        package: String,
        test: String,
        #[source]
        source: Box<GoInterruptionRefusal>,
    },
    #[error("Invalid step evidence in {path} for {test} in {package}: {source}")]
    Steps {
        path: Utf8PathBuf,
        package: String,
        test: String,
        #[source]
        source: Box<GoStepsRefusal>,
    },
    #[error("Go stream {path} has native lifecycle events for {test} in {package}. {exclusion}")]
    ExcludedTestRan {
        path: Utf8PathBuf,
        package: String,
        test: String,
        exclusion: Exclusion,
    },
    #[error(
        "The Go run honors authored skips. The catalog skips {test:?} in {package:?} with reason {reason:?}. {path} records {observation}"
    )]
    AuthoredSkipConflict {
        path: Utf8PathBuf,
        package: String,
        test: String,
        reason: String,
        observation: Box<GoAuthoredExecution>,
    },
    #[error(
        "Go package {package:?} could not start ({reason}). The stream {path} contains the {observation}"
    )]
    UnstartedPackageRan {
        path: Utf8PathBuf,
        package: String,
        reason: String,
        observation: GoRuntimeObservation,
    },
}

/// Native evidence that a case executed despite the run's default skip policy.
#[derive(Debug, Error)]
pub enum GoAuthoredExecution {
    #[error("step {step} reporting {action:?} on line {line}")]
    Step {
        step: RecordedStep,
        action: &'static str,
        line: usize,
    },
    #[error("the native verdict {action:?} on line {line}")]
    Terminal { action: &'static str, line: usize },
}

/// Why the Go test stream disagrees with its scenario's declared steps.
#[derive(Debug, Error)]
pub enum GoStepsRefusal {
    #[error(transparent)]
    Native(#[from] NativeStepsRefusal),
    #[error(
        "Go reported {action} on line {terminal_line} after {step} reported a failure on line {failure_line}"
    )]
    ConflictingTerminal {
        action: &'static str,
        step: RecordedStep,
        failure_line: usize,
        terminal_line: usize,
    },
}

fn check_authored_skip<'catalog>(
    path: &Utf8Path,
    declaration: GoCaseDeclaration<'catalog>,
    test: &str,
    policy: GoSkipPolicy,
    events: &CaseEvents<GoVerdict>,
) -> Result<Option<&'catalog str>, GoRunRefusal> {
    let GoCaseDeclaration { package, scenario } = declaration;
    let reason = match (&scenario.run, policy) {
        (ScenarioRun::Skipped { reason }, GoSkipPolicy::RespectAuthored) => reason.as_str(),
        (ScenarioRun::Runs, GoSkipPolicy::RespectAuthored | GoSkipPolicy::IncludeAuthored)
        | (ScenarioRun::Skipped { .. }, GoSkipPolicy::IncludeAuthored) => return Ok(None),
    };
    let (evidence, terminal) = match events {
        CaseEvents::Absent | CaseEvents::AwaitingBinding { .. } => return Ok(Some(reason)),
        CaseEvents::Started { evidence, .. } => (evidence, None),
        CaseEvents::Finished {
            evidence,
            terminal,
            line,
            ..
        } => (evidence, Some((terminal, *line))),
    };
    let observation = match (evidence.native.first_step_attribute(), terminal) {
        (Some(attribute), _) => GoAuthoredExecution::Step {
            step: attribute.step,
            action: attribute.action(),
            line: attribute.line,
        },
        (None, Some((terminal @ CaseTerminal::Result(_), line))) => GoAuthoredExecution::Terminal {
            action: terminal.action(),
            line,
        },
        (None, None | Some((CaseTerminal::Skip, _))) => return Ok(Some(reason)),
    };
    Err(GoRunRefusal::AuthoredSkipConflict {
        path: path.to_owned(),
        package: package.to_owned(),
        test: test.to_owned(),
        reason: reason.to_owned(),
        observation: Box::new(observation),
    })
}

/// A directory saved by `gwt test` with the run metadata read before the catalog and events.
pub struct GoRunDirectory {
    directory: Utf8PathBuf,
    id: String,
    run: GoRun,
    capture: CaptureDetails,
}

/// Reads the run metadata, including the absolute path to the workspace it tested.
///
/// # Errors
/// Returns the artifact and cause if the run metadata is unreadable or invalid.
pub fn read_go_run_directory(directory: &Utf8Path) -> Result<GoRunDirectory, GoRunRefusal> {
    let id = directory.file_name().ok_or_else(|| GoRunRefusal::RunName {
        path: directory.to_owned(),
    })?;
    let (run, capture) = read_run_capture(&directory.join(RUN_FILE))?;
    Ok(GoRunDirectory {
        directory: directory.to_owned(),
        id: id.to_owned(),
        run,
        capture,
    })
}

impl GoRunDirectory {
    /// The absolute directory of the workspace the run tested.
    #[must_use]
    pub fn workspace(&self) -> &Utf8Path {
        &self.run.workspace
    }

    /// Joins the saved run with its catalog and events under the given report settings.
    ///
    /// # Errors
    /// Returns the artifact and cause if the catalog or events are unreadable or inconsistent.
    pub fn report(self, settings: ReportSettings) -> Result<RunReport, GoRunRefusal> {
        self.report_with_retry_history(settings, GoRetryHistory::IfPresent)
    }

    /// Joins the saved run and its retry history with the given report settings.
    ///
    /// # Errors
    /// Returns the artifact and cause for invalid evidence or a missing required retry manifest.
    pub fn report_with_retry_history(
        self,
        settings: ReportSettings,
        retry_history: GoRetryHistory,
    ) -> Result<RunReport, GoRunRefusal> {
        join_go_run(self, settings, retry_history)
    }
}

/// Reads the evidence produced by `gwt test` and joins it into the usual saved report.
///
/// # Errors
/// Returns the artifact and cause if the run, catalog, or event stream is unreadable or inconsistent.
pub fn read_go_run_report(
    directory: &Utf8Path,
    settings: ReportSettings,
) -> Result<RunReport, GoRunRefusal> {
    read_go_run_directory(directory)?.report(settings)
}

fn join_go_run(
    saved: GoRunDirectory,
    settings: ReportSettings,
    retry_history: GoRetryHistory,
) -> Result<RunReport, GoRunRefusal> {
    let GoRunDirectory {
        directory,
        id,
        run,
        capture,
    } = saved;
    let catalog_path = directory.join(CATALOG_FILE);
    let catalog_wire: GoCatalogWire =
        decode_artifact(&catalog_path, &read_artifact(&catalog_path)?)?;
    let catalog = GoCatalog::try_from(catalog_wire).map_err(|source| GoRunRefusal::Catalog {
        path: catalog_path.clone(),
        source: Box::new(source),
    })?;
    let stream_path = directory.join(STREAM_FILE);
    let source_directories = package_source_directories(&catalog);
    let (execution, mut events, retries) = {
        let selection = match &capture {
            CaptureDetails::Native(native) => &native.selection,
            CaptureDetails::Invocations(_) => &GoSelection::All,
        };
        let tests = catalog
            .tests(selection)
            .map_err(|source| GoRunRefusal::Catalog {
                path: catalog_path.clone(),
                source: Box::new(source),
            })?;
        let event_catalog = GoEventCatalog::new(&tests);
        let execution = read_go_execution(capture, &catalog, &run, &directory, &catalog_path)?;
        let events = GoTestEvents::read(&stream_path, &event_catalog, GoEventScope::Initial)?;
        check_unstarted_packages(&execution, &events, &stream_path)?;
        let retries = read_go_retries(&directory, retry_history, &run, &catalog, &event_catalog)?;
        (execution, events, retries)
    };
    let mut join = GoReportJoin {
        attempt: GoCaseJoin {
            run: &run,
            selection: GoJoinSelection::from(&execution),
            events: &mut events,
            path: &stream_path,
        },
        retries,
        source_directories: &source_directories,
    };
    let (declarations, matcher_catalog) = catalog.into_report_declarations();
    let features = declarations
        .into_iter()
        .map(|feature| join.feature(feature))
        .collect::<Result<_, _>>()?;
    let retry_invocations = join.retries.into_invocations();
    let stderr = read_artifact(&directory.join(STDERR_FILE))?;
    let context = GoRunContext {
        packages: run.packages,
        tags: run.tags,
        renderer: run.renderer,
        skip_policy: run.skip_policy,
        output: go_run_output(
            events,
            String::from_utf8_lossy(&stderr).into_owned(),
            &source_directories,
        ),
        retry_invocations,
    };
    let (scope, arguments) = saved_go_scope(execution, context);
    Ok(RunReport {
        run: RunFacts {
            id,
            started_at: run.started_at,
            finished_at: run.finished_at,
            runner: TestRunner::Go,
            arguments,
            identity: RunIdentity::Recorded {
                workspace: run.workspace.into_string(),
                scope,
                manifest: super::run_facts::ManifestReplay::NotRecorded,
            },
            discovery: DiscoveryEvidence::NotRecorded,
            source: SourceProvenance {
                commit: RunObservation::NotRecorded,
                worktree: RunObservation::NotRecorded,
            },
            binaries: Vec::new(),
            exit: run.exit,
        },
        settings,
        matcher_catalog,
        features,
        unmatched_attempts: Vec::new(),
        read_issues: Vec::new(),
    })
}

fn read_go_execution(
    capture: CaptureDetails,
    catalog: &GoCatalog,
    run: &GoRun,
    directory: &Utf8Path,
    catalog_path: &Utf8Path,
) -> Result<GoExecution, GoRunRefusal> {
    match capture {
        CaptureDetails::Native(native) => Ok(GoExecution::Native(native)),
        CaptureDetails::Invocations(capture) => {
            read_go_invocations(capture, catalog, run, directory, catalog_path)
                .map(GoExecution::Invocations)
        }
    }
}

fn read_go_invocations(
    capture: InvocationCapture,
    catalog: &GoCatalog,
    run: &GoRun,
    directory: &Utf8Path,
    catalog_path: &Utf8Path,
) -> Result<GoInvocationRun, GoRunRefusal> {
    read_invocation_capture(capture, catalog, &run.exit).map_err(|source| {
        GoRunRefusal::InvocationCapture {
            path: directory.join(RUN_FILE),
            catalog: catalog_path.to_owned(),
            source: Box::new(source),
        }
    })
}

fn saved_go_scope(execution: GoExecution, context: GoRunContext) -> (RunScope, Vec<String>) {
    match execution {
        GoExecution::Native(native) => (
            RunScope::Go(Box::new(GoRunScope {
                selection: native.selection,
                context,
            })),
            native.arguments,
        ),
        GoExecution::Invocations(run) => (
            RunScope::GoInvocations(Box::new(GoInvocationScope {
                selection: run.selection,
                invocations: run.invocations,
                context,
            })),
            Vec::new(),
        ),
    }
}

fn check_unstarted_packages(
    execution: &GoExecution,
    events: &GoTestEvents,
    path: &Utf8Path,
) -> Result<(), GoRunRefusal> {
    let invocations = match execution {
        GoExecution::Native(_) => return Ok(()),
        GoExecution::Invocations(run) => &run.invocations,
    };
    for invocation in invocations {
        match (&invocation.outcome, events.runtime.get(&invocation.package)) {
            (GoInvocationOutcome::CouldNotStart { reason }, Some(observation)) => {
                return Err(GoRunRefusal::UnstartedPackageRan {
                    path: path.to_owned(),
                    package: invocation.package.clone(),
                    reason: reason.clone(),
                    observation: observation.clone(),
                });
            }
            (GoInvocationOutcome::CouldNotStart { .. }, None)
            | (GoInvocationOutcome::Exited { .. }, _) => {}
        }
    }
    Ok(())
}

fn read_artifact(path: &Utf8Path) -> Result<Vec<u8>, GoRunRefusal> {
    fs::read(path).map_err(|source| GoRunRefusal::Read {
        path: path.to_owned(),
        source,
    })
}

fn decode_artifact<Value: DeserializeOwned>(
    path: &Utf8Path,
    bytes: &[u8],
) -> Result<Value, GoRunRefusal> {
    serde_json::from_slice(bytes).map_err(|source| GoRunRefusal::Decode {
        path: path.to_owned(),
        source,
    })
}

fn go_run_output(
    events: GoTestEvents,
    stderr: String,
    source_directories: &BTreeMap<String, Option<Utf8PathBuf>>,
) -> GoRunOutput {
    GoRunOutput {
        build: events.build_output,
        test: events.package_output,
        native_assertions: detached_assertions(events.detached_assertions, source_directories),
        stderr,
    }
}

fn detached_assertions(
    assertions: GoTests<GoAssertions>,
    source_directories: &BTreeMap<String, Option<Utf8PathBuf>>,
) -> Vec<GoTestAssertions> {
    assertions
        .into_iter()
        .flat_map(|(package, tests)| {
            let directory = source_directories.get(&package).and_then(Option::as_deref);
            tests.into_iter().map(move |(test, recorded)| {
                let assertions = recorded.observations(&GoAssertionSource {
                    package: &package,
                    directory,
                });
                GoTestAssertions {
                    package: package.clone(),
                    test,
                    assertions,
                }
            })
        })
        .filter(|entry| !entry.assertions.is_empty())
        .collect()
}

fn package_source_directories(catalog: &GoCatalog) -> BTreeMap<String, Option<Utf8PathBuf>> {
    let mut directories = BTreeMap::new();
    for (_, scenario) in catalog.scenarios() {
        let directory = scenario.source_directory().map(Utf8Path::to_owned);
        directories
            .entry(scenario.package.clone())
            .and_modify(|known| {
                if *known != directory {
                    *known = None;
                }
            })
            .or_insert(directory);
    }
    directories
}

struct GoReportJoin<'run> {
    attempt: GoCaseJoin<'run>,
    retries: GoRetryCaptures,
    source_directories: &'run BTreeMap<String, Option<Utf8PathBuf>>,
}

struct GoCaseJoin<'run> {
    run: &'run GoRun,
    selection: GoJoinSelection<'run>,
    events: &'run mut GoTestEvents,
    path: &'run Utf8Path,
}

#[derive(Clone, Copy)]
struct GoCaseDeclaration<'catalog> {
    package: &'catalog str,
    scenario: &'catalog GoWrittenScenario,
}

enum GoJoinSelection<'run> {
    Native(&'run GoSelection),
    Invocations {
        cases: GoInvocationCases<'run>,
        invocations: BTreeMap<&'run str, &'run GoInvocationOutcome>,
    },
}

enum GoInvocationCases<'run> {
    Exact(ScenarioCase<&'run str>),
    Filters(BTreeSet<ScenarioCase<&'run str>>),
}

impl<'run> From<&'run GoExecution> for GoJoinSelection<'run> {
    fn from(execution: &'run GoExecution) -> Self {
        match execution {
            GoExecution::Native(native) => Self::Native(&native.selection),
            GoExecution::Invocations(run) => Self::from(run),
        }
    }
}

impl<'run> From<&'run GoInvocationRun> for GoJoinSelection<'run> {
    fn from(run: &'run GoInvocationRun) -> Self {
        Self::Invocations {
            cases: match &run.selection {
                GoInvocationSelection::Single { behavior } => {
                    GoInvocationCases::Exact(ScenarioCase::Single { behavior })
                }
                GoInvocationSelection::Case { behavior, key } => {
                    GoInvocationCases::Exact(ScenarioCase::Example { behavior, key })
                }
                GoInvocationSelection::Filters { cases, .. } => GoInvocationCases::Filters(
                    cases
                        .iter()
                        .map(super::run_facts::GoSelectedCase::case)
                        .collect(),
                ),
            },
            invocations: run
                .invocations
                .iter()
                .map(|invocation| (invocation.package.as_str(), &invocation.outcome))
                .collect(),
        }
    }
}

fn excluded_go_case(
    selection: &GoJoinSelection<'_>,
    case: ScenarioCase<&str>,
) -> Option<Exclusion> {
    match selection {
        GoJoinSelection::Native(selection) if !selection.includes(case) => {
            Some(Exclusion::GoCaseSelection)
        }
        GoJoinSelection::Invocations {
            cases: GoInvocationCases::Exact(selected),
            ..
        } if case != *selected => Some(Exclusion::GoCaseSelection),
        GoJoinSelection::Invocations {
            cases: GoInvocationCases::Filters(cases),
            ..
        } if !cases.contains(&case) => Some(Exclusion::ScenarioFilter),
        GoJoinSelection::Native(_) | GoJoinSelection::Invocations { .. } => None,
    }
}

fn package_start_refusal<'run>(
    selection: &GoJoinSelection<'run>,
    package: &str,
) -> Option<&'run str> {
    match selection {
        GoJoinSelection::Native(_) => None,
        GoJoinSelection::Invocations { invocations, .. } => match invocations.get(package) {
            Some(GoInvocationOutcome::CouldNotStart { reason }) => Some(reason.as_str()),
            Some(GoInvocationOutcome::Exited { .. }) | None => None,
        },
    }
}

impl GoReportJoin<'_> {
    fn feature(&mut self, feature: GoFeature) -> Result<Feature<ReportScenario>, GoRunRefusal> {
        let mut sections = feature
            .scenarios
            .into_iter()
            .map(|scenario| {
                self.scenario(scenario)
                    .map(|scenario| FeatureSection::Scenario { scenario })
            })
            .collect::<Result<Vec<_>, _>>()?;
        for GoRule { name, scenarios } in feature.rules {
            let scenarios = scenarios
                .into_iter()
                .map(|scenario| self.scenario(scenario))
                .collect::<Result<_, _>>()?;
            sections.push(FeatureSection::Rule { name, scenarios });
        }
        Ok(Feature {
            name: feature.name,
            sections,
        })
    }

    fn scenario(&mut self, scenario: GoScenario) -> Result<ReportScenario, GoRunRefusal> {
        let body = match scenario.body {
            GoScenarioBody::ToDo => ReportScenarioBody::ToDo,
            GoScenarioBody::Written(written) => ReportScenarioBody::Written(Box::new(
                self.written_scenario(&scenario.package, &scenario.id, *written)?,
            )),
        };
        Ok(ReportScenario {
            behavior: scenario.id,
            sentence: scenario.sentence,
            tags: scenario.tags,
            body,
        })
    }

    fn written_scenario(
        &mut self,
        package: &str,
        behavior: &str,
        mut scenario: GoWrittenScenario,
    ) -> Result<WrittenScenario, GoRunRefusal> {
        let steps = step_sentences(&scenario.steps);
        let cases = match &mut scenario.cases {
            NativeCases::Single(_) => ReportCases::Single {
                case: Box::new(self.case(
                    GoCaseDeclaration {
                        package,
                        scenario: &scenario,
                    },
                    ScenarioCase::Single { behavior },
                )?),
            },
            NativeCases::Examples(examples) => {
                let examples = std::mem::take(examples);
                let declaration = GoCaseDeclaration {
                    package,
                    scenario: &scenario,
                };
                let rows = examples
                    .into_iter()
                    .map(|example| self.example(declaration, behavior, &steps, example))
                    .collect::<Result<_, _>>()?;
                ReportCases::Examples { rows }
            }
        };
        Ok(WrittenScenario {
            steps,
            run: scenario.run,
            cases,
        })
    }

    fn example(
        &mut self,
        declaration: GoCaseDeclaration<'_>,
        behavior: &str,
        steps: &ScenarioSteps,
        example: NativeExample,
    ) -> Result<ReportExampleCase, GoRunRefusal> {
        let case = self.case(
            declaration,
            ScenarioCase::Example {
                behavior,
                key: &example.key,
            },
        )?;
        let steps = example.step_sentences(steps);
        Ok(ReportExampleCase {
            key: example.key,
            values: example.input,
            steps,
            case,
        })
    }

    fn case(
        &mut self,
        declaration: GoCaseDeclaration<'_>,
        address: ScenarioCase<&str>,
    ) -> Result<ReportCase, GoRunRefusal> {
        let case = self.attempt.case(declaration, address)?;
        self.retries
            .join_case(declaration, address, case, self.source_directories)
    }
}

impl GoCaseJoin<'_> {
    fn case(
        &mut self,
        declaration: GoCaseDeclaration<'_>,
        address: ScenarioCase<&str>,
    ) -> Result<ReportCase, GoRunRefusal> {
        let native_test = native_name(&declaration.scenario.test, address);
        let evidence = self
            .events
            .cases
            .get_mut(declaration.package)
            .and_then(|cases| cases.remove(&native_test))
            .unwrap_or_default();
        let mut native_assertions = Vec::new();
        let outcome = self.outcome(
            declaration,
            address,
            &native_test,
            evidence,
            &mut native_assertions,
        )?;
        Ok(ReportCase {
            binary: declaration.package.to_owned(),
            native_test,
            outcome,
            native_assertions,
        })
    }

    fn outcome(
        &mut self,
        declaration: GoCaseDeclaration<'_>,
        case: ScenarioCase<&str>,
        test: &str,
        events: CaseEvents<GoVerdict>,
        observations: &mut Vec<NativeAssertion<FramedPosition>>,
    ) -> Result<CaseOutcome, GoRunRefusal> {
        let GoCaseDeclaration { package, scenario } = declaration;
        let events = match self.join_go_case(package, case, test, events)? {
            CaseJoin::NotRun { exclusion, record } => {
                return Ok(self.excluded_case(package, test, record, exclusion));
            }
            CaseJoin::Selected(events) => events,
        };
        if let Some(reason) = package_start_refusal(&self.selection, package) {
            return Ok(incomplete(
                IncompleteReason::GoPackageCouldNotStart {
                    package: package.to_owned(),
                    reason: reason.to_owned(),
                },
                String::new(),
            ));
        }
        let authored_skip =
            check_authored_skip(self.path, declaration, test, self.run.skip_policy, &events)?;
        let source = GoAssertionSource::for_written(package, scenario);
        match events {
            CaseEvents::Absent if self.events.parent_skipped(package, test) => {
                Ok(CaseOutcome::NotRun {
                    exclusion: Exclusion::GoParentSkip,
                })
            }
            CaseEvents::Absent => Ok(incomplete(
                IncompleteReason::NativeTestNotStarted,
                String::new(),
            )),
            CaseEvents::AwaitingBinding { run_line, evidence } => {
                self.preserve_unbound(package, test, evidence);
                Ok(incomplete(
                    IncompleteReason::NativeTestUnbound { run_line },
                    String::new(),
                ))
            }
            CaseEvents::Started {
                run_line, evidence, ..
            } => self.unfinished_case(declaration, test, evidence, run_line, &source, observations),
            CaseEvents::Finished {
                line,
                terminal,
                evidence,
                ..
            } => {
                let end = GoInterruptionEnd::Finished {
                    terminal: &terminal,
                    line,
                };
                let CheckedGoCase {
                    steps,
                    assertions,
                    output,
                    interruption,
                } = self.checked_case(declaration, test, evidence, end, &source)?;
                match terminal {
                    CaseTerminal::Skip => {
                        *observations = assertions
                            .skipped(line, &source)
                            .map_err(|cause| self.assertion_refusal(package, test, cause))?;
                        match authored_skip {
                            Some(_) => Ok(CaseOutcome::AuthoredSkipped { output }),
                            None => self.skipped(package, test, line, steps, output),
                        }
                    }
                    CaseTerminal::Result(end) => {
                        let assertion = assertions
                            .finish(end.result, line, &source)
                            .map_err(|cause| self.assertion_refusal(package, test, cause))?;
                        self.finished(
                            package,
                            case,
                            test,
                            GoFinishedEvidence {
                                end,
                                terminal_line: line,
                                steps,
                                output,
                                assertion,
                                trace: match interruption {
                                    None => NativeStepTrace::NotRecorded,
                                    Some(interruption) => {
                                        NativeStepTrace::Observed(interruption.trace)
                                    }
                                },
                            },
                            observations,
                        )
                    }
                }
            }
        }
    }

    fn unfinished_case(
        &self,
        declaration: GoCaseDeclaration<'_>,
        test: &str,
        evidence: GoCaseEvidence,
        run_line: usize,
        source: &GoAssertionSource<'_>,
        observations: &mut Vec<NativeAssertion<FramedPosition>>,
    ) -> Result<CaseOutcome, GoRunRefusal> {
        let checked = self.checked_case(
            declaration,
            test,
            evidence,
            GoInterruptionEnd::Unfinished { run_line },
            source,
        )?;
        *observations = checked.assertions.observations(source);
        let stopped = checked.interruption.map(|interruption| StepInterruption {
            step: interruption.step,
            cause: InterruptionCause::NativeRunner,
            trace: NativeStepTrace::Observed(interruption.trace),
        });
        let reason = unfinished(checked.steps.progress(), stopped);
        Ok(incomplete(reason, checked.output))
    }

    /// Joins a case to its test's events: Not run when the run's selection left it out, which a
    /// test that started contradicts.
    fn join_go_case(
        &self,
        package: &str,
        case: ScenarioCase<&str>,
        test: &str,
        events: CaseEvents<GoVerdict>,
    ) -> Result<CaseJoin<CaseEvents<GoVerdict>>, GoRunRefusal> {
        join_case(
            excluded_go_case(&self.selection, case),
            events,
            |events| match events {
                CaseEvents::Started { .. } | CaseEvents::Finished { .. } => RecordedStart::Started,
                CaseEvents::Absent | CaseEvents::AwaitingBinding { .. } => {
                    RecordedStart::NotStarted
                }
            },
        )
        .map_err(|ran| GoRunRefusal::ExcludedTestRan {
            path: self.path.to_owned(),
            package: package.to_owned(),
            test: test.to_owned(),
            exclusion: ran.exclusion,
        })
    }

    /// A case the run left out: Not run, keeping the output of a test that wrote evidence before
    /// it was bound to a case.
    fn excluded_case(
        &mut self,
        package: &str,
        test: &str,
        events: CaseEvents<GoVerdict>,
        exclusion: Exclusion,
    ) -> CaseOutcome {
        match events {
            CaseEvents::AwaitingBinding { evidence, .. } => {
                self.preserve_unbound(package, test, evidence);
            }
            CaseEvents::Absent | CaseEvents::Started { .. } | CaseEvents::Finished { .. } => {}
        }
        CaseOutcome::NotRun { exclusion }
    }

    fn preserve_unbound(&mut self, package: &str, test: &str, evidence: GoCaseEvidence) {
        self.events.package_output.push_str(&evidence.native.output);
        self.events
            .detached_assertions
            .entry(package.to_owned())
            .or_default()
            .insert(test.to_owned(), evidence.assertions);
    }

    fn skipped(
        &self,
        package: &str,
        test: &str,
        terminal_line: usize,
        steps: StepEvidence<'_>,
        output: String,
    ) -> Result<CaseOutcome, GoRunRefusal> {
        match steps {
            StepEvidence::AllStepsPassed | StepEvidence::Unfinished(_) => {
                Ok(CaseOutcome::NativeSkipped {
                    progress: steps.progress(),
                    output,
                })
            }
            StepEvidence::Failed {
                declaration,
                line: failure_line,
            } => Err(self.step_refusal(
                package,
                test,
                GoStepsRefusal::ConflictingTerminal {
                    action: "skip",
                    step: declaration.recorded,
                    failure_line,
                    terminal_line,
                },
            )),
        }
    }

    fn checked_case<'catalog>(
        &self,
        declaration: GoCaseDeclaration<'catalog>,
        test: &str,
        evidence: GoCaseEvidence,
        end: GoInterruptionEnd<'_>,
        source: &GoAssertionSource<'_>,
    ) -> Result<CheckedGoCase<'catalog>, GoRunRefusal> {
        let GoCaseDeclaration { package, scenario } = declaration;
        let steps = evidence
            .native
            .steps(&scenario.steps)
            .map_err(|source| self.step_refusal(package, test, source.into()))?;
        let interruption = evidence
            .interruption
            .map(|interruption| interruption.bind(&steps, end, source.package, source.directory))
            .transpose()
            .map_err(|source| GoRunRefusal::Interruption {
                path: self.path.to_owned(),
                package: package.to_owned(),
                test: test.to_owned(),
                source: Box::new(source),
            })?;
        let assertion_end = match end {
            GoInterruptionEnd::Unfinished { run_line } => GoMarkedCaseEnd::Unfinished { run_line },
            GoInterruptionEnd::Finished { terminal, line } => GoMarkedCaseEnd::Finished {
                action: terminal.action(),
                line,
            },
        };
        let assertions = evidence
            .assertions
            .for_case(&scenario.steps, &steps, assertion_end)
            .map_err(|source| self.assertion_refusal(package, test, source))?;
        Ok(CheckedGoCase {
            steps,
            assertions,
            output: evidence.native.output,
            interruption,
        })
    }

    fn finished(
        &self,
        package: &str,
        case: ScenarioCase<&str>,
        test: &str,
        witness: GoFinishedEvidence<'_>,
        observations: &mut Vec<NativeAssertion<FramedPosition>>,
    ) -> Result<CaseOutcome, GoRunRefusal> {
        let GoFinishedEvidence {
            end,
            terminal_line,
            steps,
            output,
            assertion,
            trace,
        } = witness;
        let assertions = match assertion {
            GoAssertionOutcome::Confirmed(outcome) => {
                return Ok(recorded_case(case, end, output, outcome));
            }
            GoAssertionOutcome::Observations(assertions) => assertions,
        };
        let outcome = match (end.result, steps) {
            (GoVerdict::Pass, StepEvidence::AllStepsPassed) => {
                *observations = assertions;
                AttemptOutcome::Passed
            }
            (GoVerdict::Pass, StepEvidence::Unfinished(step)) => {
                *observations = assertions;
                return Ok(incomplete(
                    IncompleteReason::NativePassWithoutCompletedSteps {
                        progress: step.progress(),
                    },
                    output,
                ));
            }
            (
                GoVerdict::Pass,
                StepEvidence::Failed {
                    declaration,
                    line: failure_line,
                },
            ) => {
                return Err(self.step_refusal(
                    package,
                    test,
                    GoStepsRefusal::ConflictingTerminal {
                        action: "pass",
                        step: declaration.recorded,
                        failure_line,
                        terminal_line,
                    },
                ));
            }
            (GoVerdict::Fail, StepEvidence::Failed { declaration, .. }) => {
                let position = declaration.content.position.clone();
                AttemptOutcome::Failed {
                    failure: Box::new(NativeFailure::StepFailed {
                        step: declaration.recorded.address(),
                        declaration: FramedPosition::read(&self.run.workspace, position),
                        trace,
                        assertions,
                    }),
                }
            }
            (
                GoVerdict::Fail,
                evidence @ (StepEvidence::AllStepsPassed | StepEvidence::Unfinished(_)),
            ) => AttemptOutcome::Failed {
                failure: Box::new(NativeFailure::UnknownStep {
                    progress: evidence.progress(),
                    assertions,
                }),
            },
        };
        Ok(recorded_case(case, end, output, outcome))
    }

    fn assertion_refusal(
        &self,
        package: &str,
        test: &str,
        source: GoAssertionRefusal,
    ) -> GoRunRefusal {
        GoRunRefusal::Assertion {
            path: self.path.to_owned(),
            package: package.to_owned(),
            test: test.to_owned(),
            source: Box::new(source),
        }
    }

    fn step_refusal(&self, package: &str, test: &str, source: GoStepsRefusal) -> GoRunRefusal {
        GoRunRefusal::Steps {
            path: self.path.to_owned(),
            package: package.to_owned(),
            test: test.to_owned(),
            source: Box::new(source),
        }
    }
}

struct CheckedGoCase<'catalog> {
    steps: StepEvidence<'catalog>,
    assertions: CheckedGoAssertions,
    output: String,
    interruption: Option<BoundGoInterruption>,
}

struct GoFinishedEvidence<'catalog> {
    end: CaseEnd<GoVerdict>,
    terminal_line: usize,
    steps: StepEvidence<'catalog>,
    output: String,
    assertion: GoAssertionOutcome,
    trace: NativeStepTrace<FramedPosition>,
}

fn recorded_case(
    case: ScenarioCase<&str>,
    end: CaseEnd<GoVerdict>,
    output: String,
    outcome: AttemptOutcome<FramedPosition>,
) -> CaseOutcome {
    CaseOutcome::Ran {
        attempts: RecordedAttempts::Assigned(AttemptSequence {
            latest: RecordedAttempt {
                saved: SavedAttempt {
                    file: STREAM_FILE.into(),
                    gleam_panics: Vec::new(),
                    odin_log: None,
                    record: ScenarioRecord {
                        case: case.into(),
                        outcome,
                        attempt: AttemptNumber::Unnumbered,
                        duration: end.duration,
                        completed_at: end.completed_at,
                    },
                },
                output: TestOutput::Merged { text: output },
            },
            earlier: Vec::new(),
        }),
    }
}
