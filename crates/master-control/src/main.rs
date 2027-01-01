// Copyright (c) Michael Grier.

use std::env;
use std::io::{Write, stderr, stdout};
use std::path::PathBuf;
use std::process;

use master_control::command::{self, CliOutcome, DispatchRequest};
use master_control::tlc;
use master_control::toolchain;

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let home = env::var_os("JAVA_HOME").map(PathBuf::from);
    let Some(cache) = toolchain::user_toolchain_cache() else {
        finish(CliOutcome::usage("toolchain cache is not available"));
    };
    let token = env::var("GITHUB_TOKEN").ok();
    finish(command::dispatch(&DispatchRequest {
        pin_text: tlc::PIN_TEXT,
        java_home: home.as_deref(),
        cache_root: &cache,
        args: &args,
        env: &[],
        github_token: token.as_deref(),
    }));
}

fn finish(outcome: CliOutcome) -> ! {
    emit(&outcome);
    process::exit(outcome.exit_code);
}

fn emit(outcome: &CliOutcome) {
    let _ = writeln!(stdout(), "{}", outcome.stdout);
    if !outcome.stderr.is_empty() {
        let _ = writeln!(stderr(), "{}", outcome.stderr);
    }
}
