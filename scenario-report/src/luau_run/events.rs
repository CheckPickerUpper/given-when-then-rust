//! Read the facts the Luau runner printed from Lune, one marked JSON line each, and give
//! every unmarked line to the case that was running when it was printed.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::num::{NonZeroU32, NonZeroUsize};

use camino::{Utf8Path, Utf8PathBuf};
use given_when_then::expectation::AssertionPolarity;
use jiff::Timestamp;
use serde::{Deserialize, Deserializer};
use thiserror::Error;

use super::kit_matchers::KitMatcherId;
use crate::native_case_events::{
    CaseEvents, CaseEvidence, CaseVerdict, NativeEventRefusal, TerminalEvent,
};

#[derive(Deserialize)]
struct LuauEvent {
    time: Timestamp,
    #[serde(flatten)]
    action: LuauAction,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum LuauAction {
    /// Attempt `attempt` of the case starts; a retry starts the case again from its first step.
    Run {
        case: String,
        attempt: NonZeroUsize,
    },
    Step {
        case: String,
        step: String,
    },
    /// A line the case's code printed with `print` or `warn`, or the kit wrote at a level.
    Output {
        case: String,
        level: OutputLevel,
        text: String,
    },
    /// A required check that failed in `step`.
    Check {
        case: String,
        step: String,
        #[serde(flatten)]
        check: LuauJudgedCheck,
    },
    Finish {
        case: String,
        elapsed: f64,
        result: LuauResult,
    },
    /// The kit's flaky policy judged a case that passed on a retry.
    Flaky {
        case: String,
        verdict: FlakyVerdict,
    },
    /// `step` is left out when the case had not entered its first step.
    Interrupt {
        case: String,
        step: Option<String>,
        reason: LuauInterruptReason,
        stack: LuauStack,
    },
    /// A scenario module raised while it loaded; none of its cases ran.
    LoadFailed {
        module: String,
        message: String,
    },
}

/// The level a case's output line was written at.
#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum OutputLevel {
    Print,
    Warn,
    Error,
}

/// What the kit's flaky policy made of a case that failed and then passed.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FlakyVerdict {
    Accepted,
    Rejected,
}

/// One call that led to a failed check: the project file its chunk was built from, when the host
/// knows one, and the compiled line.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LuauCaller {
    pub(super) file: Option<Utf8PathBuf>,
    pub(super) line: NonZeroU32,
}

/// Why the run stopped a case before its end.
#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum LuauInterruptReason {
    TimedOut { seconds: NonZeroU32 },
}

/// The stopped case's stack: read from its waiting thread, a thread with no Luau frame, or none,
/// because the case never yielded and the run ended Lune `grace_seconds` after its time limit.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum LuauStack {
    Read {
        frames: Vec<LuauFrame>,
        omitted_frames: usize,
    },
    NoLuauFrames,
    NeverYielded {
        grace_seconds: NonZeroU32,
    },
}

/// One frame of the stopped case's thread, innermost first.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LuauFrame {
    /// The project file the frame's chunk was built from, when the host knows one.
    pub(super) file: Option<Utf8PathBuf>,
    pub(super) line: NonZeroU32,
    pub(super) function: String,
}

/// A case the run stopped: the step it was in, if any, on which line of the output, why, and its
/// stack.
pub(super) struct LuauInterruption {
    pub(super) step: Option<String>,
    pub(super) line: usize,
    pub(super) reason: LuauInterruptReason,
    pub(super) stack: LuauStack,
}

/// A judged check, as judged, at `line` of the compiled chunk built from `file`, with the calls
/// that led to it; `file` is left out when the host knows no project file for that chunk.
#[derive(Clone, Deserialize)]
pub(super) struct LuauJudgedCheck {
    pub(super) comparison: LuauComparison,
    pub(super) file: Option<Utf8PathBuf>,
    pub(super) line: NonZeroU32,
    /// The calls that led to the matcher, innermost first, left out when the step called it.
    #[serde(default)]
    pub(super) callers: Vec<LuauCaller>,
}

/// A required check that failed: the step key it failed in and the check.
pub(super) struct LuauCheck {
    pub(super) step: String,
    pub(super) check: LuauJudgedCheck,
    /// The line of Lune's output that recorded it.
    pub(super) event_line: usize,
}

/// How the kit's runner said a case that reached its end came out. An expected-to-fail verdict
/// names the Then step that judged its check.
#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum LuauResult {
    Passed,
    Failed,
    NotYetProven {
        step: String,
        #[serde(flatten)]
        check: LuauJudgedCheck,
    },
    UnexpectedPass {
        step: String,
        #[serde(flatten)]
        check: LuauJudgedCheck,
    },
}

/// One judged assertion in the words its failure message uses.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LuauComparison {
    pub(super) matcher: KitMatcherId,
    #[serde(rename = "negated", deserialize_with = "read_polarity")]
    pub(super) polarity: AssertionPolarity,
    pub(super) expected: String,
    pub(super) received: String,
}

/// The kit records `.not` as a flag on the judged comparison.
fn read_polarity<'input, Decoder: Deserializer<'input>>(
    decoder: Decoder,
) -> Result<AssertionPolarity, Decoder::Error> {
    if bool::deserialize(decoder)? {
        return Ok(AssertionPolarity::Negated);
    }
    Ok(AssertionPolarity::Affirmed)
}

impl CaseVerdict for LuauResult {
    type Evidence = CaseEvidence;

    fn action(&self) -> &'static str {
        "finish"
    }
}

/// Why the Lune output cannot be read as case evidence.
#[derive(Debug, Error)]
pub enum LuauStreamRefusal {
    #[error("Cannot open Lune output {path}: {source}")]
    Open {
        path: Utf8PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Cannot read Lune output {path} at line {line}: {source}")]
    Read {
        path: Utf8PathBuf,
        line: usize,
        #[source]
        source: io::Error,
    },
    #[error("Cannot decode the scenario event in {path} at line {line}: {source}")]
    Decode {
        path: Utf8PathBuf,
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "{path} line {line} interrupts case {case:?}, which line {first_line} already interrupted"
    )]
    RepeatedInterruption {
        path: Utf8PathBuf,
        line: usize,
        case: String,
        first_line: usize,
    },
    #[error(
        "{path} line {line} starts attempt {observed} of case {case:?}, after {earlier} attempts"
    )]
    AttemptNumber {
        path: Utf8PathBuf,
        line: usize,
        case: String,
        observed: NonZeroUsize,
        earlier: usize,
    },
    #[error(
        "{path} line {line} starts attempt {attempt} of case {case:?} before attempt {previous} finished"
    )]
    RetryBeforeFinish {
        path: Utf8PathBuf,
        line: usize,
        case: String,
        attempt: NonZeroUsize,
        previous: usize,
    },
    #[error("{path} line {line} judges case {case:?} flaky, but it ran {attempts} attempts")]
    FlakyWithoutRetry {
        path: Utf8PathBuf,
        line: usize,
        case: String,
        attempts: usize,
    },
    #[error("{path} line {line} judges case {case:?} flaky a second time")]
    RepeatedFlaky {
        path: Utf8PathBuf,
        line: usize,
        case: String,
    },
    #[error(
        "{path} line {line} records that {module} failed to load, which line {first_line} already did"
    )]
    RepeatedLoadFailure {
        path: Utf8PathBuf,
        line: usize,
        module: String,
        first_line: usize,
    },
    #[error("Invalid scenario event in {path} at line {line} for case {case:?}: {source}")]
    Event {
        path: Utf8PathBuf,
        line: usize,
        case: String,
        #[source]
        source: Box<NativeEventRefusal>,
    },
}

/// One attempt of a case: its lifecycle and steps, ending in the kit's result, its failed checks,
/// and what it printed, line by line with each line's level.
#[derive(Default)]
pub(super) struct LuauAttempt {
    pub(super) events: CaseEvents<LuauResult>,
    pub(super) checks: Vec<LuauCheck>,
    pub(super) printed: Vec<(OutputLevel, String)>,
}

/// Every attempt of one case, oldest first, and the flaky verdict after a retry passed.
#[derive(Default)]
pub(super) struct LuauCaseAttempts {
    pub(super) earlier: Vec<LuauAttempt>,
    pub(super) latest: LuauAttempt,
    pub(super) flaky: Option<FlakyVerdict>,
}

/// A scenario module that raised while it loaded.
pub(super) struct LoadFailure {
    pub(super) message: String,
    line: usize,
}

/// Each case's attempts, the modules that failed to load, and what the run printed outside every
/// case.
pub(super) struct LuauEvents {
    pub(super) cases: BTreeMap<String, LuauCaseAttempts>,
    pub(super) interruptions: BTreeMap<String, LuauInterruption>,
    pub(super) load_failures: BTreeMap<String, LoadFailure>,
    pub(super) run_output: String,
}

impl LuauEvents {
    pub(super) fn read(path: &Utf8Path, marker: &str) -> Result<Self, LuauStreamRefusal> {
        let file = File::open(path).map_err(|source| LuauStreamRefusal::Open {
            path: path.to_owned(),
            source,
        })?;
        let mut events = Self {
            cases: BTreeMap::new(),
            interruptions: BTreeMap::new(),
            load_failures: BTreeMap::new(),
            run_output: String::new(),
        };
        let mut running: Option<String> = None;
        for (index, text) in BufReader::new(file).lines().enumerate() {
            let line = index + 1;
            let text = text.map_err(|source| LuauStreamRefusal::Read {
                path: path.to_owned(),
                line,
                source,
            })?;
            let Some(json) = text.strip_prefix(marker) else {
                events.printed(running.as_deref(), OutputLevel::Print, text, path, line)?;
                continue;
            };
            let event: LuauEvent =
                serde_json::from_str(json).map_err(|source| LuauStreamRefusal::Decode {
                    path: path.to_owned(),
                    line,
                    source,
                })?;
            events.record(event, &mut running, path, line)?;
        }
        Ok(events)
    }

    /// Adds one marked event, printed on `line`, to its case, and sets which case is running.
    fn record(
        &mut self,
        event: LuauEvent,
        running: &mut Option<String>,
        path: &Utf8Path,
        line: usize,
    ) -> Result<(), LuauStreamRefusal> {
        let refusal = |case: &str| {
            let case = case.to_owned();
            move |source| LuauStreamRefusal::Event {
                path: path.to_owned(),
                line,
                case,
                source: Box::new(source),
            }
        };
        match event.action {
            LuauAction::Run { case, attempt } => {
                self.start_attempt(&case, attempt, path, line)?;
                let state = &mut self.latest(&case).events;
                state.start(&case, line).map_err(refusal(&case))?;
                state.bind(&case, line).map_err(refusal(&case))?;
                *running = Some(case);
            }
            LuauAction::Step { case, step } => {
                self.latest(&case)
                    .events
                    .active(&case, "step")
                    .and_then(|evidence| evidence.record_attribute(&step, line))
                    .map_err(refusal(&case))?;
            }
            LuauAction::Output { case, level, text } => {
                self.printed(Some(&case), level, text, path, line)?;
            }
            LuauAction::Check { case, step, check } => {
                let attempt = self.latest(&case);
                attempt
                    .events
                    .active(&case, "check")
                    .map_err(refusal(&case))?;
                attempt.checks.push(LuauCheck {
                    step,
                    check,
                    event_line: line,
                });
            }
            LuauAction::Finish {
                case,
                elapsed,
                result,
            } => {
                let terminal = TerminalEvent::Result {
                    result,
                    time: Some(event.time),
                    elapsed,
                };
                self.latest(&case)
                    .events
                    .finish(&case, terminal, line)
                    .map_err(refusal(&case))?;
                *running = None;
            }
            LuauAction::Flaky { case, verdict } => self.judge_flaky(case, verdict, path, line)?,
            LuauAction::Interrupt {
                case,
                step,
                reason,
                stack,
            } => {
                self.latest(&case)
                    .events
                    .active(&case, "interrupt")
                    .map_err(refusal(&case))?;
                let interruption = LuauInterruption {
                    step,
                    line,
                    reason,
                    stack,
                };
                self.interrupt(case, interruption, path)?;
                *running = None;
            }
            LuauAction::LoadFailed { module, message } => {
                self.load_failed(module, LoadFailure { message, line }, path)?;
            }
        }
        Ok(())
    }

    fn interrupt(
        &mut self,
        case: String,
        interruption: LuauInterruption,
        path: &Utf8Path,
    ) -> Result<(), LuauStreamRefusal> {
        let line = interruption.line;
        match self.interruptions.insert(case.clone(), interruption) {
            None => Ok(()),
            Some(first) => Err(LuauStreamRefusal::RepeatedInterruption {
                path: path.to_owned(),
                line,
                case,
                first_line: first.line,
            }),
        }
    }

    fn load_failed(
        &mut self,
        module: String,
        failure: LoadFailure,
        path: &Utf8Path,
    ) -> Result<(), LuauStreamRefusal> {
        let line = failure.line;
        match self.load_failures.insert(module.clone(), failure) {
            None => Ok(()),
            Some(first) => Err(LuauStreamRefusal::RepeatedLoadFailure {
                path: path.to_owned(),
                line,
                module,
                first_line: first.line,
            }),
        }
    }

    /// The case's latest attempt, which is empty before its first `run` event.
    fn latest(&mut self, case: &str) -> &mut LuauAttempt {
        &mut self.cases.entry(case.to_owned()).or_default().latest
    }

    /// Opens attempt `attempt` of the case: the first, or the one after an attempt that finished.
    fn start_attempt(
        &mut self,
        case: &str,
        attempt: NonZeroUsize,
        path: &Utf8Path,
        line: usize,
    ) -> Result<(), LuauStreamRefusal> {
        let attempts = self.cases.entry(case.to_owned()).or_default();
        let started = match attempts.latest.events {
            CaseEvents::Absent => 0,
            CaseEvents::Finished { .. } => attempts.earlier.len() + 1,
            CaseEvents::AwaitingBinding { .. } | CaseEvents::Started { .. } => {
                return Err(LuauStreamRefusal::RetryBeforeFinish {
                    path: path.to_owned(),
                    line,
                    case: case.to_owned(),
                    attempt,
                    previous: attempts.earlier.len() + 1,
                });
            }
        };
        if attempt.get() != started + 1 {
            return Err(LuauStreamRefusal::AttemptNumber {
                path: path.to_owned(),
                line,
                case: case.to_owned(),
                observed: attempt,
                earlier: started,
            });
        }
        if started > 0 {
            let finished = std::mem::take(&mut attempts.latest);
            attempts.earlier.push(finished);
        }
        Ok(())
    }

    fn judge_flaky(
        &mut self,
        case: String,
        verdict: FlakyVerdict,
        path: &Utf8Path,
        line: usize,
    ) -> Result<(), LuauStreamRefusal> {
        let attempts = self.cases.get_mut(&case);
        let ran = attempts
            .as_ref()
            .map_or(0, |attempts| attempts.earlier.len() + 1);
        let Some(attempts) = attempts.filter(|attempts| !attempts.earlier.is_empty()) else {
            return Err(LuauStreamRefusal::FlakyWithoutRetry {
                path: path.to_owned(),
                line,
                case,
                attempts: ran,
            });
        };
        if attempts.flaky.replace(verdict).is_some() {
            return Err(LuauStreamRefusal::RepeatedFlaky {
                path: path.to_owned(),
                line,
                case,
            });
        }
        Ok(())
    }

    fn printed(
        &mut self,
        running: Option<&str>,
        level: OutputLevel,
        text: String,
        path: &Utf8Path,
        line: usize,
    ) -> Result<(), LuauStreamRefusal> {
        let Some(case) = running.map(str::to_owned) else {
            self.run_output.push_str(&text);
            self.run_output.push('\n');
            return Ok(());
        };
        let attempt = self.latest(&case);
        attempt
            .events
            .active(&case, "output")
            .map_err(|source| LuauStreamRefusal::Event {
                path: path.to_owned(),
                line,
                case: case.clone(),
                source: Box::new(source),
            })?;
        attempt.printed.push((level, text));
        Ok(())
    }
}
