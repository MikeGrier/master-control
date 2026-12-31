// Copyright (c) Michael Grier.

use std::path::Path;

use crate::outcome;
use crate::tlc::{self, CommandOutcome};
use crate::toolchain;

#[test]
fn the_embedded_pin_is_the_checked_in_pin() {
    let embedded = toolchain::parse_pin(tlc::PIN_TEXT).expect("embedded pin");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tlc-toolchain.json");
    let loaded = toolchain::load_pin(&path).expect("pin file");
    assert_eq!(embedded, loaded);
}

#[test]
fn a_missing_verb_is_usage_and_does_not_exit_zero() {
    let outcome = refuse(&[]);
    assert_eq!(outcome.outcome, outcome::Outcome::Usage);
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert!(outcome.end.is_none());
    assert_ne!(outcome.exit_code, 0);
}

#[test]
fn a_missing_spec_is_usage() {
    let outcome = refuse(&["tlc", "run"]);
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert!(outcome.message.contains("missing --spec"));
}

#[test]
fn an_unknown_argument_is_usage() {
    let outcome = refuse(&["tlc", "run", "--spec", "spec.tla", "--depth", "1"]);
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert!(outcome.message.contains("unknown argument"));
}

#[test]
fn a_flag_given_twice_is_usage() {
    let outcome = refuse(&["tlc", "run", "--spec", "a.tla", "--spec", "b.tla"]);
    assert!(outcome.message.contains("twice"));
}

#[test]
fn a_missing_spec_file_is_not_a_run() {
    let outcome = refuse(&["tlc", "run", "--spec", "missing.tla", "--workers", "1"]);
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert!(outcome.end.is_none());
    assert_ne!(outcome.exit_code, tlc::COULD_NOT_RUN_EXIT);
    assert!(!outcome.message.contains("unresolved parent"));
}

#[test]
fn a_parent_component_in_the_spec_is_usage() {
    let outcome = refuse(&["tlc", "run", "--spec", "nested/../spec.tla"]);
    assert_eq!(outcome.outcome, outcome::Outcome::Usage);
    assert!(outcome.message.contains("unresolved parent"));
    assert!(outcome.end.is_none());
}

#[test]
fn a_parent_component_in_the_config_is_usage() {
    let spec = std::env::temp_dir().join(format!("mc-parent-spec-{}.tla", std::process::id()));
    std::fs::write(&spec, "---- MODULE spec ----\n====\n").expect("spec");
    let spec = spec.to_str().expect("spec utf-8");
    let outcome = refuse(&["tlc", "run", "--spec", spec, "--config", "../outside.cfg"]);
    let _ = std::fs::remove_file(spec);
    assert_eq!(outcome.outcome, outcome::Outcome::Usage);
    assert!(outcome.message.contains("unresolved parent"));
    assert!(outcome.message.contains("../outside.cfg"));
    assert!(outcome.end.is_none());
}

fn refuse(args: &[&str]) -> CommandOutcome {
    let args: Vec<_> = args.iter().map(std::ffi::OsString::from).collect();
    let cache = std::env::temp_dir();
    let request = tlc::CommandRequest {
        pin_text: tlc::PIN_TEXT,
        java_home: None,
        cache_root: &cache,
        args: &args,
        env: &[],
    };
    tlc::run_command(&request, std::io::sink(), std::io::sink())
}
