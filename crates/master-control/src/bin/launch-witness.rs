// Copyright (c) Michael Grier.

//! Child the launch tests start in place of `java`.
//!
//! Each argument is one stdout line. Stderr is one marker. The exit is
//! `MC_WITNESS_EXIT`, or 0 when that variable is absent. `MC_WITNESS_HOLD_MS`
//! writes `held` and waits before the arguments, so a reader can see output
//! before the process exits.

use std::io::{Write, stdout};
use std::time::Duration;

const EXIT: &str = "MC_WITNESS_EXIT";
const HOLD_MS: &str = "MC_WITNESS_HOLD_MS";
const BUILD: &str = "MC_WITNESS_BUILD";
const VERSION_ARG: &str = "-version";
const ERR_MARK: &str = "witness-err";

fn main() {
    if let Ok(build) = std::env::var(BUILD)
        && std::env::args().skip(1).any(|arg| arg == VERSION_ARG)
    {
        let _ = writeln!(std::io::stderr(), "openjdk version \"25\" (build {build})");
        let _ = std::io::stderr().flush();
        std::process::exit(0);
    }
    let mut out = stdout().lock();
    if let Ok(dir) = std::env::current_dir() {
        let _ = writeln!(out, "cwd:{}", dir.display());
    }
    if let Some(hold) = std::env::var(HOLD_MS)
        .ok()
        .and_then(|text| text.parse().ok())
    {
        let _ = writeln!(out, "held");
        let _ = out.flush();
        std::thread::sleep(Duration::from_millis(hold));
    }
    for arg in std::env::args().skip(1) {
        let _ = writeln!(out, "arg:{arg}");
    }
    let _ = writeln!(out, "released");
    let _ = out.flush();
    let _ = writeln!(std::io::stderr(), "{ERR_MARK}");
    let _ = std::io::stderr().flush();
    let code = std::env::var(EXIT)
        .ok()
        .and_then(|text| text.parse::<i32>().ok())
        .unwrap_or(0);
    std::process::exit(code);
}
