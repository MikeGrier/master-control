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

/// `ResumeThread` returns this when the thread was not resumed.
#[cfg(windows)]
const RESUME_FAILED: u32 = u32::MAX;

/// Why `java` did not produce an exit.
///
/// [`Ok`][Result::Ok] from [`execute`] is TLC's exit, including a non-zero
/// one. These variants are not that exit, and none of them is success.
#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    JavaNotAbsolute,
    JarNotAbsolute,
    Log,
    Spawn,
    NoExit,
    Containment(ContainmentError),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::JavaNotAbsolute => write!(f, "java path is not absolute"),
            Self::JarNotAbsolute => write!(f, "jar path is not absolute"),
            Self::Log => write!(f, "run log could not be opened"),
            Self::Spawn => write!(f, "java could not be started"),
            Self::NoExit => write!(f, "java produced no exit"),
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
/// `stderr`. The value in [`Ok`][Result::Ok] is the process exit. A non-zero
/// exit is not rewritten. A start that produces no exit is [`Err`].
pub fn execute<O, E>(request: &Request<'_>, stdout: O, stderr: E) -> Result<i32, StartError>
where
    O: Write + Send,
    E: Write + Send,
{
    if !request.java.is_absolute() {
        return Err(StartError::JavaNotAbsolute);
    }
    if !request.jar.is_absolute() {
        return Err(StartError::JarNotAbsolute);
    }
    let mut containment =
        Containment::create(Policy::foreground()).map_err(StartError::Containment)?;
    let log = open_log(request.log)?;
    let argv = command_line(request.jar, &request.run.arguments(), request.tlc_args);
    let mut child = spawn_in(
        &mut containment,
        request.java,
        &argv,
        request.working_dir,
        request.env,
    )?;
    let child_out = child.stdout.take().ok_or(StartError::Spawn)?;
    let child_err = child.stderr.take().ok_or(StartError::Spawn)?;
    let log = Mutex::new(log);
    let stdout = Mutex::new(stdout);
    let stderr = Mutex::new(stderr);
    let status = thread::scope(|scope| {
        scope.spawn(|| copy_stream(child_out, &log, &stdout));
        scope.spawn(|| copy_stream(child_err, &log, &stderr));
        // Armed before wait. The child is not in this process's foreground
        // group, so a console stop does not reach it unless this handler
        // kills the recorded tree. The handler does not exit this process.
        let stop = containment.arm_foreground_stop();
        let waited = child.wait();
        containment.reap_tree();
        drop(stop);
        // Kill any descendant that still holds a pipe, then let the scope
        // join the copiers. The kill is not TLC's exit: `java` has already
        // been waited.
        drop(containment);
        waited
    });
    match status {
        Ok(status) => status.code().ok_or(StartError::NoExit),
        Err(_) => Err(StartError::Spawn),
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
        let _ = child.kill();
        let _ = child.wait();
        return Err(StartError::Containment(error));
    }
    #[cfg(windows)]
    if let Err(error) = resume_primary_thread(child.id()) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(child)
}

/// Resume the only thread a `CREATE_SUSPENDED` process has.
///
/// `Command` does not return that thread handle. The snapshot is the process's
/// thread list; the process has not executed, so it has one thread.
#[cfg(windows)]
fn resume_primary_thread(pid: u32) -> Result<(), StartError> {
    use windows_sys::Win32::Foundation::{CloseHandle, FALSE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    let thread_id = primary_thread_id(pid)?;
    let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, FALSE, thread_id) };
    if thread.is_null() || thread == INVALID_HANDLE_VALUE {
        return Err(StartError::Spawn);
    }
    // CREATE_SUSPENDED starts the count at one. Resume until the count just
    // observed was one, so a higher count does not leave the process stopped.
    let mut previous = unsafe { ResumeThread(thread) };
    while previous != RESUME_FAILED && previous > 1 {
        previous = unsafe { ResumeThread(thread) };
    }
    unsafe { CloseHandle(thread) };
    if previous == RESUME_FAILED {
        Err(StartError::Spawn)
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn primary_thread_id(pid: u32) -> Result<u32, StartError> {
    use windows_sys::Win32::Foundation::{CloseHandle, FALSE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };

    // A just-created thread can be absent from the first snapshot.
    for _ in 0..50 {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(StartError::Spawn);
        }
        let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut found = None;
        let mut more = unsafe { Thread32First(snapshot, &mut entry) };
        while more != FALSE {
            if entry.th32OwnerProcessID == pid {
                found = Some(entry.th32ThreadID);
                break;
            }
            more = unsafe { Thread32Next(snapshot, &mut entry) };
        }
        unsafe { CloseHandle(snapshot) };
        if let Some(thread_id) = found {
            return Ok(thread_id);
        }
        std::thread::yield_now();
    }
    Err(StartError::Spawn)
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
