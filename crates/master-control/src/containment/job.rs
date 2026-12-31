// Copyright (c) Michael Grier.

use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS,
    GetLastError, HANDLE, SetLastError,
};
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_AFFINITY,
    JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
};

use super::{CapReport, ContainmentError, Enforcement, KillOnClose, PinReport, Policy};

/// Status `TerminateJobObject` stamps on every process in the tree.
const TREE_KILLED: u32 = 1;

const BREAKAWAY: u32 = JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;

pub struct Job {
    handle: HANDLE,
    enforcement: Enforcement,
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // The handle is the one CreateJobObjectW returned to this object.
            unsafe { CloseHandle(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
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
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), name_ptr) };
        if handle.is_null() {
            return Err(ContainmentError::Create);
        }
        if !name_ptr.is_null() {
            // CreateJobObjectW returns the existing object and sets this error
            // when the name is taken. That handle is not a new job.
            let existing = unsafe { GetLastError() };
            if existing == ERROR_ALREADY_EXISTS {
                unsafe { CloseHandle(handle) };
                return Err(ContainmentError::NameInUse);
            }
        }

        let mut flags = 0;
        if policy.kill_on_close {
            flags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        }
        let memory = match policy.memory_cap_bytes {
            Some(bytes) => {
                let cap = match usize::try_from(bytes) {
                    Ok(cap) => cap,
                    Err(_) => {
                        unsafe { CloseHandle(handle) };
                        return Err(ContainmentError::CapTooLarge);
                    }
                };
                flags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
                Some(cap)
            }
            None => None,
        };
        if let Err(error) = set_limits(handle, flags, memory) {
            unsafe { CloseHandle(handle) };
            return Err(error);
        }
        let read_back = match query_limits(handle) {
            Ok(info) => info,
            Err(error) => {
                unsafe { CloseHandle(handle) };
                return Err(error);
            }
        };
        let got = read_back.BasicLimitInformation.LimitFlags;
        if got & BREAKAWAY != 0 || got & JOB_OBJECT_LIMIT_AFFINITY != 0 {
            unsafe { CloseHandle(handle) };
            return Err(if got & BREAKAWAY != 0 {
                ContainmentError::BreakawayEnabled
            } else {
                ContainmentError::Limit
            });
        }
        if policy.kill_on_close && got & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE == 0 {
            unsafe { CloseHandle(handle) };
            return Err(ContainmentError::Limit);
        }
        let memory_cap = match memory {
            None => CapReport::NotRequested,
            Some(cap) => {
                if read_back.JobMemoryLimit != cap || got & JOB_OBJECT_LIMIT_JOB_MEMORY == 0 {
                    unsafe { CloseHandle(handle) };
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

    pub fn raw_handle(&self) -> HANDLE {
        self.handle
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
        let assigned = unsafe { AssignProcessToJobObject(self.handle, process) };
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
        let killed = unsafe { TerminateJobObject(self.handle, TREE_KILLED) };
        if killed == 0 {
            Err(ContainmentError::Kill)
        } else {
            Ok(())
        }
    }

    #[cfg(test)]
    pub fn limit_flags(&self) -> Result<u32, ContainmentError> {
        Ok(query_limits(self.handle)?.BasicLimitInformation.LimitFlags)
    }

    #[cfg(test)]
    pub fn memory_limit(&self) -> Result<usize, ContainmentError> {
        Ok(query_limits(self.handle)?.JobMemoryLimit)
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

/// Duplicate of the armed job. Drop of the job closes its own handle and
/// must not close this one while the handler can still call
/// `TerminateJobObject`.
static ARMED_JOB: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
static HANDLER_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Record a duplicate of `handle` and install the console handler if this
/// process has not already armed a run.
///
/// A second run does not replace the recorded handle. The handler terminates
/// the recorded job and returns without ending this process, so the thread
/// that waited can still reap and join.
pub fn arm_stop(handle: HANDLE) -> Option<HANDLE> {
    if handle.is_null() {
        return None;
    }
    let mut duplicate = std::ptr::null_mut();
    let copied = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            handle,
            GetCurrentProcess(),
            &mut duplicate,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    if copied == 0 || duplicate.is_null() {
        return None;
    }
    if ARMED_JOB
        .compare_exchange(
            std::ptr::null_mut(),
            duplicate,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
    {
        unsafe { CloseHandle(duplicate) };
        return None;
    }
    if HANDLER_INSTALLED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        unsafe { SetConsoleCtrlHandler(Some(console_stop), 1) };
    }
    Some(duplicate)
}

/// Close `handle` only when it is still the recorded duplicate. Another
/// run's duplicate is left in place.
pub fn disarm_stop(handle: HANDLE) {
    if ARMED_JOB
        .compare_exchange(
            handle,
            std::ptr::null_mut(),
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_ok()
        && !handle.is_null()
    {
        unsafe { CloseHandle(handle) };
    }
}

unsafe extern "system" fn console_stop(ctrl: u32) -> i32 {
    if ctrl == CTRL_C_EVENT || ctrl == CTRL_BREAK_EVENT {
        let handle = ARMED_JOB.load(Ordering::Acquire);
        if !handle.is_null() {
            // The recorded value is a live duplicate of the armed job.
            unsafe { TerminateJobObject(handle, TREE_KILLED) };
        }
        return 1;
    }
    0
}
