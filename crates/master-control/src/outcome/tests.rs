// Copyright (c) Michael Grier.

use super::{Outcome, RunEnd, classify, exits};

const NOT_AN_INVENTORY_EXIT: i32 = 1;
const TRACE_REJECTION_EXIT: i32 = 10;

fn classified(code: i32) -> Outcome {
    classify(RunEnd::Exited(code))
}

#[test]
fn success_is_a_pass() {
    let outcome = classified(exits::SUCCESS);
    assert_eq!(outcome, Outcome::Pass);
    assert!(outcome.passed());
    assert_eq!(outcome.to_string(), "pass");
}

#[test]
fn a_safety_violation_is_not_a_pass() {
    let outcome = classified(exits::SAFETY_VIOLATION);
    assert_eq!(outcome, Outcome::SafetyViolation);
    assert!(!outcome.passed());
}

#[test]
fn a_usage_or_toolchain_error_is_not_a_pass() {
    let outcome = classified(exits::USAGE);
    assert_eq!(outcome, Outcome::Usage);
    assert!(!outcome.passed());
}

#[test]
fn stopped_by_a_time_limit_is_not_a_pass() {
    let outcome = classified(exits::STOPPED_BY_TIME_LIMIT);
    assert_eq!(outcome, Outcome::StoppedByTimeLimit);
    assert!(!outcome.passed());
}

#[test]
fn an_unnamed_exit_is_not_a_pass() {
    let outcome = classified(NOT_AN_INVENTORY_EXIT);
    assert_eq!(outcome, Outcome::Other);
    assert!(!outcome.passed());
}

#[test]
fn a_trace_rejection_exit_is_not_a_tlc_pass() {
    let outcome = classified(TRACE_REJECTION_EXIT);
    assert_eq!(outcome, Outcome::Other);
    assert!(!outcome.passed());
}

#[test]
fn a_negative_exit_is_not_a_pass() {
    let outcome = classified(-NOT_AN_INVENTORY_EXIT);
    assert_eq!(outcome, Outcome::Other);
    assert!(!outcome.passed());
}

#[test]
fn the_extreme_exits_are_not_a_pass() {
    assert_eq!(classified(i32::MAX), Outcome::Other);
    assert_eq!(classified(i32::MIN), Outcome::Other);
    assert!(!classified(i32::MAX).passed());
    assert!(!classified(i32::MIN).passed());
}

#[test]
fn stopped_timed_out_and_could_not_run_are_not_a_pass() {
    let ends = [
        (RunEnd::Stopped, Outcome::Stopped, "stopped"),
        (RunEnd::TimedOut, Outcome::TimedOut, "timed-out"),
        (RunEnd::CouldNotRun, Outcome::CouldNotRun, "could-not-run"),
    ];
    for (end, expected, name) in ends {
        let outcome = classify(end);
        assert_eq!(outcome, expected);
        assert!(!outcome.passed(), "{name} must not be a pass");
        assert_ne!(outcome.to_string(), "pass");
        assert_eq!(outcome.to_string(), name);
    }
}

#[test]
fn only_success_is_a_pass() {
    let not_a_pass = [
        classified(exits::SAFETY_VIOLATION),
        classified(exits::USAGE),
        classified(exits::STOPPED_BY_TIME_LIMIT),
        classified(NOT_AN_INVENTORY_EXIT),
        classify(RunEnd::Stopped),
        classify(RunEnd::TimedOut),
        classify(RunEnd::CouldNotRun),
    ];
    assert!(classified(exits::SUCCESS).passed());
    assert!(not_a_pass.iter().all(|outcome| !outcome.passed()));
}
