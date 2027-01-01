// Copyright (c) Michael Grier.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;

use crate::containment::{Containment, ContainmentError, Policy};

use super::{ForegroundRun, command_line};

const TEE_CHUNK: usize = 8 * 1024;

/// Why `java` did not produce an exit.
///
/// [`Ok`][Result::Ok] from [`execute`] is how the process ended, including a
/// non-zero TLC exit and a console stop. These variants are not that ending,
/// and none of them is success.
#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    JavaNotAbsolute,
    JarNotAbsolute,
    Log,
    Spawn,
    NoExit,
    /// Another foreground run already reserved the stop slot. This start did
    /// not spawn.
    ForegroundBusy,
    Containment(ContainmentError),
}

/// How the waited process ended.
///
/// [`Stopped`][ProcessEnd::Stopped] is the stop handler's claim. It is not a
/// process status, so a job kill's exit and a signal death are not reported
/// as TLC's code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessEnd {
    Exited(i32),
    Stopped,
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::JavaNotAbsolute => write!(f, "java path is not absolute"),
            Self::JarNotAbsolute => write!(f, "jar path is not absolute"),
            Self::Log => write!(f, "run log could not be opened"),
            Self::Spawn => write!(f, "java could not be started"),
            Self::NoExit => write!(f, "java produced no exit"),
            Self::ForegroundBusy => write!(f, "a foreground run is already reserved"),
            Self::Containment(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for StartError {}

/// One foreground start. The paths are the ones the resolver already checked.
pub struct Request<'a> {
    pub java: &'a Path,
    pub jar: &'a Path,
    pub run: &'a ForegroundRun,
    pub working_dir: &'a Path,
    pub log: &'a Path,
    pub tlc_args: &'a [OsString],
    /// Set on the child only. The rest of the environment is inherited.
    pub env: &'a [(OsString, OsString)],
}

/// Start the pinned `java` inside a new containment object and wait for it.
///
/// Both streams are copied to `log` as the bytes arrive, and to `stdout` and
/// `stderr`. The value in [`Ok`][Result::Ok] is how the process ended. A
/// non-zero exit is not rewritten. A console stop is [`ProcessEnd::Stopped`],
/// not that exit. A start that produces no exit and was not stopped is
/// [`Err`].
pub fn execute<O, E>(request: &Request<'_>, stdout: O, stderr: E) -> Result<ProcessEnd, StartError>
where
    O: Write + Send,
    E: Write + Send,
{
    #[cfg(test)]
    let _stop_tests = crate::containment::stop_slot_test_lock();
    if !request.java.is_absolute() {
        return Err(StartError::JavaNotAbsolute);
    }
    if !request.jar.is_absolute() {
        return Err(StartError::JarNotAbsolute);
    }
    let mut containment =
        Containment::create(Policy::foreground()).map_err(StartError::Containment)?;
    // Reserved before the log and the spawn. A second run does not launch a
    // tree the handler cannot name.
    let stop = containment
        .reserve_foreground_stop()
        .ok_or(StartError::ForegroundBusy)?;
    if stop.stop_requested() {
        return Ok(ProcessEnd::Stopped);
    }
    let log = open_log(request.log)?;
    let argv = command_line(request.jar, &request.run.arguments(), request.tlc_args);
    let mut child = match spawn_in(
        &mut containment,
        request.java,
        &argv,
        request.working_dir,
        request.env,
    ) {
        Ok(child) => child,
        Err(error) => {
            return if stop.stop_requested() {
                Ok(ProcessEnd::Stopped)
            } else {
                Err(error)
            };
        }
    };
    // Publish names the group. A stop claimed while it was unnamed is applied
    // by that publish, before this process waits.
    #[cfg(unix)]
    if let Ok(pgid) = i32::try_from(child.id()) {
        stop.publish_group(pgid);
    }
    let child_out = child.stdout.take().ok_or(StartError::Spawn)?;
    let child_err = child.stderr.take().ok_or(StartError::Spawn)?;
    let log = Mutex::new(log);
    let stdout = Mutex::new(stdout);
    let stderr = Mutex::new(stderr);
    let status = thread::scope(|scope| {
        scope.spawn(|| copy_stream(child_out, &log, &stdout));
        scope.spawn(|| copy_stream(child_err, &log, &stderr));
        // The child is not in this process's foreground group, so a console
        // stop does not reach it unless the reserved handler kills the
        // recorded tree. The handler does not exit this process.
        let waited = child.wait();
        containment.reap_tree();
        let stopped = stop.finish_wait();
        // The tree is killed before the reservation is released. A signal
        // after that release has the previous disposition, and the recorded
        // tree is already dead. Both drops stay inside this scope, so the
        // copiers are still joined after the pipes close.
        drop(containment);
        drop(stop);
        (waited, stopped)
    });
    match status {
        (Ok(status), stopped) => process_end(stopped, status.code()),
        (Err(_), true) => Ok(ProcessEnd::Stopped),
        (Err(_), false) => Err(StartError::Spawn),
    }
}

/// Name the wait. A claimed stop wins over the status, including a missing
/// code and a job-kill status.
pub(super) fn process_end(stopped: bool, code: Option<i32>) -> Result<ProcessEnd, StartError> {
    if stopped {
        Ok(ProcessEnd::Stopped)
    } else {
        code.map(ProcessEnd::Exited).ok_or(StartError::NoExit)
    }
}

fn open_log(path: &Path) -> Result<std::fs::File, StartError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|_| StartError::Log)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|_| StartError::Log)
}

fn spawn_in(
    containment: &mut Containment,
    java: &Path,
    argv: &[OsString],
    working_dir: &Path,
    env: &[(OsString, OsString)],
) -> Result<Child, StartError> {
    let mut command = Command::new(java);
    command
        .args(argv)
        .current_dir(working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .envs(env.iter().map(|(key, value)| (key, value)));
    // SAFETY: this closure runs in the child after fork and before exec, and
    // no other thread is running there. That is the contract of both
    // `pre_exec` and `enter_own_process_group`. The child is in its own group
    // before it can create a grandchild in this process's group. The parent
    // add below records that group.
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| crate::containment::enter_own_process_group());
    }
    // Suspended until add returns. The process cannot create a child before
    // it is in the job.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_SUSPENDED;
        command.creation_flags(CREATE_SUSPENDED);
    }
    let mut child = command.spawn().map_err(|_| StartError::Spawn)?;
    if let Err(error) = containment.add(child.id()) {
        crate::containment::kill_unrecorded_group(child.id());
        let _ = child.kill();
        let _ = child.wait();
        return Err(StartError::Containment(error));
    }
    #[cfg(windows)]
    if !crate::containment::resume_member_unless_stopped(containment, child.id()) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(StartError::Spawn);
    }
    Ok(child)
}

fn copy_stream(mut stream: impl Read, log: &Mutex<std::fs::File>, passthrough: &Mutex<impl Write>) {
    let mut buf = [0u8; TEE_CHUNK];
    loop {
        let read = match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        let chunk = &buf[..read];
        write_chunk(log, chunk);
        write_chunk(passthrough, chunk);
    }
}

fn write_chunk(target: &Mutex<impl Write>, chunk: &[u8]) {
    let Ok(mut writer) = target.lock() else {
        return;
    };
    let _ = writer.write_all(chunk);
    let _ = writer.flush();
}
