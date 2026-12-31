// Copyright (c) Michael Grier.

use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Mutex, MutexGuard};

use win_shared_os_owned_handle::SharedHandle;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, SetLastError,
};
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_AFFINITY,
    JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
};

use super::{CapReport, ContainmentError, Enforcement, KillOnClose, PinReport, Policy};

/// Status `TerminateJobObject` stamps on every process in the tree.
const TREE_KILLED: u32 = 1;

const BREAKAWAY: u32 = JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;

pub struct Job {
    /// The job `CreateJobObjectW` returned. Clones share that kernel handle.
    /// It closes when the last clone drops, which is when
    /// `KILL_ON_JOB_CLOSE` fires.
    handle: SharedHandle,
    enforcement: Enforcement,
}

impl Job {
    pub fn create(policy: &Policy) -> Result<Self, ContainmentError> {
        let wide = policy.name.as_ref().map(|name| wide_name(name));
        let name_ptr = wide
            .as_ref()
            .map(|name| name.as_ptr())
            .unwrap_or(std::ptr::null());
        // Null security uses the process default. A null name is an unnamed job.
        // Clear the last error first so a stale ERROR_ALREADY_EXISTS cannot
        // be read as a name collision.
        unsafe { SetLastError(0) };
        let created = unsafe { CreateJobObjectW(std::ptr::null(), name_ptr) };
        if created.is_null() {
            return Err(ContainmentError::Create);
        }
        if !name_ptr.is_null() {
            // CreateJobObjectW returns the existing object and sets this error
            // when the name is taken. That handle is not a new job.
            let existing = unsafe { GetLastError() };
            if existing == ERROR_ALREADY_EXISTS {
                unsafe { CloseHandle(created) };
                return Err(ContainmentError::NameInUse);
            }
        }
        // `created` is a new job this call owns. The shared handle closes it.
        let handle = SharedHandle::new(unsafe { OwnedHandle::from_raw_handle(created) });
        let raw = handle.as_raw_handle();

        let mut flags = 0;
        if policy.kill_on_close {
            flags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        }
        let memory = match policy.memory_cap_bytes {
            Some(bytes) => {
                let cap = match usize::try_from(bytes) {
                    Ok(cap) => cap,
                    Err(_) => return Err(ContainmentError::CapTooLarge),
                };
                flags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
                Some(cap)
            }
            None => None,
        };
        set_limits(raw, flags, memory)?;
        let read_back = query_limits(raw)?;
        let got = read_back.BasicLimitInformation.LimitFlags;
        if got & BREAKAWAY != 0 {
            return Err(ContainmentError::BreakawayEnabled);
        }
        if got & JOB_OBJECT_LIMIT_AFFINITY != 0 {
            return Err(ContainmentError::Limit);
        }
        if policy.kill_on_close && got & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE == 0 {
            return Err(ContainmentError::Limit);
        }
        let memory_cap = match memory {
            None => CapReport::NotRequested,
            Some(cap) => {
                if read_back.JobMemoryLimit != cap || got & JOB_OBJECT_LIMIT_JOB_MEMORY == 0 {
                    return Err(ContainmentError::Limit);
                }
                CapReport::Applied
            }
        };
        Ok(Self {
            handle,
            enforcement: Enforcement {
                memory_cap,
                cpu_pin: if policy.cpu_pin {
                    PinReport::ControlNotChosen
                } else {
                    PinReport::NotRequested
                },
                kill_on_close: if policy.kill_on_close {
                    KillOnClose::Kernel
                } else {
                    KillOnClose::Off
                },
            },
        })
    }

    pub fn enforcement(&self) -> Enforcement {
        self.enforcement
    }

    pub fn add(&mut self, pid: u32) -> Result<(), ContainmentError> {
        let access = PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
        // The handle is closed before this function returns, on every path.
        let process = unsafe { OpenProcess(access, 0, pid) };
        if process.is_null() {
            return Err(ContainmentError::Add);
        }
        let mut already = 0;
        let queried = unsafe { IsProcessInJob(process, std::ptr::null_mut(), &mut already) };
        let assigned = unsafe { AssignProcessToJobObject(self.handle.as_raw_handle(), process) };
        // Read the assign failure before CloseHandle replaces the last error.
        let denied = if assigned == 0 {
            unsafe { GetLastError() }
        } else {
            0
        };
        unsafe { CloseHandle(process) };
        if assigned != 0 {
            return Ok(());
        }
        if queried != 0 && already != 0 && denied == ERROR_ACCESS_DENIED {
            return Err(ContainmentError::AlreadyInJob);
        }
        Err(ContainmentError::Add)
    }

    pub fn kill_tree(&mut self) -> Result<(), ContainmentError> {
        // The handle is the job this object created. The status is the one
        // every process in the tree receives.
        let killed = unsafe { TerminateJobObject(self.handle.as_raw_handle(), TREE_KILLED) };
        if killed == 0 {
            Err(ContainmentError::Kill)
        } else {
            Ok(())
        }
    }

    #[cfg(test)]
    pub fn limit_flags(&self) -> Result<u32, ContainmentError> {
        Ok(query_limits(self.handle.as_raw_handle())?
            .BasicLimitInformation
            .LimitFlags)
    }

    #[cfg(test)]
    pub fn memory_limit(&self) -> Result<usize, ContainmentError> {
        Ok(query_limits(self.handle.as_raw_handle())?.JobMemoryLimit)
    }
}

fn wide_name(name: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.push(0);
    wide
}

fn set_limits(handle: HANDLE, flags: u32, memory: Option<usize>) -> Result<(), ContainmentError> {
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = flags;
    if let Some(cap) = memory {
        info.JobMemoryLimit = cap;
    }
    // `info` is a live extended-limit struct. The class matches that layout.
    let set = unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set == 0 {
        Err(ContainmentError::Limit)
    } else {
        Ok(())
    }
}

fn query_limits(handle: HANDLE) -> Result<JOBOBJECT_EXTENDED_LIMIT_INFORMATION, ContainmentError> {
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    let read = unsafe {
        QueryInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            &mut info as *mut _ as *mut _,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            std::ptr::null_mut(),
        )
    };
    if read == 0 {
        Err(ContainmentError::Limit)
    } else {
        Ok(info)
    }
}

struct Armed {
    job: Option<SharedHandle>,
    handler_installed: bool,
}

fn slot() -> &'static Mutex<Armed> {
    static SLOT: Mutex<Armed> = Mutex::new(Armed {
        job: None,
        handler_installed: false,
    });
    &SLOT
}

fn lock() -> MutexGuard<'static, Armed> {
    slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One reference to the armed job. The kernel handle stays open while any
/// clone, including the [`Job`], still exists.
#[derive(Clone)]
pub struct StopToken(SharedHandle);

impl StopToken {
    #[cfg(test)]
    pub(super) fn from_job(job: &Job) -> Self {
        Self(job.handle.clone())
    }

    #[cfg(test)]
    pub(super) fn still_open(&self) -> bool {
        query_limits(self.0.as_raw_handle()).is_ok()
    }
}

/// Record a reference to `job` and install the console handler if this
/// process has not already armed a run.
///
/// The lock is held only while that reference is taken. A second run does
/// not replace the recorded job. The handler terminates the recorded job and
/// returns without ending this process, so the thread that waited can still
/// reap and join.
pub fn arm_stop(job: &Job) -> Option<StopToken> {
    let mut armed = lock();
    if armed.job.is_some() {
        return None;
    }
    if !armed.handler_installed {
        // Install before publishing so a handler that starts during install
        // waits on this lock and then sees the job.
        let installed = unsafe { SetConsoleCtrlHandler(Some(console_stop), 1) };
        if installed == 0 {
            return None;
        }
        armed.handler_installed = true;
    }
    super::stop_phase::begin();
    let share = job.handle.clone();
    armed.job = Some(share.clone());
    Some(StopToken(share))
}

/// Drop the recorded reference when it is this run's. Another run's
/// reference is left in place. The kernel handle stays open while `token`
/// or the [`Job`] still holds one.
pub fn disarm_stop(token: &StopToken) {
    let mut armed = lock();
    let matches = armed
        .job
        .as_ref()
        .is_some_and(|job| job.same_handle(&token.0));
    if matches {
        armed.job = None;
        super::stop_phase::reset();
    }
}

#[cfg(test)]
pub(super) fn deliver_console_stop() -> i32 {
    unsafe { console_stop(CTRL_C_EVENT) }
}

unsafe extern "system" fn console_stop(ctrl: u32) -> i32 {
    if ctrl != CTRL_C_EVENT && ctrl != CTRL_BREAK_EVENT {
        return 0;
    }
    // Claim while this lock still names the cloned job. A later reservation
    // cannot begin until the lock is released, so the claim cannot land on
    // that reservation. TerminateJobObject runs after the lock is released,
    // on the clone.
    let job = {
        let armed = lock();
        let Some(job) = armed.job.clone() else {
            return 0;
        };
        let _claimed = super::stop_phase::claim_stop();
        job
    };
    unsafe { TerminateJobObject(job.as_raw_handle(), TREE_KILLED) };
    1
}

/// `ResumeThread` returns this when the thread was not resumed.
const RESUME_FAILED: u32 = u32::MAX;

/// Resume the only thread a `CREATE_SUSPENDED` process has.
///
/// `Command` does not return that thread handle. The snapshot is the process's
/// thread list; the process has not executed, so it has one thread.
pub(crate) fn resume_primary_thread(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, FALSE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    let Some(thread_id) = primary_thread_id(pid) else {
        return false;
    };
    let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, FALSE, thread_id) };
    if thread.is_null() || thread == INVALID_HANDLE_VALUE {
        return false;
    }
    // CREATE_SUSPENDED starts the count at one. Resume until the count just
    // observed was one, so a higher count does not leave the process stopped.
    let mut previous = unsafe { ResumeThread(thread) };
    while previous != RESUME_FAILED && previous > 1 {
        previous = unsafe { ResumeThread(thread) };
    }
    unsafe { CloseHandle(thread) };
    previous != RESUME_FAILED
}

fn primary_thread_id(pid: u32) -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, FALSE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };

    // A just-created thread can be absent from the first snapshot.
    for _ in 0..50 {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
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
        if found.is_some() {
            return found;
        }
        std::thread::yield_now();
    }
    None
}
