//! Join the catalog's cases to what Lune recorded about each of them: every attempt, its steps and
//! failed checks, the flaky verdict after a retry, an interruption, or the module that never
//! loaded.

mod source_places;

use camino::Utf8Path;
use given_when_then::expectation::{ExpectationFailure, UnexpectedPassAssertion};
use given_when_then::panic_location::{AssertionLocation, SourcePosition, StepCallSite};
use given_when_then::scenario_catalog::{Feature, FeatureSection, ScenarioRun, ScenarioSteps};
use given_when_then::scenario_run::{
    AttemptNumber, AttemptOutcome, ExpectedFailure, NativeFailure, RecordedStepPosition,
    ScenarioCase, ScenarioProgress, ScenarioRecord, StepPhase, UnexpectedPass,
};
use given_when_then_names::Tag;

use self::source_places::{CheckScope, step_call_site};
use super::catalog::{LuauFeature, LuauScenario, LuauScenarioBody};
use super::events::{
    FlakyVerdict, LuauAttempt, LuauCaseAttempts, LuauCheck, LuauComparison, LuauEvents,
    LuauInterruption, LuauJudgedCheck, LuauResult, OutputLevel,
};
use super::line_map::LineMap;
use super::{LuauRunRefusal, STREAM_FILE};
use crate::attempt_records::{
    AttemptSequence, NativeAttemptResult, SavedAttempt, native_attempt_result,
};
use crate::case_join::{CaseJoin, RecordedStart, incomplete, join_case, unfinished};
use crate::code_frame::FramedPosition;
use crate::luau_run_scope::{LuauSources, SkippedScenarios};
use crate::native_case_events::{
    CaseEnd, CaseEvents, CaseTerminal, NativeStepsRefusal, StepEvidence, read_step_address,
};
use crate::native_catalog::{NativeCases, NativeExample, NativeStep, step_sentences};
use crate::run_facts::{LuauSelection, LuauSelectionGap, SelectableCase};
use crate::run_report::{
    CaseOutcome, FlakyAttemptEvidence, IncompleteReason, RecordedAttempt, RecordedAttempts,
    ReportCase, ReportCases, ReportExampleCase, ReportScenario, ReportScenarioBody,
    WrittenScenario,
};
use crate::test_output::{FlakyPolicy, FlakyRejection, TestOutput};
use crate::test_selection::Exclusion;

pub(super) struct LuauReportJoin<'run> {
    pub(super) workspace: &'run Utf8Path,
    pub(super) sources: &'run LuauSources,
    pub(super) selection: &'run LuauSelection,
    pub(super) skipped: SkippedScenarios,
    pub(super) events: LuauEvents,
    pub(super) line_map: LineMap,
    pub(super) path: &'run Utf8Path,
}

/// The parts of a written scenario every case's join reads.
struct DeclaredScenario<'catalog> {
    feature: &'catalog str,
    module: &'catalog str,
    behavior: &'catalog str,
    tags: &'catalog [Tag],
    run: &'catalog ScenarioRun,
    steps: &'catalog ScenarioSteps<NativeStep>,
}

/// One attempt that reached its end, as the report saves it, with whether it passed.
struct JoinedAttempt {
    attempt: RecordedAttempt,
    passed: bool,
}

/// What Lune recorded about an attempt that reached its end.
struct EndedAttempt<'catalog> {
    /// The line of Lune's output that recorded the result.
    line: usize,
    end: CaseEnd<LuauResult>,
    steps: StepEvidence<'catalog, NativeStep>,
    checks: Vec<LuauCheck>,
    prints: AttemptPrints,
}

/// An ended attempt joined to its result, or one the kit says passed though a declared step never
/// finished.
enum AttemptJoin {
    Ended(JoinedAttempt),
    PassedUnfinished {
        progress: ScenarioProgress,
        prints: AttemptPrints,
    },
}

/// What one attempt printed, and the notes the join adds about lines it placed in compiled Luau.
struct AttemptPrints {
    stdout: String,
    stderr: String,
}

impl AttemptPrints {
    fn new(printed: Vec<(OutputLevel, String)>) -> Self {
        let mut prints = Self {
            stdout: String::new(),
            stderr: String::new(),
        };
        for (level, text) in printed {
            let stream = match level {
                OutputLevel::Print => &mut prints.stdout,
                OutputLevel::Warn | OutputLevel::Error => &mut prints.stderr,
            };
            stream.push_str(&text);
            stream.push('\n');
        }
        prints
    }

    fn note(&mut self, sentence: &str) {
        self.stderr.push_str(sentence);
        self.stderr.push('\n');
    }

    fn output(self) -> TestOutput {
        TestOutput::Captured {
            stdout: self.stdout,
            stderr: self.stderr,
        }
    }

    /// Both streams in one text, print lines before warn and error lines, for a case that has no
    /// finished attempt to hold them.
    fn merged(self) -> String {
        self.stdout + &self.stderr
    }
}

impl LuauReportJoin<'_> {
    pub(super) fn feature(
        &mut self,
        feature: LuauFeature,
    ) -> Result<Feature<ReportScenario>, LuauRunRefusal> {
        let name = feature.name;
        let mut sections = feature
            .scenarios
            .into_iter()
            .map(|scenario| {
                self.scenario(&name, scenario)
                    .map(|scenario| FeatureSection::Scenario { scenario })
            })
            .collect::<Result<Vec<_>, _>>()?;
        for rule in feature.rules {
            let scenarios = rule
                .scenarios
                .into_iter()
                .map(|scenario| self.scenario(&name, scenario))
                .collect::<Result<_, _>>()?;
            sections.push(FeatureSection::Rule {
                name: rule.name,
                scenarios,
            });
        }
        Ok(Feature { name, sections })
    }

    /// Refuses events for a case or a module the catalog never declared.
    pub(super) fn finish(&self) -> Result<(), LuauRunRefusal> {
        if let Some(case) = self.events.cases.keys().next() {
            return Err(LuauRunRefusal::UndeclaredCase {
                path: self.path.to_owned(),
                case: case.clone(),
            });
        }
        if let Some(module) = self.events.load_failures.keys().next() {
            return Err(LuauRunRefusal::UndeclaredModule {
                path: self.path.to_owned(),
                module: module.clone(),
            });
        }
        Ok(())
    }

    fn scenario(
        &mut self,
        feature: &str,
        scenario: LuauScenario,
    ) -> Result<ReportScenario, LuauRunRefusal> {
        let LuauScenario {
            module,
            id,
            sentence,
            tags,
            body,
            ..
        } = scenario;
        let body = match body {
            LuauScenarioBody::ToDo => ReportScenarioBody::ToDo,
            LuauScenarioBody::Written(written) => {
                let written = *written;
                let steps = step_sentences(&written.steps);
                let declared = DeclaredScenario {
                    feature,
                    module: &module,
                    behavior: &id,
                    tags: &tags,
                    run: &written.run,
                    steps: &written.steps,
                };
                let cases = match written.cases {
                    NativeCases::Single(_) => ReportCases::Single {
                        case: Box::new(
                            self.case(&declared, ScenarioCase::Single { behavior: &id })?,
                        ),
                    },
                    NativeCases::Examples(examples) => ReportCases::Examples {
                        rows: examples
                            .into_iter()
                            .map(|example| self.example(&declared, &steps, example))
                            .collect::<Result<_, _>>()?,
                    },
                };
                ReportScenarioBody::Written(Box::new(WrittenScenario {
                    steps,
                    run: written.run,
                    cases,
                }))
            }
        };
        // Every case of a module that failed to load has been joined; the failure is used up.
        self.events.load_failures.remove(&module);
        Ok(ReportScenario {
            behavior: id,
            sentence,
            tags,
            body,
        })
    }

    fn example(
        &mut self,
        declared: &DeclaredScenario<'_>,
        steps: &ScenarioSteps,
        example: NativeExample,
    ) -> Result<ReportExampleCase, LuauRunRefusal> {
        let case = self.case(
            declared,
            ScenarioCase::Example {
                behavior: declared.behavior,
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
        declared: &DeclaredScenario<'_>,
        case: ScenarioCase<&str>,
    ) -> Result<ReportCase, LuauRunRefusal> {
        let address = case.to_string();
        let attempts = self.events.cases.remove(&address);
        let interruption = self.events.interruptions.remove(&address);
        let joined = join_case(
            self.exclusion(declared, case),
            attempts,
            |attempts| match attempts {
                Some(_) => RecordedStart::Started,
                None => RecordedStart::NotStarted,
            },
        )
        .map_err(|ran| LuauRunRefusal::ExcludedCaseRan {
            path: self.path.to_owned(),
            case: address.clone(),
            exclusion: ran.exclusion,
        })?;
        let outcome = match joined {
            CaseJoin::NotRun { exclusion, .. } => CaseOutcome::NotRun { exclusion },
            CaseJoin::Selected(attempts) => {
                self.selected_outcome(declared, case, &address, attempts, interruption)?
            }
        };
        Ok(ReportCase {
            binary: declared.module.to_owned(),
            native_test: address,
            outcome,
            native_assertions: Vec::new(),
        })
    }

    /// Why the run left the case out: its module was not loaded, the author skipped it, or the
    /// selection did not take it.
    fn exclusion(
        &self,
        declared: &DeclaredScenario<'_>,
        case: ScenarioCase<&str>,
    ) -> Option<Exclusion> {
        if !self.sources.includes(declared.module) {
            return Some(Exclusion::SourceSelection);
        }
        let selectable = SelectableCase {
            feature: declared.feature,
            tags: declared.tags,
            case,
        };
        if let Some(gap) = self.selection.excludes(selectable) {
            return Some(match gap {
                LuauSelectionGap::OtherCase => Exclusion::GoCaseSelection,
                LuauSelectionGap::Filtered => Exclusion::ScenarioFilter,
            });
        }
        match (declared.run, self.skipped) {
            (ScenarioRun::Skipped { .. }, SkippedScenarios::Skip) => Some(Exclusion::Ignored),
            (ScenarioRun::Skipped { .. }, SkippedScenarios::Run) | (ScenarioRun::Runs, _) => None,
        }
    }

    fn selected_outcome(
        &self,
        declared: &DeclaredScenario<'_>,
        case: ScenarioCase<&str>,
        address: &str,
        attempts: Option<LuauCaseAttempts>,
        interruption: Option<LuauInterruption>,
    ) -> Result<CaseOutcome, LuauRunRefusal> {
        let load_failure = self.events.load_failures.get(declared.module);
        let Some(attempts) = attempts else {
            let reason = match load_failure {
                Some(failure) => IncompleteReason::ModuleLoadFailed {
                    module: declared.module.to_owned(),
                    message: failure.message.clone(),
                },
                None => IncompleteReason::NativeTestNotStarted,
            };
            return Ok(incomplete(reason, String::new()));
        };
        if load_failure.is_some() {
            return Err(LuauRunRefusal::LoadFailedCaseRan {
                path: self.path.to_owned(),
                module: declared.module.to_owned(),
                case: address.to_owned(),
            });
        }
        let LuauCaseAttempts {
            earlier,
            latest,
            flaky,
        } = attempts;
        let earlier = self.earlier_attempts(declared, case, address, earlier)?;
        let retried = !earlier.is_empty();
        let LuauAttempt {
            events,
            checks,
            printed,
        } = latest;
        let mut prints = AttemptPrints::new(printed);
        let (line, end, steps) = match events {
            CaseEvents::Absent => {
                return Ok(incomplete_attempt(
                    IncompleteReason::NativeTestNotStarted,
                    earlier,
                    prints.merged(),
                ));
            }
            CaseEvents::AwaitingBinding { evidence, .. } | CaseEvents::Started { evidence, .. } => {
                let progress = self.steps(declared, address, &evidence)?.progress();
                let stopped = match interruption {
                    None => None,
                    Some(interruption) => {
                        self.step_interruption(address, interruption, &mut prints)?
                    }
                };
                let reason = unfinished(progress, stopped);
                return Ok(incomplete_attempt(reason, earlier, prints.merged()));
            }
            CaseEvents::Finished { line, .. } if interruption.is_some() => {
                return Err(LuauRunRefusal::InterruptedCaseFinished {
                    path: self.path.to_owned(),
                    case: address.to_owned(),
                    line,
                });
            }
            CaseEvents::Finished {
                line,
                terminal,
                evidence,
                ..
            } => match terminal {
                CaseTerminal::Result(end) => (line, end, self.steps(declared, address, &evidence)?),
                CaseTerminal::Skip => {
                    return Ok(CaseOutcome::NativeSkipped {
                        progress: ScenarioProgress::AllStepsPassed,
                        output: prints.merged(),
                    });
                }
            },
        };
        let ended = EndedAttempt {
            line,
            end,
            steps,
            checks,
            prints,
        };
        let latest = match self.attempt_outcome(declared, case, address, ended)? {
            AttemptJoin::Ended(joined) => joined,
            AttemptJoin::PassedUnfinished { progress, prints } => {
                return Ok(incomplete_attempt(
                    IncompleteReason::NativePassWithoutCompletedSteps { progress },
                    earlier,
                    prints.merged(),
                ));
            }
        };
        let attempts = RecordedAttempts::Assigned(AttemptSequence {
            latest: latest.attempt,
            earlier,
        });
        self.judged(address, attempts, retried && latest.passed, flaky)
    }

    /// The case's attempts before its last one, each of which must have reached its end and
    /// failed, since the kit retries only a failed case.
    fn earlier_attempts(
        &self,
        declared: &DeclaredScenario<'_>,
        case: ScenarioCase<&str>,
        address: &str,
        earlier: Vec<LuauAttempt>,
    ) -> Result<Vec<RecordedAttempt>, LuauRunRefusal> {
        let retry_after_pass = || LuauRunRefusal::RetryAfterPass {
            path: self.path.to_owned(),
            case: address.to_owned(),
        };
        earlier
            .into_iter()
            .map(
                |attempt| match self.finished_attempt(declared, case, address, attempt)? {
                    Some(joined) if !joined.passed => Ok(joined.attempt),
                    Some(_) | None => Err(retry_after_pass()),
                },
            )
            .collect()
    }

    /// A case whose last attempt ended, as the kit's flaky policy judged it when a retry passed.
    fn judged(
        &self,
        address: &str,
        attempts: RecordedAttempts,
        passed_on_retry: bool,
        flaky: Option<FlakyVerdict>,
    ) -> Result<CaseOutcome, LuauRunRefusal> {
        match (passed_on_retry, flaky) {
            (false, None) | (true, Some(FlakyVerdict::Accepted)) => {
                Ok(CaseOutcome::Ran { attempts })
            }
            (true, Some(FlakyVerdict::Rejected)) => Ok(CaseOutcome::RejectedFlaky {
                evidence: FlakyAttemptEvidence::Ordered { attempts },
                rejection: FlakyRejection::Policy {
                    policy: FlakyPolicy::FailAfterRetry,
                },
            }),
            (true, None) => Err(LuauRunRefusal::MissingFlakyVerdict {
                path: self.path.to_owned(),
                case: address.to_owned(),
            }),
            (false, Some(_)) => Err(LuauRunRefusal::FlakyWithoutPass {
                path: self.path.to_owned(),
                case: address.to_owned(),
            }),
        }
    }

    /// An attempt before the case's last one, which must have reached its end.
    fn finished_attempt(
        &self,
        declared: &DeclaredScenario<'_>,
        case: ScenarioCase<&str>,
        address: &str,
        attempt: LuauAttempt,
    ) -> Result<Option<JoinedAttempt>, LuauRunRefusal> {
        let LuauAttempt {
            events,
            checks,
            printed,
        } = attempt;
        let CaseEvents::Finished {
            line,
            terminal: CaseTerminal::Result(end),
            evidence,
            ..
        } = events
        else {
            return Ok(None);
        };
        let ended = EndedAttempt {
            line,
            end,
            steps: self.steps(declared, address, &evidence)?,
            checks,
            prints: AttemptPrints::new(printed),
        };
        match self.attempt_outcome(declared, case, address, ended)? {
            AttemptJoin::Ended(joined) => Ok(Some(joined)),
            AttemptJoin::PassedUnfinished { .. } => Ok(None),
        }
    }

    fn steps<'catalog>(
        &self,
        declared: &DeclaredScenario<'catalog>,
        address: &str,
        evidence: &crate::native_case_events::CaseEvidence,
    ) -> Result<StepEvidence<'catalog, NativeStep>, LuauRunRefusal> {
        evidence
            .steps(declared.steps)
            .map_err(|source| LuauRunRefusal::Steps {
                path: self.path.to_owned(),
                case: address.to_owned(),
                source: Box::new(source),
            })
    }

    /// One finished attempt's outcome from the kit's result and the steps it recorded.
    fn attempt_outcome(
        &self,
        declared: &DeclaredScenario<'_>,
        case: ScenarioCase<&str>,
        address: &str,
        ended: EndedAttempt<'_>,
    ) -> Result<AttemptJoin, LuauRunRefusal> {
        let EndedAttempt {
            line,
            end,
            steps,
            checks,
            mut prints,
        } = ended;
        let conflict = |result: &'static str, progress: String| LuauRunRefusal::ConflictingResult {
            path: self.path.to_owned(),
            case: address.to_owned(),
            result,
            line,
            progress,
        };
        let outcome = match (end.result, steps) {
            (LuauResult::Passed, StepEvidence::AllStepsPassed) => AttemptOutcome::Passed,
            (LuauResult::Passed, StepEvidence::Unfinished(step)) => {
                return Ok(AttemptJoin::PassedUnfinished {
                    progress: step.progress(),
                    prints,
                });
            }
            (LuauResult::Failed, StepEvidence::Failed { declaration, .. }) => {
                let failed = self.failed_checks(
                    address,
                    checks,
                    CheckScope::Step(declaration.recorded),
                    &mut prints,
                )?;
                AttemptOutcome::Failed {
                    failure: Box::new(NativeFailure::StepFailed {
                        step: declaration.recorded.address(),
                        declaration: self.framed(declaration.content.position.clone()),
                        trace: failed.trace,
                        assertions: failed.assertions,
                    }),
                }
            }
            (
                LuauResult::Failed,
                observed @ (StepEvidence::AllStepsPassed | StepEvidence::Unfinished(_)),
            ) => AttemptOutcome::Failed {
                failure: Box::new(NativeFailure::UnknownStep {
                    progress: observed.progress(),
                    assertions: self
                        .failed_checks(address, checks, CheckScope::Case, &mut prints)?
                        .assertions,
                }),
            },
            (LuauResult::NotYetProven { step, check }, StepEvidence::AllStepsPassed) => {
                let judged = (ExpectationVerdict::NotYetProven, check);
                self.expectation_outcome(declared, (address, &step, line), judged, &mut prints)?
            }
            (LuauResult::UnexpectedPass { step, check }, StepEvidence::AllStepsPassed) => {
                let judged = (ExpectationVerdict::UnexpectedPass, check);
                self.expectation_outcome(declared, (address, &step, line), judged, &mut prints)?
            }
            (LuauResult::Passed, StepEvidence::Failed { declaration, .. }) => {
                return Err(conflict("passed", declaration.recorded.to_string()));
            }
            (
                LuauResult::NotYetProven { .. } | LuauResult::UnexpectedPass { .. },
                StepEvidence::Failed { declaration, .. },
            ) => {
                return Err(conflict(
                    "with an expected-to-fail verdict",
                    declaration.recorded.to_string(),
                ));
            }
            (
                LuauResult::NotYetProven { .. } | LuauResult::UnexpectedPass { .. },
                StepEvidence::Unfinished(step),
            ) => {
                let progress = step.progress();
                return Err(conflict(
                    "with an expected-to-fail verdict",
                    format!("{progress:?}"),
                ));
            }
        };
        let passed = native_attempt_result(&outcome) == NativeAttemptResult::Passed;
        Ok(AttemptJoin::Ended(JoinedAttempt {
            attempt: RecordedAttempt {
                saved: SavedAttempt {
                    // Named by the line of Lune's output that recorded its result, which no
                    // other attempt shares.
                    file: format!("scenario-{line}.json").into(),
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
                output: prints.output(),
            },
            passed,
        }))
    }

    /// The verdict on a case written to fail, from the finish event of `address` on `line` naming
    /// the Then step `step` that ran its check, placed at the check's matcher call.
    fn expectation_outcome(
        &self,
        declared: &DeclaredScenario<'_>,
        (address, step, line): (&str, &str, usize),
        (verdict, check): (ExpectationVerdict, LuauJudgedCheck),
        prints: &mut AttemptPrints,
    ) -> Result<AttemptOutcome<FramedPosition>, LuauRunRefusal> {
        let (step, position) = self.expectation_step(declared, address, step, line)?;
        let comparison = check.comparison.clone();
        // A check made from a chunk the host knows no project file for is placed at its Then step.
        let location = match self.placed_check(check, prints) {
            Some(placed) => AssertionLocation {
                call_site: step_call_site(&placed.callers),
                position: placed.position,
            },
            None => AssertionLocation {
                position: self.framed(position),
                call_site: StepCallSite::InStep,
            },
        };
        Ok(match verdict {
            ExpectationVerdict::NotYetProven => {
                AttemptOutcome::NotYetProven(Box::new(ExpectedFailure {
                    step,
                    failure: expectation_failure(comparison),
                    location,
                    because: None,
                }))
            }
            ExpectationVerdict::UnexpectedPass => {
                AttemptOutcome::UnexpectedPass(Box::new(UnexpectedPass {
                    step,
                    assertion: unexpected_pass_assertion(comparison),
                    location,
                    because: None,
                }))
            }
        })
    }

    /// The Then step that ran the expected-to-fail check, named by the finish event on `line`,
    /// and its declaration.
    fn expectation_step(
        &self,
        declared: &DeclaredScenario<'_>,
        address: &str,
        step: &str,
        line: usize,
    ) -> Result<(RecordedStepPosition, SourcePosition), LuauRunRefusal> {
        let refusal = |source| LuauRunRefusal::ExpectationStep {
            path: self.path.to_owned(),
            case: address.to_owned(),
            source: Box::new(source),
        };
        let recorded = read_step_address(step, step).map_err(refusal)?;
        match recorded.phase {
            StepPhase::Then => {}
            StepPhase::Given | StepPhase::When => {
                return Err(LuauRunRefusal::ExpectationOutsideThen {
                    path: self.path.to_owned(),
                    case: address.to_owned(),
                    line,
                    step: recorded,
                });
            }
        }
        let resolved = declared
            .steps
            .resolve_recorded_step(recorded)
            .map_err(|source| LuauRunRefusal::Steps {
                path: self.path.to_owned(),
                case: address.to_owned(),
                source: Box::new(NativeStepsRefusal::UnresolvedStep {
                    action: "expected-to-fail check",
                    line,
                    source,
                }),
            })?;
        Ok((recorded.position, resolved.content.position.clone()))
    }

    fn framed(&self, position: SourcePosition) -> FramedPosition {
        FramedPosition::read(self.workspace, position)
    }
}

/// What the kit decided about a case written to fail whose steps all ran.
#[derive(Clone, Copy)]
enum ExpectationVerdict {
    /// Its check failed as written, so the behavior is still unproven.
    NotYetProven,
    /// Its check passed, so the case should no longer be written to fail.
    UnexpectedPass,
}

fn expectation_failure(comparison: LuauComparison) -> ExpectationFailure {
    ExpectationFailure {
        matcher: comparison.matcher.id,
        polarity: comparison.polarity,
        expected: comparison.expected,
        received: comparison.received,
    }
}

fn unexpected_pass_assertion(comparison: LuauComparison) -> UnexpectedPassAssertion {
    let failure = expectation_failure(comparison);
    UnexpectedPassAssertion {
        matcher: failure.matcher,
        polarity: failure.polarity,
        expected: failure.expected,
        received: failure.received,
    }
}

fn incomplete_attempt(
    reason: IncompleteReason,
    mut earlier: Vec<RecordedAttempt>,
    output: String,
) -> CaseOutcome {
    match earlier.pop() {
        Some(latest) => CaseOutcome::IncompleteRetry {
            reason,
            stream: STREAM_FILE.into(),
            output,
            earlier: Box::new(AttemptSequence { latest, earlier }),
        },
        None => incomplete(reason, output),
    }
}
