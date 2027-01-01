// Copyright (c) Michael Grier.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use master_control::outcome::{self, Outcome, RunEnd};
use master_control::tlc::{self, COULD_NOT_RUN_EXIT, CommandRequest};
use master_control::toolchain::{self, sha256_hex};

const BUILD: &str = "witness-build";
const EXIT_ENV: &str = "MC_WITNESS_EXIT";
const BUILD_ENV: &str = "MC_WITNESS_BUILD";
const JDK_DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn witness() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_launch-witness"))
}

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::AcqRel)
}

struct Fixture {
    root: PathBuf,
    spec: PathBuf,
    cache: PathBuf,
    pin: String,
}

impl Fixture {
    fn new(config_name: &str) -> Self {
        let id = next_id();
        let root = std::env::temp_dir().join(format!("mc-tlc-{}-{id}", std::process::id()));
        let cache = std::env::temp_dir().join(format!("mc-tlc-cache-{}-{id}", std::process::id()));
        let spec_dir = root.join("spec");
        std::fs::create_dir_all(root.join(".git")).expect("git");
        std::fs::create_dir_all(&spec_dir).expect("spec dir");
        let spec = spec_dir.join("Witness.tla");
        std::fs::write(&spec, "---- MODULE Witness ----\n====\n").expect("spec");
        std::fs::write(spec_dir.join(config_name), "SPECIFICATION Spec\n").expect("cfg");
        let bytes = b"tlc-jar-bytes";
        let digest = sha256_hex(bytes);
        toolchain::cache_jar(&cache, &digest, bytes).expect("cache");
        let pin = format!(
            r#"{{"jdk":{{"build":"{BUILD}","sha256":"{JDK_DIGEST}"}},"tlc":{{"version":"1.8.0","asset":"tla2tools.jar","asset_url":"https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar","release_api":"https://api.github.com/repos/tlaplus/tlaplus/releases/tags/v1.8.0"}}}}"#
        );
        Self {
            root,
            spec,
            cache,
            pin,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.cache);
    }
}

fn command_args(fixture: &Fixture, extra: &[&str]) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("tlc"),
        OsString::from("run"),
        OsString::from("--spec"),
        fixture.spec.clone().into_os_string(),
        OsString::from("--java"),
        witness().into_os_string(),
        OsString::from("--workers"),
        OsString::from("1"),
        OsString::from("--heap-gb"),
        OsString::from("1"),
    ];
    args.extend(extra.iter().map(OsString::from));
    args
}

/// One foreground run per process. Cargo runs this binary's tests in that process.
fn one_foreground() -> MutexGuard<'static, ()> {
    static SLOT: Mutex<()> = Mutex::new(());
    SLOT.lock().unwrap_or_else(|err| err.into_inner())
}

fn invoke(request: &CommandRequest<'_>) -> tlc::CommandOutcome {
    let _slot = one_foreground();
    tlc::run_command(request, std::io::sink(), std::io::sink())
}

fn run_with(
    fixture: &Fixture,
    args: &[OsString],
    exit: i32,
    java_home: Option<&Path>,
) -> tlc::CommandOutcome {
    let env = [
        (OsString::from(EXIT_ENV), OsString::from(exit.to_string())),
        (OsString::from(BUILD_ENV), OsString::from(BUILD)),
    ];
    let request = CommandRequest {
        pin_text: &fixture.pin,
        java_home,
        cache_root: &fixture.cache,
        args,
        env: &env,
    };
    invoke(&request)
}

fn run(fixture: &Fixture, extra: &[&str], exit: i32) -> tlc::CommandOutcome {
    let args = command_args(fixture, extra);
    run_with(fixture, &args, exit, None)
}

fn set_flag(args: &mut [OsString], flag: &str, value: &str) {
    let index = args.iter().position(|arg| arg == flag).expect(flag);
    args[index + 1] = OsString::from(value);
}

fn without_flags(args: &mut Vec<OsString>, flags: &[&str]) {
    let mut index = 0;
    while index < args.len() {
        if flags.iter().any(|flag| args[index] == *flag) {
            args.drain(index..index + 2);
        } else {
            index += 1;
        }
    }
}

fn log_text(outcome: &tlc::CommandOutcome) -> String {
    let log = outcome.log.as_ref().expect("log");
    std::fs::read_to_string(log).expect("log text")
}

fn log_name(path: &Path) -> String {
    path.file_name()
        .expect("log name")
        .to_string_lossy()
        .into_owned()
}

fn state_name(path: &Path) -> String {
    path.file_name()
        .expect("state name")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn ten_tlc_exits_come_back_unchanged() {
    let codes = [0, 1, 2, 3, 4, 5, 12, 13, 14, 255];
    for code in codes {
        let fixture = Fixture::new("Witness.cfg");
        let outcome = run(&fixture, &[], code);
        assert_eq!(outcome.exit_code, code, "{}", outcome.message);
        assert_eq!(outcome.end, Some(RunEnd::Exited(code)));
        assert_eq!(outcome.outcome, outcome::classify(RunEnd::Exited(code)));
        if code == 1 {
            assert_ne!(outcome.outcome, Outcome::CouldNotRun);
        }
        let text = log_text(&outcome);
        assert!(text.contains("arg:Witness.tla"), "{text}");
        assert!(text.contains("arg:-noGenerateSpecTE"), "{text}");
        assert!(text.contains("arg:-workers"), "{text}");
        assert!(text.contains("arg:-Xmx1g"), "{text}");
        let spec_dir = fixture.spec.parent().expect("spec dir");
        assert!(
            text.contains(&format!("cwd:{}", spec_dir.display())),
            "{text}"
        );
        let metadir = outcome.metadir.as_ref().expect("metadir");
        assert!(metadir.is_dir());
        assert!(state_name(metadir).starts_with("Witness.cfg."));
        assert!(
            metadir
                .parent()
                .expect("state parent")
                .ends_with(Path::new("states").join("spec"))
        );
        let log = outcome.log.as_ref().expect("log");
        let log_name = log_name(log);
        assert!(log_name.starts_with("Witness.cfg."));
        assert!(log_name.ends_with(".out"));
        assert!(
            log.parent()
                .expect("log parent")
                .ends_with(Path::new("tlc").join("spec"))
        );
    }
}

#[test]
fn a_safety_violation_is_not_rewritten_into_success() {
    let fixture = Fixture::new("Witness.cfg");
    let outcome = run(&fixture, &[], 12);
    assert_eq!(outcome.exit_code, 12);
    assert!(!outcome.outcome.passed());
    assert_eq!(outcome.outcome, Outcome::SafetyViolation);
}

#[test]
fn the_sibling_config_is_the_run_name() {
    let fixture = Fixture::new("Witness.cfg");
    let outcome = run(&fixture, &[], 0);
    let text = log_text(&outcome);
    assert!(text.contains("arg:-config"), "{text}");
    assert!(text.contains("arg:Witness.cfg"), "{text}");
}

#[test]
fn a_named_config_keeps_its_own_log_and_state() {
    let fixture = Fixture::new("Witness-violate.cfg");
    let config = fixture
        .spec
        .parent()
        .expect("dir")
        .join("Witness-violate.cfg");
    let outcome = run(&fixture, &["--config", &config.to_string_lossy()], 0);
    let log = outcome.log.as_ref().expect("log");
    assert!(log_name(log).starts_with("Witness-violate.cfg."));
    assert!(log_name(log).ends_with(".out"));
    let metadir = outcome.metadir.as_ref().expect("metadir");
    assert!(state_name(metadir).starts_with("Witness-violate.cfg."));
    let text = log_text(&outcome);
    assert!(text.contains("arg:Witness.tla"), "{text}");
    assert!(text.contains("arg:Witness-violate.cfg"), "{text}");
}

#[test]
fn a_config_outside_the_spec_directory_is_passed_as_given() {
    let fixture = Fixture::new("Witness.cfg");
    let config = fixture.root.join("elsewhere.cfg");
    std::fs::write(&config, "SPECIFICATION Spec\n").expect("cfg");
    let outcome = run(&fixture, &["--config", &config.to_string_lossy()], 0);
    let text = log_text(&outcome);
    assert!(
        text.contains(&format!("arg:{}", config.display())),
        "{text}"
    );
    assert!(!text.lines().any(|line| line == "arg:elsewhere.cfg"));
}

#[test]
fn java_home_is_used_when_java_is_not_passed() {
    let fixture = Fixture::new("Witness.cfg");
    let home = fixture.root.join("jdk");
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let java = bin.join(if cfg!(windows) { "java.exe" } else { "java" });
    std::fs::copy(witness(), &java).expect("copy java");
    let mut args = command_args(&fixture, &[]);
    let java_flag = args.iter().position(|arg| arg == "--java").expect("--java");
    args.drain(java_flag..java_flag + 2);
    let outcome = run_with(&fixture, &args, 0, Some(&home));
    assert_eq!(outcome.exit_code, 0, "{}", outcome.message);
    assert_eq!(outcome.outcome, Outcome::Pass);
}

#[test]
fn an_explicit_java_is_not_taken_from_java_home() {
    let fixture = Fixture::new("Witness.cfg");
    let missing_home = fixture.root.join("missing-jdk");
    let outcome = run_with(
        &fixture,
        &command_args(&fixture, &[]),
        0,
        Some(&missing_home),
    );
    assert_eq!(outcome.exit_code, 0, "{}", outcome.message);
}

#[test]
fn a_relative_java_is_usage_and_not_exit_zero() {
    let fixture = Fixture::new("Witness.cfg");
    let mut args = command_args(&fixture, &[]);
    let java_flag = args.iter().position(|arg| arg == "--java").expect("--java");
    args[java_flag + 1] = OsString::from("java");
    let outcome = run_with(&fixture, &args, 0, None);
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert_ne!(outcome.exit_code, 0);
    assert!(outcome.end.is_none());
    assert!(outcome.log.is_none());
}

#[test]
fn a_build_mismatch_does_not_start_and_does_not_exit_zero() {
    let fixture = Fixture::new("Witness.cfg");
    let mut pin = fixture.pin.clone();
    pin = pin.replace(BUILD, "other-build");
    let args = command_args(&fixture, &[]);
    let env = [
        (OsString::from(EXIT_ENV), OsString::from("0")),
        (OsString::from(BUILD_ENV), OsString::from(BUILD)),
    ];
    let request = CommandRequest {
        pin_text: &pin,
        java_home: None,
        cache_root: &fixture.cache,
        args: &args,
        env: &env,
    };
    let outcome = invoke(&request);
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert!(outcome.end.is_none());
    assert!(outcome.log.is_none());
    assert!(!fixture.root.join(".scratch").exists());
}

#[test]
fn a_missing_jar_is_a_toolchain_refusal() {
    let fixture = Fixture::new("Witness.cfg");
    let empty = fixture.root.join("empty-cache");
    std::fs::create_dir_all(&empty).expect("cache");
    let args = command_args(&fixture, &[]);
    let env = [
        (OsString::from(EXIT_ENV), OsString::from("0")),
        (OsString::from(BUILD_ENV), OsString::from(BUILD)),
    ];
    let request = CommandRequest {
        pin_text: &fixture.pin,
        java_home: None,
        cache_root: &empty,
        args: &args,
        env: &env,
    };
    let outcome = invoke(&request);
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert_eq!(outcome.outcome, Outcome::Usage);
    assert!(outcome.end.is_none());
}

#[test]
fn same_stem_configs_in_different_directories_do_not_share_a_log() {
    let fixture = Fixture::new("check.cfg");
    let other_dir = fixture.root.join("alternate");
    std::fs::create_dir_all(&other_dir).expect("alternate");
    let other = other_dir.join("check.cfg");
    std::fs::write(&other, "SPECIFICATION Spec\n").expect("cfg");
    let first_cfg = fixture.spec.parent().expect("spec dir").join("check.cfg");
    let first = run(&fixture, &["--config", &first_cfg.to_string_lossy()], 0);
    let second = run(&fixture, &["--config", &other.to_string_lossy()], 0);
    assert_eq!(first.exit_code, 0, "{}", first.message);
    assert_eq!(second.exit_code, 0, "{}", second.message);
    let first_log = first.log.as_ref().expect("first log");
    let second_log = second.log.as_ref().expect("second log");
    assert_ne!(first_log, second_log);
    assert!(log_name(first_log).starts_with("check.cfg."));
    assert!(log_name(second_log).starts_with("check.cfg."));
    assert!(
        first_log
            .parent()
            .expect("first parent")
            .ends_with(Path::new("tlc").join("spec"))
    );
    assert!(
        second_log
            .parent()
            .expect("second parent")
            .ends_with(Path::new("tlc").join("alternate"))
    );
}

#[test]
fn two_runs_of_the_same_config_do_not_share_a_log() {
    let fixture = Fixture::new("Witness.cfg");
    let first = run(&fixture, &[], 0);
    let second = run(&fixture, &[], 0);
    assert_ne!(first.log, second.log);
    assert_ne!(first.metadir, second.metadir);
}

#[test]
fn a_log_that_cannot_be_opened_is_not_exit_zero() {
    let fixture = Fixture::new("Witness.cfg");
    std::fs::write(fixture.root.join(".scratch"), b"not a directory").expect("block scratch");
    let outcome = run(&fixture, &[], 0);
    assert_eq!(outcome.end, Some(RunEnd::CouldNotRun));
    assert_eq!(outcome.outcome, Outcome::CouldNotRun);
    assert_eq!(outcome.exit_code, COULD_NOT_RUN_EXIT);
    assert_ne!(outcome.exit_code, 0);
}

#[test]
fn a_spec_outside_a_repository_does_not_exit_zero() {
    let id = next_id();
    let dir = std::env::temp_dir().join(format!("mc-tlc-norepo-{}-{id}", std::process::id()));
    if has_git_parent(&dir) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    std::fs::create_dir_all(&dir).expect("dir");
    let spec = dir.join("Witness.tla");
    std::fs::write(&spec, "---- MODULE Witness ----\n====\n").expect("spec");
    std::fs::write(dir.join("Witness.cfg"), "SPECIFICATION Spec\n").expect("cfg");
    let args = [
        OsString::from("tlc"),
        OsString::from("run"),
        OsString::from("--spec"),
        spec.into_os_string(),
        OsString::from("--java"),
        witness().into_os_string(),
    ];
    let request = CommandRequest {
        pin_text: tlc::PIN_TEXT,
        java_home: None,
        cache_root: &dir,
        args: &args,
        env: &[],
    };
    let outcome = invoke(&request);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(outcome.end, Some(RunEnd::CouldNotRun));
    assert_eq!(outcome.exit_code, COULD_NOT_RUN_EXIT);
    assert_ne!(outcome.exit_code, 0);
}

#[test]
fn zero_workers_and_zero_heap_are_not_a_request() {
    let fixture = Fixture::new("Witness.cfg");
    let mut workers = command_args(&fixture, &[]);
    set_flag(&mut workers, "--workers", "0");
    let workers = run_with(&fixture, &workers, 0, None);
    assert_eq!(workers.exit_code, outcome::exits::USAGE);
    assert!(workers.message.contains("slot width is zero"));
    assert!(workers.end.is_none());
    let mut heap = command_args(&fixture, &[]);
    set_flag(&mut heap, "--heap-gb", "0");
    let heap = run_with(&fixture, &heap, 0, None);
    assert_eq!(heap.exit_code, outcome::exits::USAGE);
    assert!(heap.message.contains("requested heap is zero"));
    assert!(heap.end.is_none());
    assert!(!fixture.root.join(".scratch").exists());
}

#[test]
fn omitted_workers_and_heap_use_the_defaults() {
    let fixture = Fixture::new("Witness.cfg");
    let mut args = command_args(&fixture, &[]);
    without_flags(&mut args, &["--workers", "--heap-gb"]);
    let outcome = run_with(&fixture, &args, 0, None);
    assert_eq!(outcome.exit_code, 0, "{}", outcome.message);
    let width = std::thread::available_parallelism()
        .map(|count| u32::try_from(count.get()).unwrap_or(1))
        .unwrap_or(1)
        .max(1);
    let text = log_text(&outcome);
    assert!(
        text.contains(&format!("arg:-XX:ActiveProcessorCount={width}")),
        "{text}"
    );
    assert!(text.contains("arg:-Xmx1g"), "{text}");
}

#[test]
fn a_missing_sibling_config_is_usage_and_does_not_start() {
    let fixture = Fixture::new("Witness.cfg");
    std::fs::remove_file(fixture.spec.with_extension("cfg")).expect("remove cfg");
    let outcome = run(&fixture, &[], 0);
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert!(outcome.end.is_none());
    assert!(outcome.log.is_none());
    assert!(!fixture.root.join(".scratch").exists());
}

#[test]
fn the_binary_rejects_a_missing_spec_with_the_usage_exit() {
    let output = Command::new(env!("CARGO_BIN_EXE_master-control"))
        .args(["tlc", "run"])
        .output()
        .expect("binary");
    assert_eq!(output.status.code(), Some(outcome::exits::USAGE));
    let text = String::from_utf8(output.stdout).expect("stdout");
    assert!(text.contains("usage"), "{text}");
    assert!(!outcome::classify(RunEnd::Exited(outcome::exits::USAGE)).passed());
}

fn has_git_parent(path: &Path) -> bool {
    let mut dir = path;
    while let Some(parent) = dir.parent() {
        if parent.join(".git").exists() {
            return true;
        }
        dir = parent;
    }
    false
}
