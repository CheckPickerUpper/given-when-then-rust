//! Where in the source a scenario panicked or recorded an assertion and which step called it.

use std::backtrace::{Backtrace, BacktraceStatus};
use std::cell::RefCell;
use std::fmt::{self, Display};
use std::marker::PhantomData;
use std::panic::{Location, UnwindSafe};
use std::rc::Rc;
use std::sync::Once;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

use crate::expectation::{ExpectationFailure, RefusedExpectation};
use crate::panic_call_site_resolution::find_step_call_site;
use crate::scenario_run::{RecordedStep, ScenarioSource, StepLines, StepProgress};

pub use crate::panic_call_site_resolution::{
    CallSiteNotFound, CapturedFrame, CapturedSymbol, FrameFact, FrameFile, StepCallSite,
};

/// A place in a source file: the path the compiler was given, and the 1-based line and column.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SourcePosition {
    pub file: Utf8PathBuf,
    pub line: u32,
    pub column: u32,
}

impl Display for SourcePosition {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}:{}", self.file, self.line, self.column)
    }
}

impl From<&Location<'_>> for SourcePosition {
    fn from(location: &Location<'_>) -> Self {
        Self {
            file: Utf8PathBuf::from(location.file()),
            line: location.line(),
            column: location.column(),
        }
    }
}

/// Where an assertion ran in source and which step line called it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AssertionLocation<Position = SourcePosition> {
    pub position: Position,
    pub call_site: StepCallSite<Position>,
}

impl<Position> AssertionLocation<Position> {
    /// The same location with each saved position replaced by what `map` makes of it.
    pub fn map_position<Next>(
        self,
        mut map: impl FnMut(Position) -> Next,
    ) -> AssertionLocation<Next> {
        AssertionLocation {
            position: map(self.position),
            call_site: self.call_site.map_position(map),
        }
    }
}

/// Where a panic happened, or why the attempt does not know.
///
/// `Position` is the place in the source; a reader may carry more with it, such as the lines
/// around it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PanicLocation<Position = SourcePosition> {
    At {
        position: Position,
        call_site: StepCallSite<Position>,
    },
    Missing(MissingPanicLocation),
}

impl<Position> PanicLocation<Position> {
    /// The same location with each saved position replaced by what `map` makes of it.
    pub fn map_position<Next>(self, mut map: impl FnMut(Position) -> Next) -> PanicLocation<Next> {
        match self {
            Self::At {
                position,
                call_site,
            } => PanicLocation::At {
                position: map(position),
                call_site: call_site.map_position(map),
            },
            Self::Missing(reason) => PanicLocation::Missing(reason),
        }
    }
}

/// Why an attempt that panicked has no location for the panic.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum MissingPanicLocation {
    /// The hook this crate installs did not run for the panic: another panic hook replaced it, or
    /// the panic was resumed with `std::panic::resume_unwind`, which runs no hook.
    NotSeenByHook,
    /// The hook ran and the standard library gave it no location.
    MissingFromPanicInfo,
    /// The native runner observed a crash without a source position.
    NotReportedByRunner,
}

enum PanicObservation {
    At {
        position: SourcePosition,
        backtrace: backtrace::Backtrace,
    },
    Missing(MissingPanicLocation),
}

const NOT_SEEN: PanicObservation = PanicObservation::Missing(MissingPanicLocation::NotSeenByHook);

enum PanicRecording {
    Active(PanicObservation),
    MatcherCallable,
}

struct RunningScenario {
    progress: StepProgress,
    panic_recording: PanicRecording,
}

enum ActiveScenario {
    Outside,
    Running(RunningScenario),
}

pub(crate) struct FinishedScenario {
    pub(crate) progress: StepProgress,
    latest_panic: PanicObservation,
}

impl FinishedScenario {
    /// Resolves the latest observed panic against the scenario's source file and step progress.
    pub(crate) fn resolve_panic_location(self, source: ScenarioSource) -> PanicLocation {
        match self.latest_panic {
            PanicObservation::At {
                position,
                backtrace,
            } => {
                let call_site = find_step_call_site(&position, &backtrace, source, self.progress);
                PanicLocation::At {
                    position,
                    call_site,
                }
            }
            PanicObservation::Missing(reason) => PanicLocation::Missing(reason),
        }
    }
}

enum ScopeState {
    Active { previous: ActiveScenario },
    Finished,
}

/// Restores the thread's active scenario when a scenario finishes or unwinds.
#[must_use]
pub(crate) struct ScenarioBodyScope {
    state: ScopeState,
    thread: PhantomData<Rc<()>>,
}

impl ScenarioBodyScope {
    /// Exits the running scenario scope, restores the outer scope, and returns what was recorded.
    pub(crate) fn finish(mut self) -> FinishedScenario {
        let previous = match std::mem::replace(&mut self.state, ScopeState::Finished) {
            ScopeState::Active { previous } => previous,
            ScopeState::Finished => ActiveScenario::Outside,
        };
        match ACTIVE_SCENARIO.replace(previous) {
            ActiveScenario::Running(running) => FinishedScenario {
                progress: running.progress,
                latest_panic: match running.panic_recording {
                    PanicRecording::Active(observation) => observation,
                    PanicRecording::MatcherCallable => NOT_SEEN,
                },
            },
            ActiveScenario::Outside => FinishedScenario {
                progress: StepProgress::BeforeGiven,
                latest_panic: NOT_SEEN,
            },
        }
    }
}

impl Drop for ScenarioBodyScope {
    fn drop(&mut self) {
        match std::mem::replace(&mut self.state, ScopeState::Finished) {
            ScopeState::Active { previous } => {
                ACTIVE_SCENARIO.set(previous);
            }
            ScopeState::Finished => {}
        }
    }
}

static INSTALL_HOOK: Once = Once::new();

thread_local! {
    /// The running scenario's step progress and latest panic.
    static ACTIVE_SCENARIO: RefCell<ActiveScenario> = const { RefCell::new(ActiveScenario::Outside) };
}

/// Installs, once per process, a panic hook that records a running scenario's panic location
/// and prints expectation failures, delegating other payloads to the hook it replaced.
/// Expectations record their caller and print before a typed unwind, which runs no panic hook.
/// A hook installed before this one does not see expectation failures.
pub(crate) fn install_panic_location_hook() {
    INSTALL_HOOK.call_once(|| {
        let replaced = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let Some(failure) = info.payload().downcast_ref::<ExpectationFailure>() {
                record_typed_panic(info.location(), failure);
                return;
            }
            if let Some(refusal) = info.payload().downcast_ref::<RefusedExpectation>() {
                record_typed_panic(info.location(), refusal);
                return;
            }
            record_panic_location(info.location());
            replaced(info);
        }));
    });
}

/// Records a typed failure in a running scenario and prints before its typed unwind.
/// The typed unwind does not run panic hooks.
pub(crate) fn observe_typed_panic(location: &Location<'_>, message: &dyn Display) {
    record_typed_panic(Some(location), message);
}

/// Keeps an intentionally caught panic from replacing the scenario's latest observation.
pub(crate) fn catch_matcher_panic<Output>(
    callable: impl FnOnce() -> Output + UnwindSafe,
) -> std::thread::Result<Output> {
    let previous = ACTIVE_SCENARIO.with_borrow_mut(|active| match active {
        ActiveScenario::Outside => None,
        ActiveScenario::Running(running) => Some(std::mem::replace(
            &mut running.panic_recording,
            PanicRecording::MatcherCallable,
        )),
    });
    let outcome = std::panic::catch_unwind(callable);
    if let Some(previous) = previous {
        ACTIVE_SCENARIO.with_borrow_mut(|active| match active {
            ActiveScenario::Outside => {}
            ActiveScenario::Running(running) => running.panic_recording = previous,
        });
    }
    outcome
}

fn record_typed_panic(location: Option<&Location<'_>>, message: &dyn Display) {
    record_panic_location(location);
    print_typed_panic(location, message);
}

fn print_typed_panic(location: Option<&Location<'_>>, message: &dyn Display) {
    let thread = std::thread::current();
    match thread.name() {
        Some(name) => print_panic_header(location, name),
        None => print_panic_header(location, "<unnamed>"),
    }
    eprintln!("{message}");
    let backtrace = Backtrace::capture();
    match backtrace.status() {
        BacktraceStatus::Captured => eprintln!("stack backtrace:\n{backtrace}"),
        BacktraceStatus::Disabled => eprintln!(
            "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace"
        ),
        BacktraceStatus::Unsupported => {
            eprintln!("note: cannot display a backtrace (Unsupported)");
        }
        status => eprintln!("note: cannot display a backtrace ({status:?})"),
    }
}

fn print_panic_header(location: Option<&Location<'_>>, name: &str) {
    match location {
        Some(location) => eprintln!(
            "thread '{name}' panicked at {}:{}:{}:",
            location.file(),
            location.line(),
            location.column()
        ),
        None => eprintln!("thread '{name}' panicked:"),
    }
}

/// Starts tracking step progress and panics for one scenario run.
pub(crate) fn enter_scenario_body() -> ScenarioBodyScope {
    let previous = ACTIVE_SCENARIO.replace(ActiveScenario::Running(RunningScenario {
        progress: StepProgress::BeforeGiven,
        panic_recording: PanicRecording::Active(NOT_SEEN),
    }));
    ScenarioBodyScope {
        state: ScopeState::Active { previous },
        thread: PhantomData,
    }
}

/// Advances the active scenario's current step.
pub(crate) fn set_active_step(step: RecordedStep, lines: StepLines) {
    ACTIVE_SCENARIO.with_borrow_mut(|active| match active {
        ActiveScenario::Outside => {}
        ActiveScenario::Running(running) => {
            running.progress = StepProgress::Entered { step, lines };
        }
    });
}

enum CaptureStatus {
    Capture,
    Skip,
}

fn record_panic_location(location: Option<&Location<'_>>) {
    let status = ACTIVE_SCENARIO.with_borrow(|active| match active {
        ActiveScenario::Outside => CaptureStatus::Skip,
        ActiveScenario::Running(running) => match running.panic_recording {
            PanicRecording::Active(_) => CaptureStatus::Capture,
            PanicRecording::MatcherCallable => CaptureStatus::Skip,
        },
    });
    match status {
        CaptureStatus::Skip => return,
        CaptureStatus::Capture => {}
    }
    let observation = match location {
        Some(location) => PanicObservation::At {
            position: SourcePosition::from(location),
            backtrace: backtrace::Backtrace::new(),
        },
        None => PanicObservation::Missing(MissingPanicLocation::MissingFromPanicInfo),
    };
    ACTIVE_SCENARIO.with_borrow_mut(|active| match active {
        ActiveScenario::Outside => {}
        ActiveScenario::Running(running) => {
            running.panic_recording = PanicRecording::Active(observation);
        }
    });
}
