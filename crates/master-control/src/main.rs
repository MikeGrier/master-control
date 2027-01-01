// Copyright (c) Michael Grier.

use std::env;
use std::io::{Write, stderr, stdout};
use std::path::PathBuf;
use std::process;

use master_control::tlc::{self, CommandOutcome, CommandRequest};
use master_control::toolchain;

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let home = env::var_os("JAVA_HOME").map(PathBuf::from);
    let Some(cache) = toolchain::user_toolchain_cache() else {
        finish(CommandOutcome::usage("toolchain cache is not available"));
    };
    let request = CommandRequest {
        pin_text: tlc::PIN_TEXT,
        java_home: home.as_deref(),
        cache_root: &cache,
        args: &args,
        env: &[],
    };
    finish(tlc::run_command(&request, stdout(), stderr()));
}

fn finish(outcome: CommandOutcome) -> ! {
    emit(&outcome);
    process::exit(outcome.exit_code);
}

fn emit(outcome: &CommandOutcome) {
    let _ = writeln!(stdout(), "{}", outcome.outcome);
    if !outcome.message.is_empty() {
        let _ = writeln!(stderr(), "{}", outcome.message);
    }
}
