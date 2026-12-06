//! Decode Go test and build events and collect evidence for exact catalog cases.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, BufReader};

use camino::{Utf8Path, Utf8PathBuf};
use jiff::Timestamp;
use serde::{Deserialize, Deserializer};
use serde_json::Number;
use thiserror::Error;

use super::go_assertions::{
    ASSERTION_ATTRIBUTE, COMPLETION_ATTRIBUTE, GoAssertionRefusal, GoAssertions, read_completion,
};
use super::go_case_evidence::{GoEventRefusal, GoVerdict};
use super::go_catalog::{CatalogCase, GoTests};
use super::go_interrupted_step::{GoInterruptionRefusal, INTERRUPTED_STEP_ATTRIBUTE};
use super::native_case_events::{CaseEvents, TerminalEvent};

const CASE_ATTRIBUTE: &str = "given_when_then.case";
const STEP_ATTRIBUTE: &str = "given_when_then.step";

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct GoEvent {
    #[serde(default)]
    package: String,
    #[serde(default)]
    test: String,
    time: Option<Timestamp>,
    #[serde(flatten)]
    action: GoAction,
}

#[derive(Deserialize)]
#[serde(
    tag = "Action",
    rename_all = "kebab-case",
    rename_all_fields = "PascalCase"
)]
enum GoAction {
    Output {
        output: String,
        #[serde(default)]
        output_type: OutputType,
    },
    BuildOutput {
        output: String,
    },
    BuildFail,
    Attr {
        key: String,
        #[serde(default)]
        value: String,
    },
    Run,
    Pass {
        #[serde(default, deserialize_with = "read_elapsed_seconds")]
        elapsed: f64,
    },
    Fail {
        #[serde(default, deserialize_with = "read_elapsed_seconds")]
        elapsed: f64,
    },
    Skip,
    Start,
    Pause,
    Cont,
    Bench,
    Artifacts,
}

fn read_elapsed_seconds<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    let number = Number::deserialize(deserializer)?;
    number.as_f64().ok_or_else(|| {
        serde::de::Error::custom(format_args!("Cannot represent Go elapsed seconds {number}"))
    })
}

#[derive(Default, Deserialize)]
enum OutputType {
    #[default]
    #[serde(rename = "")]
    Normal,
    #[serde(rename = "frame")]
    Frame,
    #[serde(rename = "error")]
    Error,
    #[serde(rename = "error-continue")]
    ErrorContinuation,
}

#[derive(Debug, Error)]
pub enum GoStreamRefusal {
    #[error("Cannot open Go test stream {path}: {source}")]
    Open {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot read Go test stream {path} at line {line}: {source}")]
    Read {
        path: Utf8PathBuf,
        line: usize,
        #[source]
        source: io::Error,
    },
    #[error("Cannot decode Go test event in {path} at line {line}: {source}")]
    Decode {
        path: Utf8PathBuf,
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "Invalid Go test event in {path} at line {line} in package {package:?}, test {test:?}: {source}"
    )]
    Event {
        path: Utf8PathBuf,
        line: usize,
        package: String,
        test: String,
        #[source]
        source: Box<GoEventRefusal>,
    },
    #[error(
        "{path} records {observation} in Go package {package:?}. The retry selected {selected_test:?} in {selected_package:?}"
    )]
    RetryScope {
        path: Utf8PathBuf,
        observation: Box<GoRuntimeObservation>,
        package: String,
        selected_package: String,
        selected_test: String,
    },
}

pub(super) struct GoTestEvents {
    pub(super) cases: GoTests<CaseEvents<GoVerdict>>,
    pub(super) build_output: String,
    pub(super) package_output: String,
    pub(super) runtime: BTreeMap<String, GoRuntimeObservation>,
    skipped_tests: GoTests<()>,
    active_parents: GoTests<ParentRun>,
    pub(super) detached_assertions: GoTests<GoAssertions>,
}

struct ParentRun {
    run_line: usize,
    phase: ParentPhase,
}

enum ParentPhase {
    Running,
    Paused,
}

/// A Go JSON event action that establishes native activity for a package.
#[derive(Clone, Copy, Debug, strum::Display)]
#[strum(serialize_all = "kebab-case")]
pub enum GoRuntimeAction {
    Start,
    Run,
    Pause,
    Cont,
    Pass,
    Fail,
    Skip,
    Bench,
    Attr,
    Artifacts,
    Output,
}

/// The first native activity recorded for a Go test package.
#[derive(Clone, Debug)]
pub struct GoRuntimeObservation {
    pub action: GoRuntimeAction,
    pub test: String,
    pub line: usize,
}

impl fmt::Display for GoRuntimeObservation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} event on line {}", self.action, self.line)?;
        if !self.test.is_empty() {
            write!(formatter, " for test {:?}", self.test)?;
        }
        Ok(())
    }
}

fn runtime_action(action: &GoAction, test: &str) -> Option<GoRuntimeAction> {
    match (action, test) {
        (GoAction::Start, _) => Some(GoRuntimeAction::Start),
        (GoAction::Run, _) => Some(GoRuntimeAction::Run),
        (GoAction::Pause, _) => Some(GoRuntimeAction::Pause),
        (GoAction::Cont, _) => Some(GoRuntimeAction::Cont),
        (GoAction::Pass { .. }, _) => Some(GoRuntimeAction::Pass),
        (GoAction::Fail { .. }, _) => Some(GoRuntimeAction::Fail),
        (GoAction::Skip, _) => Some(GoRuntimeAction::Skip),
        (GoAction::Bench, _) => Some(GoRuntimeAction::Bench),
        (GoAction::Attr { .. }, _) => Some(GoRuntimeAction::Attr),
        (GoAction::Artifacts, _) => Some(GoRuntimeAction::Artifacts),
        (GoAction::Output { .. }, "") | (GoAction::BuildOutput { .. } | GoAction::BuildFail, _) => {
            None
        }
        (GoAction::Output { .. }, _) => Some(GoRuntimeAction::Output),
    }
}

impl GoTestEvents {
    pub(super) fn read(
        path: &Utf8Path,
        catalog: &GoEventCatalog<'_, '_>,
        scope: GoEventScope<'_>,
    ) -> Result<Self, GoStreamRefusal> {
        let input = File::open(path).map_err(|source| GoStreamRefusal::Open {
            path: path.to_owned(),
            source,
        })?;
        let mut events = Self {
            cases: BTreeMap::new(),
            build_output: String::new(),
            package_output: String::new(),
            runtime: BTreeMap::new(),
            skipped_tests: BTreeMap::new(),
            active_parents: BTreeMap::new(),
            detached_assertions: BTreeMap::new(),
        };
        for (index, line) in BufReader::new(input).lines().enumerate() {
            let line_number = index + 1;
            let line = line.map_err(|source| GoStreamRefusal::Read {
                path: path.to_owned(),
                line: line_number,
                source,
            })?;
            let event: GoEvent =
                serde_json::from_str(&line).map_err(|source| GoStreamRefusal::Decode {
                    path: path.to_owned(),
                    line: line_number,
                    source,
                })?;
            let runtime = runtime_action(&event.action, &event.test);
            match (scope, runtime) {
                (GoEventScope::Retry(selected), Some(action))
                    if event.package != selected.package
                        || (!event.test.is_empty()
                            && !same_test_branch(&event.test, selected.test)) =>
                {
                    return Err(GoStreamRefusal::RetryScope {
                        path: path.to_owned(),
                        observation: Box::new(GoRuntimeObservation {
                            action,
                            test: event.test,
                            line: line_number,
                        }),
                        selected_package: selected.package.to_owned(),
                        selected_test: selected.test.to_owned(),
                        package: event.package,
                    });
                }
                (GoEventScope::Initial | GoEventScope::Retry(_), _) => {}
            }
            events
                .record(catalog, &event, runtime, line_number)
                .map_err(|source| GoStreamRefusal::Event {
                    path: path.to_owned(),
                    line: line_number,
                    package: event.package,
                    test: event.test,
                    source: Box::new(source),
                })?;
        }
        Ok(events)
    }

    fn record(
        &mut self,
        catalog: &GoEventCatalog<'_, '_>,
        event: &GoEvent,
        runtime: Option<GoRuntimeAction>,
        line: usize,
    ) -> Result<(), GoEventRefusal> {
        let GoEvent {
            package,
            test,
            time,
            action,
        } = event;
        if let Some(action) = runtime {
            self.runtime
                .entry(package.clone())
                .or_insert_with(|| GoRuntimeObservation {
                    action,
                    test: test.clone(),
                    line,
                });
        }
        if let GoAction::Attr { key, value } = action
            && key == CASE_ATTRIBUTE
        {
            let Some(GoEventCase {
                package: expected_package,
                test: expected_test,
            }) = catalog.case(value)
            else {
                return Err(GoEventRefusal::UnknownCase {
                    address: value.clone(),
                });
            };
            if (package.as_str(), test.as_str()) != (expected_package, expected_test) {
                return Err(GoEventRefusal::CaseName {
                    address: value.clone(),
                    expected_package: expected_package.to_owned(),
                    expected_test: expected_test.to_owned(),
                });
            }
        }
        if let GoAction::Attr { key, value } = action
            && key == COMPLETION_ATTRIBUTE
        {
            return self
                .record_completion(catalog.tests, package, test, value, line)
                .map_err(|source| GoEventRefusal::Assertion(Box::new(source)));
        }
        self.record_parent_lifecycle(package, test, action, line);
        if let Some(case) = catalog.tests.get(package).and_then(|tests| tests.get(test)) {
            let evidence = self
                .cases
                .entry(package.clone())
                .or_default()
                .entry(test.clone())
                .or_default();
            return record_case(evidence, &case.address, action, *time, line);
        }
        match action {
            GoAction::Attr { key, .. } if key == INTERRUPTED_STEP_ATTRIBUTE => {
                return Err(GoEventRefusal::Interruption(Box::new(
                    GoInterruptionRefusal::OutsideCase,
                )));
            }
            GoAction::Attr { key, value } if key == ASSERTION_ATTRIBUTE => {
                self.detached_assertions
                    .entry(package.clone())
                    .or_default()
                    .entry(test.clone())
                    .or_default()
                    .record(value, line)
                    .map_err(|source| GoEventRefusal::Assertion(Box::new(source)))?;
            }
            GoAction::Output {
                output,
                output_type: OutputType::Normal | OutputType::Error | OutputType::ErrorContinuation,
            } => self.package_output.push_str(output),
            GoAction::BuildOutput { output } => self.build_output.push_str(output),
            GoAction::Skip if !test.is_empty() => {
                self.skipped_tests
                    .entry(package.clone())
                    .or_default()
                    .insert(test.clone(), ());
            }
            GoAction::Output {
                output_type: OutputType::Frame,
                ..
            }
            | GoAction::BuildFail
            | GoAction::Attr { .. }
            | GoAction::Run
            | GoAction::Pass { .. }
            | GoAction::Fail { .. }
            | GoAction::Skip
            | GoAction::Start
            | GoAction::Pause
            | GoAction::Cont
            | GoAction::Bench
            | GoAction::Artifacts => {}
        }
        Ok(())
    }

    fn record_parent_lifecycle(
        &mut self,
        package: &str,
        test: &str,
        action: &GoAction,
        line: usize,
    ) {
        if test.is_empty() || test.contains('/') {
            return;
        }
        match action {
            GoAction::Run => {
                self.active_parents
                    .entry(package.to_owned())
                    .or_default()
                    .insert(
                        test.to_owned(),
                        ParentRun {
                            run_line: line,
                            phase: ParentPhase::Running,
                        },
                    );
            }
            GoAction::Pass { .. } | GoAction::Fail { .. } | GoAction::Skip => {
                if let Some(tests) = self.active_parents.get_mut(package) {
                    tests.remove(test);
                }
            }
            GoAction::Pause => self.set_parent_phase(package, test, ParentPhase::Paused),
            GoAction::Cont => self.set_parent_phase(package, test, ParentPhase::Running),
            GoAction::Start
            | GoAction::Bench
            | GoAction::Artifacts
            | GoAction::Attr { .. }
            | GoAction::Output { .. }
            | GoAction::BuildOutput { .. }
            | GoAction::BuildFail => {}
        }
    }

    fn set_parent_phase(&mut self, package: &str, test: &str, phase: ParentPhase) {
        if let Some(parent) = self
            .active_parents
            .get_mut(package)
            .and_then(|tests| tests.get_mut(test))
        {
            parent.phase = phase;
        }
    }

    fn record_completion(
        &mut self,
        catalog: &GoTests<CatalogCase<'_>>,
        package: &str,
        reporter: &str,
        value: &str,
        line: usize,
    ) -> Result<(), GoAssertionRefusal> {
        let receipt = read_completion(value)?;
        let child = receipt.test;
        if catalog
            .get(package)
            .and_then(|members| members.get(&child))
            .is_none()
        {
            return Err(GoAssertionRefusal::UnknownReceipt { test: child });
        }
        let evidence = self
            .cases
            .get_mut(package)
            .and_then(|members| members.get_mut(&child));
        if reporter == child {
            return match evidence {
                Some(CaseEvents::Started { evidence, .. }) => {
                    evidence.assertions.record_completion_receipt(&child, line)
                }
                None
                | Some(
                    CaseEvents::Absent
                    | CaseEvents::AwaitingBinding { .. }
                    | CaseEvents::Finished { .. },
                ) => Err(GoAssertionRefusal::InactiveChildReceipt { test: child }),
            };
        }
        let Some((expected_parent, _)) = child.split_once('/') else {
            return Err(GoAssertionRefusal::UnknownReceipt { test: child });
        };
        if reporter != expected_parent {
            return Err(GoAssertionRefusal::ReceiptParent {
                expected_parent: expected_parent.to_owned(),
                test: child,
            });
        }
        let Some(ParentRun {
            run_line,
            phase: ParentPhase::Running,
        }) = self
            .active_parents
            .get(package)
            .and_then(|members| members.get(reporter))
        else {
            return Err(GoAssertionRefusal::InactiveParent { test: child });
        };
        let Some(evidence) = evidence else {
            return Err(GoAssertionRefusal::InactiveChild { test: child });
        };
        evidence.record_parent_receipt(&child, *run_line, line)
    }

    pub(super) fn parent_skipped(&self, package: &str, test: &str) -> bool {
        let Some(skips) = self.skipped_tests.get(package) else {
            return false;
        };
        test.match_indices('/').any(|(end, _)| {
            test.get(..end)
                .is_some_and(|prefix| skips.contains_key(prefix))
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum GoEventScope<'catalog> {
    Initial,
    Retry(GoEventCase<'catalog>),
}

fn same_test_branch(test: &str, selected: &str) -> bool {
    test == selected
        || test
            .strip_prefix(selected)
            .is_some_and(|suffix| suffix.starts_with('/'))
        || selected
            .strip_prefix(test)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

/// The catalog cases indexed by their native test names and by their stable case addresses.
pub(super) struct GoEventCatalog<'tests, 'catalog> {
    tests: &'tests GoTests<CatalogCase<'catalog>>,
    names: BTreeMap<&'tests str, GoEventCase<'tests>>,
}

#[derive(Clone, Copy)]
pub(super) struct GoEventCase<'tests> {
    pub(super) package: &'tests str,
    pub(super) test: &'tests str,
}

impl<'tests, 'catalog> GoEventCatalog<'tests, 'catalog> {
    pub(super) fn new(tests: &'tests GoTests<CatalogCase<'catalog>>) -> Self {
        let names = tests
            .iter()
            .flat_map(|(package, members)| {
                members
                    .iter()
                    .map(move |(test, case)| (case.address.as_str(), GoEventCase { package, test }))
            })
            .collect();
        Self { tests, names }
    }

    pub(super) fn case(&self, address: &str) -> Option<GoEventCase<'tests>> {
        self.names.get(address).copied()
    }
}

fn record_case(
    evidence: &mut CaseEvents<GoVerdict>,
    address: &str,
    action: &GoAction,
    time: Option<Timestamp>,
    line: usize,
) -> Result<(), GoEventRefusal> {
    let recorded = match action {
        GoAction::Run => evidence.start(address, line),
        GoAction::Attr { key, .. } if key == CASE_ATTRIBUTE => evidence.bind(address, line),
        GoAction::Attr { key, value } if key == STEP_ATTRIBUTE => evidence
            .active(address, "step attribute")?
            .native
            .record_attribute(value, line),
        GoAction::Attr { key, value } if key == INTERRUPTED_STEP_ATTRIBUTE => {
            return evidence
                .active(address, "interrupted step attribute")?
                .record_interruption(value, line);
        }
        GoAction::Attr { key, value } if key == ASSERTION_ATTRIBUTE => {
            return evidence
                .active(address, "assertion attribute")?
                .assertions
                .record(value, line)
                .map_err(|source| GoEventRefusal::Assertion(Box::new(source)));
        }
        GoAction::Pause => evidence.active(address, "pause").map(|_| ()),
        GoAction::Attr { .. } => {
            evidence.active(address, "test attribute")?;
            Ok(())
        }
        GoAction::Pass { elapsed } => evidence.finish(
            address,
            TerminalEvent::Result {
                result: GoVerdict::Pass,
                time,
                elapsed: *elapsed,
            },
            line,
        ),
        GoAction::Fail { elapsed } => evidence.finish(
            address,
            TerminalEvent::Result {
                result: GoVerdict::Fail,
                time,
                elapsed: *elapsed,
            },
            line,
        ),
        GoAction::Skip => evidence.finish(address, TerminalEvent::Skip, line),
        GoAction::Output {
            output,
            output_type: OutputType::Normal | OutputType::Error | OutputType::ErrorContinuation,
        } => {
            evidence
                .active(address, "output")?
                .native
                .output
                .push_str(output);
            Ok(())
        }
        GoAction::Output {
            output_type: OutputType::Frame,
            ..
        }
        | GoAction::BuildOutput { .. }
        | GoAction::BuildFail
        | GoAction::Start
        | GoAction::Cont
        | GoAction::Bench
        | GoAction::Artifacts => Ok(()),
    };
    recorded.map_err(Into::into)
}
