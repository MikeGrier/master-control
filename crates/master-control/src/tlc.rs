// Copyright (c) Michael Grier.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::launch::{ForegroundRun, HeapGib, LaunchError, ProcessEnd, Request, Slot, execute};
use crate::outcome::{self, Outcome, RunEnd};
use crate::toolchain::{self, ResolveError};

/// The pin that travels with this binary. Changing the JDK digest is a
/// breaking change. The TLC entry names a release and a download URL.
pub const PIN_TEXT: &str = include_str!("../tlc-toolchain.json");

/// Process exit when `java` produced no exit.
///
/// This is not a TLC code. TLC can exit with the same value; the printed name
/// `could-not-run` is what says this process never produced that exit.
pub const COULD_NOT_RUN_EXIT: i32 = 1;

const DEFAULT_HEAP_GIB: u32 = 1;
const SCRATCH_RESERVE_ATTEMPTS: u32 = 8;
const VERB: &str = "tlc";
const ACTION: &str = "run";
const SPEC_FLAG: &str = "--spec";
const CONFIG_FLAG: &str = "--config";
const WORKERS_FLAG: &str = "--workers";
const HEAP_FLAG: &str = "--heap-gb";
const JAVA_FLAG: &str = "--java";
const TLC_CONFIG: &str = "-config";

/// What the foreground command decided, before the process exits.
#[derive(Debug, PartialEq, Eq)]
pub struct CommandOutcome {
    /// `None` when TLC was not started. A toolchain or usage refusal is `None`.
    pub end: Option<RunEnd>,
    pub outcome: Outcome,
    pub exit_code: i32,
    pub message: String,
    pub log: Option<PathBuf>,
    pub metadir: Option<PathBuf>,
}

impl CommandOutcome {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            end: None,
            outcome: Outcome::Usage,
            exit_code: outcome::exits::USAGE,
            message: message.into(),
            log: None,
            metadir: None,
        }
    }
}

/// Arguments the binary already split. `java_home` is used only when `--java`
/// is absent. `PATH` is not searched.
pub struct CommandRequest<'a> {
    pub pin_text: &'a str,
    pub java_home: Option<&'a Path>,
    pub cache_root: &'a Path,
    pub args: &'a [OsString],
    pub env: &'a [(OsString, OsString)],
}

struct Parsed {
    spec: PathBuf,
    config: Option<PathBuf>,
    workers: Option<u32>,
    heap_gib: Option<u32>,
    java: Option<PathBuf>,
}

struct Prepared {
    java: PathBuf,
    jar: PathBuf,
    run: ForegroundRun,
    working_dir: PathBuf,
    log: PathBuf,
    metadir: PathBuf,
    tlc_args: Vec<OsString>,
}

/// Run one foreground TLC command.
///
/// TLC's exit is returned unchanged. A start that produces no exit is
/// [`RunEnd::CouldNotRun`] and [`COULD_NOT_RUN_EXIT`], never `0`. A usage or
/// toolchain refusal is exit [`outcome::exits::USAGE`] and does not start `java`.
pub fn run_command<O, E>(request: &CommandRequest<'_>, stdout: O, stderr: E) -> CommandOutcome
where
    O: Write + Send,
    E: Write + Send,
{
    let parsed = match parse_args(request.args) {
        Ok(parsed) => parsed,
        Err(message) => return CommandOutcome::usage(message),
    };
    let prepared = match prepare(request, &parsed) {
        Ok(prepared) => prepared,
        Err(outcome) => return outcome,
    };
    launch_prepared(&prepared, request.env, stdout, stderr)
}

fn prepare(request: &CommandRequest<'_>, parsed: &Parsed) -> Result<Prepared, CommandOutcome> {
    let spec = absolute_file(&parsed.spec)?;
    let config = match &parsed.config {
        Some(path) => absolute_file(path)?,
        None => {
            let sibling = spec.with_extension("cfg");
            absolute_file(&sibling)?
        }
    };
    if spec.to_str().is_none() || config.to_str().is_none() {
        return Err(launch_usage(LaunchError::PathNotUnicode));
    }
    let working_dir = spec
        .parent()
        .ok_or_else(|| CommandOutcome::usage("spec has no directory"))?
        .to_path_buf();
    let root = repository_root(&spec)
        .ok_or_else(|| could_not_run("spec is not in a repository", None, None))?;
    let relative = scratch_relative(&root, &config)?;
    let width = parsed.workers.unwrap_or_else(default_workers);
    let heap = parsed.heap_gib.unwrap_or(DEFAULT_HEAP_GIB);
    let slot = Slot::new(width, HeapGib::new(heap).map_err(launch_usage)?).map_err(launch_usage)?;
    let java = java_path(parsed, request.java_home)?;
    let pin = toolchain::parse_pin(request.pin_text).map_err(resolve_usage)?;
    let resolved = toolchain::resolve_with_overlay(&pin, &java, request.cache_root, request.env)
        .map_err(resolve_usage)?;
    let (log, metadir) = allocate_scratch(&root, relative)?;
    let run = ForegroundRun::new(slot, &metadir).map_err(|error| {
        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_dir(&metadir);
        launch_usage(error)
    })?;
    let tlc_args = tlc_args(&spec, &config, &working_dir)?;
    Ok(Prepared {
        java: resolved.java,
        jar: resolved.jar,
        run,
        working_dir,
        log,
        metadir,
        tlc_args,
    })
}

fn launch_prepared<O, E>(
    prepared: &Prepared,
    env: &[(OsString, OsString)],
    stdout: O,
    stderr: E,
) -> CommandOutcome
where
    O: Write + Send,
    E: Write + Send,
{
    let request = Request {
        java: &prepared.java,
        jar: &prepared.jar,
        run: &prepared.run,
        working_dir: &prepared.working_dir,
        log: &prepared.log,
        tlc_args: &prepared.tlc_args,
        env,
    };
    match execute(&request, stdout, stderr) {
        Ok(ProcessEnd::Exited(code)) => ended(
            RunEnd::Exited(code),
            String::new(),
            Some(prepared.log.clone()),
            Some(prepared.metadir.clone()),
        ),
        Ok(ProcessEnd::Stopped) => ended(
            RunEnd::Stopped,
            String::new(),
            Some(prepared.log.clone()),
            Some(prepared.metadir.clone()),
        ),
        Err(error) => could_not_run(
            error.to_string(),
            Some(prepared.log.clone()),
            Some(prepared.metadir.clone()),
        ),
    }
}

fn tlc_args(
    spec: &Path,
    config: &Path,
    working_dir: &Path,
) -> Result<Vec<OsString>, CommandOutcome> {
    let spec_name = spec
        .file_name()
        .ok_or_else(|| CommandOutcome::usage("spec has no file name"))?;
    let config_arg = if config.parent() == Some(working_dir) {
        config
            .file_name()
            .ok_or_else(|| CommandOutcome::usage("config has no file name"))?
            .to_os_string()
    } else {
        config.as_os_str().to_os_string()
    };
    Ok(vec![
        spec_name.to_os_string(),
        OsString::from(TLC_CONFIG),
        config_arg,
    ])
}

fn java_path(parsed: &Parsed, java_home: Option<&Path>) -> Result<PathBuf, CommandOutcome> {
    if let Some(java) = &parsed.java {
        return Ok(java.clone());
    }
    let Some(home) = java_home else {
        return Err(CommandOutcome::usage(
            "java path is not set; pass --java or set JAVA_HOME",
        ));
    };
    Ok(home.join("bin").join(java_file_name()))
}

fn java_file_name() -> &'static str {
    if cfg!(windows) { "java.exe" } else { "java" }
}

fn default_workers() -> u32 {
    std::thread::available_parallelism()
        .map(|count| u32::try_from(count.get()).unwrap_or(1))
        .unwrap_or(1)
        .max(1)
}

/// Config path relative to the repository, checked before a toolchain resolve.
///
/// The identity is that relative path, not the config's file stem.
/// `spec/check.cfg` and `alternate/check.cfg` do not share a log.
fn scratch_relative<'a>(root: &Path, config: &'a Path) -> Result<&'a Path, CommandOutcome> {
    let relative = config.strip_prefix(root).map_err(|_| {
        CommandOutcome::usage("config is not in the repository that holds the spec")
    })?;
    if has_parent_component(relative) {
        return Err(unresolved_parent(config));
    }
    relative
        .file_name()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| CommandOutcome::usage("config has no name"))?;
    Ok(relative)
}

/// Create a log and a state directory that no other run already owns.
///
/// The token carries the clock, a process counter, and the process id. A
/// reused process id does not recreate the first path. `create_new` refuses
/// an existing log; `create_dir` refuses an existing state directory. A
/// collision retries. Any other IO error does not.
fn allocate_scratch(root: &Path, relative: &Path) -> Result<(PathBuf, PathBuf), CommandOutcome> {
    let file_name = relative
        .file_name()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| CommandOutcome::usage("config has no name"))?;
    let parent = relative.parent().unwrap_or(Path::new(""));
    let base = root.join(".scratch").join("tlc");
    let log_dir = base.join(parent);
    let state_parent = base.join("states").join(parent);
    std::fs::create_dir_all(&log_dir)
        .map_err(|_| could_not_run("state directory could not be created", None, None))?;
    std::fs::create_dir_all(&state_parent)
        .map_err(|_| could_not_run("state directory could not be created", None, None))?;
    for _ in 0..SCRATCH_RESERVE_ATTEMPTS {
        let token = run_token();
        let mut log_name = OsString::from(file_name);
        log_name.push(".");
        log_name.push(&token);
        log_name.push(".out");
        let mut state_name = OsString::from(file_name);
        state_name.push(".");
        state_name.push(&token);
        let log = log_dir.join(&log_name);
        let metadir = state_parent.join(&state_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&log)
        {
            Ok(file) => drop(file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                return Err(could_not_run(
                    "log could not be created",
                    Some(log),
                    Some(metadir),
                ));
            }
        }
        match std::fs::create_dir(&metadir) {
            Ok(()) => return Ok((log, metadir)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let _ = std::fs::remove_file(&log);
                continue;
            }
            Err(_) => {
                let _ = std::fs::remove_file(&log);
                return Err(could_not_run(
                    "state directory could not be created",
                    Some(log),
                    Some(metadir),
                ));
            }
        }
    }
    Err(could_not_run("run path could not be reserved", None, None))
}

fn run_token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}.{n:x}.{}", std::process::id())
}

fn repository_root(spec: &Path) -> Option<PathBuf> {
    let mut dir = spec.parent()?;
    loop {
        if dir.join(".git").exists() {
            return Some(dir.to_path_buf());
        }
        dir = dir.parent()?;
    }
}

fn has_parent_component(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
}

fn unresolved_parent(path: &Path) -> CommandOutcome {
    CommandOutcome::usage(format!(
        "{} contains an unresolved parent component",
        path.display()
    ))
}

fn absolute_file(path: &Path) -> Result<PathBuf, CommandOutcome> {
    if has_parent_component(path) {
        return Err(unresolved_parent(path));
    }
    let absolute = std::path::absolute(path)
        .map_err(|_| CommandOutcome::usage(format!("cannot read {}", path.display())))?;
    if has_parent_component(&absolute) {
        return Err(unresolved_parent(&absolute));
    }
    if !absolute.is_file() {
        return Err(CommandOutcome::usage(format!(
            "{} is not a file",
            absolute.display()
        )));
    }
    Ok(absolute)
}

fn parse_args(args: &[OsString]) -> Result<Parsed, String> {
    if args.len() < 2 || args[0] != VERB || args[1] != ACTION {
        return Err("usage: master-control tlc run --spec <path>".to_string());
    }
    let mut spec = None;
    let mut config = None;
    let mut workers = None;
    let mut heap_gib = None;
    let mut java = None;
    let mut index = 2;
    while index < args.len() {
        let flag = args[index]
            .to_str()
            .ok_or_else(|| "argument is not utf-8".to_string())?;
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("{flag} needs a value"))?;
        match flag {
            SPEC_FLAG => assign(&mut spec, PathBuf::from(value), flag)?,
            CONFIG_FLAG => assign(&mut config, PathBuf::from(value), flag)?,
            JAVA_FLAG => assign(&mut java, PathBuf::from(value), flag)?,
            WORKERS_FLAG => assign(&mut workers, parse_u32(value, flag)?, flag)?,
            HEAP_FLAG => assign(&mut heap_gib, parse_u32(value, flag)?, flag)?,
            _ => return Err(format!("unknown argument {flag}")),
        }
        index += 2;
    }
    let spec = spec.ok_or_else(|| "missing --spec".to_string())?;
    Ok(Parsed {
        spec,
        config,
        workers,
        heap_gib,
        java,
    })
}

fn assign<T>(slot: &mut Option<T>, value: T, flag: &str) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("{flag} was given twice"));
    }
    *slot = Some(value);
    Ok(())
}

fn parse_u32(value: &OsStr, flag: &str) -> Result<u32, String> {
    let text = value
        .to_str()
        .ok_or_else(|| format!("{flag} is not a number"))?;
    text.parse::<u32>()
        .map_err(|_| format!("{flag} is not a number"))
}

fn ended(
    end: RunEnd,
    message: String,
    log: Option<PathBuf>,
    metadir: Option<PathBuf>,
) -> CommandOutcome {
    let exit_code = match end {
        RunEnd::Exited(code) => code,
        RunEnd::CouldNotRun | RunEnd::Stopped | RunEnd::TimedOut => COULD_NOT_RUN_EXIT,
    };
    CommandOutcome {
        outcome: outcome::classify(end),
        end: Some(end),
        exit_code,
        message,
        log,
        metadir,
    }
}

fn could_not_run(
    message: impl Into<String>,
    log: Option<PathBuf>,
    metadir: Option<PathBuf>,
) -> CommandOutcome {
    ended(RunEnd::CouldNotRun, message.into(), log, metadir)
}

fn launch_usage(error: LaunchError) -> CommandOutcome {
    CommandOutcome::usage(error.to_string())
}

fn resolve_usage(error: ResolveError) -> CommandOutcome {
    let message = match error {
        ResolveError::MissingJar => {
            "tla2tools.jar is not in the cache; run master-control toolchain install".to_string()
        }
        other => other.to_string(),
    };
    CommandOutcome::usage(message)
}

#[cfg(test)]
mod tests;
