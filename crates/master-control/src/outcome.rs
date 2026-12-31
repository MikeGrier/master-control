// Copyright (c) Michael Grier.

/// TLC exits the inventory already uses.
///
/// Changing a value is a breaking change. Callers and tests name these
/// identifiers. A run exits with the code TLC returned, not with a rewritten one.
pub mod exits {
    /// Every invariant and property holds.
    pub const SUCCESS: i32 = 0;
    /// Usage or toolchain error.
    pub const USAGE: i32 = 2;
    /// TLC stopped itself at its time limit and reported no violation.
    pub const STOPPED_BY_TIME_LIMIT: i32 = 3;
    /// A safety violation.
    pub const SAFETY_VIOLATION: i32 = 12;
}

/// How a run ended, before it is named.
///
/// TLC's own exit is one ending. A stop, a deadline, or a launch that never
/// produced an exit is not rewritten into one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunEnd {
    /// TLC exited. The code is TLC's.
    Exited(i32),
    /// The owner stopped the process. This is not TLC's time-limit exit.
    Stopped,
    /// The owner's deadline fired. This is not TLC's time-limit exit.
    TimedOut,
    /// `java` produced no exit.
    CouldNotRun,
}

/// What a run means. Only [`Outcome::Pass`] is a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    SafetyViolation,
    Usage,
    StoppedByTimeLimit,
    Stopped,
    TimedOut,
    CouldNotRun,
    Other,
}

impl Outcome {
    /// Whether the run may be read as a pass.
    ///
    /// Stopped, timed out, and could not run are not a pass. A safety
    /// violation and a usage error are not a pass either. An exit the
    /// inventory does not name is not a pass.
    pub fn passed(self) -> bool {
        matches!(self, Self::Pass)
    }
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pass => "pass",
            Self::SafetyViolation => "safety-violation",
            Self::Usage => "usage",
            Self::StoppedByTimeLimit => "stopped-by-time-limit",
            Self::Stopped => "stopped",
            Self::TimedOut => "timed-out",
            Self::CouldNotRun => "could-not-run",
            Self::Other => "other",
        })
    }
}

/// Name a run ending. TLC's exit is the first classification.
pub fn classify(end: RunEnd) -> Outcome {
    match end {
        RunEnd::Exited(exits::SUCCESS) => Outcome::Pass,
        RunEnd::Exited(exits::SAFETY_VIOLATION) => Outcome::SafetyViolation,
        RunEnd::Exited(exits::USAGE) => Outcome::Usage,
        RunEnd::Exited(exits::STOPPED_BY_TIME_LIMIT) => Outcome::StoppedByTimeLimit,
        RunEnd::Exited(_) => Outcome::Other,
        RunEnd::Stopped => Outcome::Stopped,
        RunEnd::TimedOut => Outcome::TimedOut,
        RunEnd::CouldNotRun => Outcome::CouldNotRun,
    }
}

#[cfg(test)]
mod tests;
