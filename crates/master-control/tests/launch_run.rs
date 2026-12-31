// Copyright (c) Michael Grier.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use master_control::launch::{ForegroundRun, HeapGib, ProcessEnd, Request, Slot, execute};
use master_control::outcome::{self, RunEnd};

fn witness() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_launch-witness"))
}
const EXIT: &str = "MC_WITNESS_EXIT";
const HOLD_MS: &str = "MC_WITNESS_HOLD_MS";

fn log_path(label: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::AcqRel);
    std::env::temp_dir().join(format!("mc-launch-{label}-{}-{n}.out", std::process::id()))
}

fn jar() -> PathBuf {
    std::env::temp_dir().join(format!("tla2tools-{}.jar", std::process::id()))
}

fn foreground(metadir: &str) -> ForegroundRun {
    let slot = Slot::new(1, HeapGib::new(1).unwrap()).unwrap();
    ForegroundRun::new(slot, metadir).unwrap()
}

fn env_pair(key: &str, value: &str) -> (OsString, OsString) {
    (OsString::from(key), OsString::from(value))
}

/// One foreground run per process. Cargo runs these tests in that process.
fn one_foreground() -> std::sync::MutexGuard<'static, ()> {
    static SLOT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SLOT.lock().unwrap_or_else(|err| err.into_inner())
}

fn run(
    exit: i32,
    hold_ms: Option<u64>,
    metadir: &str,
    extra: &[&str],
) -> (ProcessEnd, String, PathBuf) {
    let _slot = one_foreground();
    let log = log_path("run");
    let stored = foreground(metadir);
    let tlc_args: Vec<OsString> = extra.iter().map(OsString::from).collect();
    let mut env = vec![env_pair(EXIT, &exit.to_string())];
    if let Some(hold) = hold_ms {
        env.push(env_pair(HOLD_MS, &hold.to_string()));
    }
    let java = witness();
    let request = Request {
        java: &java,
        jar: &jar(),
        run: &stored,
        working_dir: &std::env::temp_dir(),
        log: &log,
        tlc_args: &tlc_args,
        env: &env,
    };
    let end = execute(&request, std::io::sink(), std::io::sink()).expect("witness start");
    let text = std::fs::read_to_string(&log).expect("log");
    (end, text, log)
}

#[test]
fn ten_exits_come_back_unchanged() {
    let codes = [0, 1, 2, 3, 12, 13, 14, 15, 16, 255];
    for code in codes {
        let (got, text, log) = run(code, None, "states/cfg", &["spec.tla"]);
        assert_eq!(got, ProcessEnd::Exited(code), "{text}");
        assert!(text.contains("witness-err"), "{text}");
        assert!(text.contains("arg:-noGenerateSpecTE"), "{text}");
        let _ = std::fs::remove_file(log);
    }
}

#[test]
fn a_non_zero_exit_is_not_rewritten_into_success() {
    let (got, _, log) = run(12, None, "states/cfg", &["spec.tla"]);
    let _ = std::fs::remove_file(log);
    assert_eq!(got, ProcessEnd::Exited(12));
    assert_ne!(got, ProcessEnd::Exited(0));
    assert!(!outcome::classify(RunEnd::Exited(12)).passed());
}

#[test]
fn jar_sits_between_the_jvm_flags_and_the_tlc_flags() {
    let jar = jar();
    let (end, text, log) = run(
        0,
        None,
        "states/my config",
        &["spec.tla", "-config", "spec.cfg"],
    );
    let _ = std::fs::remove_file(log);
    assert_eq!(end, ProcessEnd::Exited(0));
    let args: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("arg:"))
        .collect();
    let jar_at = args.iter().position(|arg| *arg == "-jar").expect("-jar");
    assert_eq!(args[jar_at - 1], "-XX:+UseParallelGC");
    assert_eq!(args[jar_at + 1], jar.to_string_lossy());
    assert_eq!(args[jar_at + 2], "-workers");
    assert!(args.contains(&"states/my config"));
    assert!(args.contains(&"spec.tla"));
    assert!(args.contains(&"-config"));
    assert!(!args.contains(&"my"));
}

#[test]
fn output_reaches_the_log_before_the_process_exits() {
    let log = log_path("hold");
    let stored = foreground("states/hold");
    let env = [env_pair(HOLD_MS, "400"), env_pair(EXIT, "0")];
    let java = witness();
    let request = Request {
        java: &java,
        jar: &jar(),
        run: &stored,
        working_dir: &std::env::temp_dir(),
        log: &log,
        tlc_args: &[],
        env: &env,
    };
    let seen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = std::sync::Arc::clone(&seen);
    let watch_log = log.clone();
    let watcher = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if std::fs::read_to_string(&watch_log)
                .ok()
                .is_some_and(|text| text.contains("held"))
            {
                flag.store(true, Ordering::Release);
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let _slot = one_foreground();
    let end = execute(&request, std::io::sink(), std::io::sink()).expect("hold start");
    let saw_before_return = seen.load(Ordering::Acquire);
    watcher.join().expect("watcher");
    let _ = std::fs::remove_file(&log);
    assert_eq!(end, ProcessEnd::Exited(0));
    assert!(
        saw_before_return,
        "log stayed empty until the process exited"
    );
}

#[test]
fn both_streams_are_in_the_log_and_the_passthrough() {
    let log = log_path("tee");
    let stored = Slot::new(2, HeapGib::new(4).unwrap()).unwrap();
    let stored = ForegroundRun::new(stored, "states/tee").unwrap();
    let extra = [OsString::from("Queue.tla")];
    let java = witness();
    let request = Request {
        java: &java,
        jar: &jar(),
        run: &stored,
        working_dir: &std::env::temp_dir(),
        log: &log,
        tlc_args: &extra,
        env: &[],
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let _slot = one_foreground();
    let end = execute(&request, &mut out, &mut err).expect("tee start");
    let logged = std::fs::read_to_string(&log).expect("log");
    let _ = std::fs::remove_file(&log);
    assert_eq!(end, ProcessEnd::Exited(0));
    assert!(logged.contains("arg:-workers"));
    assert!(logged.contains("witness-err"));
    let out = String::from_utf8(out).expect("stdout utf-8");
    let err = String::from_utf8(err).expect("stderr utf-8");
    assert!(out.contains("arg:-Xmx4g"));
    assert!(!out.contains("witness-err"));
    assert!(err.contains("witness-err"));
    assert!(!err.contains("arg:-workers"));
}

#[test]
fn a_missing_program_is_not_exit_zero() {
    let log = log_path("missing");
    let stored = foreground("states/missing");
    let missing = std::env::temp_dir().join(format!("missing-java-{}", std::process::id()));
    let request = Request {
        java: &missing,
        jar: &jar(),
        run: &stored,
        working_dir: &std::env::temp_dir(),
        log: &log,
        tlc_args: &[],
        env: &[],
    };
    let _slot = one_foreground();
    let error = execute(&request, std::io::sink(), std::io::sink());
    let _ = std::fs::remove_file(&log);
    assert!(error.is_err());
    assert_ne!(error, Ok(ProcessEnd::Exited(0)));
}
