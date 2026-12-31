// Copyright (c) Michael Grier.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use super::{ContainmentError, Enforcement, Policy, process_group_enforcement};

/// A process group. The group id is the first added process. There is no
/// memory cap and no CPU pin; the report says so.
pub struct ProcessGroup {
    pgid: Option<i32>,
    kill_on_drop: bool,
    enforcement: Enforcement,
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if self.kill_on_drop {
            let _ = self.kill_tree();
        }
    }
}

impl ProcessGroup {
    pub fn create(policy: &Policy) -> Self {
        Self {
            pgid: None,
            kill_on_drop: policy.kill_on_close,
            enforcement: process_group_enforcement(policy),
        }
    }

    pub fn enforcement(&self) -> Enforcement {
        self.enforcement
    }

    pub fn pgid(&self) -> Option<i32> {
        self.pgid
    }

    pub fn add(&mut self, pid: u32) -> Result<(), ContainmentError> {
        let pid = i32::try_from(pid).map_err(|_| ContainmentError::BadPid)?;
        let pgid = self.pgid.unwrap_or(pid);
        // `pid` is a child of this process. The group id is that child's pid
        // for the first add. The child also enters the group after fork and
        // before exec. A parent `setpgid` after that exec fails; `getpgid`
        // still reports the group, and that group is this object.
        let rc = unsafe { libc::setpgid(pid, pgid) };
        if rc != 0 {
            let current = unsafe { libc::getpgid(pid) };
            if current != pgid {
                return Err(ContainmentError::Add);
            }
        }
        self.pgid = Some(pgid);
        Ok(())
    }

    pub fn kill_tree(&mut self) -> Result<(), ContainmentError> {
        let Some(pgid) = self.pgid else {
            return Ok(());
        };
        if pgid <= 0 {
            return Err(ContainmentError::Kill);
        }
        // Negative pgid is the group, not a single process. Zero is refused
        // above because it would signal the calling group.
        let rc = unsafe { libc::kill(-pgid, libc::SIGKILL) };
        if rc != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(ContainmentError::Kill);
            }
        }
        self.kill_on_drop = false;
        Ok(())
    }
}

/// Put the calling process in its own group.
///
/// A spawn calls this in the child after fork and before exec, so the child
/// cannot create a grandchild in the parent's group first.
///
/// # Safety
///
/// The caller is the child between fork and exec, and no other thread is
/// running in that child.
pub unsafe fn enter_own_process_group() -> std::io::Result<()> {
    if unsafe { libc::setpgid(0, 0) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// One armed foreground run per process. A second run does not replace the
/// recorded group: the handler would otherwise kill the wrong tree.
static ARMED_PGID: AtomicI32 = AtomicI32::new(0);
static HANDLER_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Record `pgid` and install the stop handler if this process has not already
/// armed a run.
///
/// The child is in its own group, so the terminal's SIGINT does not reach it.
/// The handler SIGKILLs the recorded group. It does not exit this process:
/// the thread that waited reaps the child and joins the stream copiers.
pub fn arm_stop(pgid: i32) -> Option<i32> {
    if pgid <= 0 {
        return None;
    }
    if ARMED_PGID
        .compare_exchange(0, pgid, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return None;
    }
    if HANDLER_INSTALLED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        install_stop_handler();
    }
    Some(pgid)
}

/// Clear `pgid` only when it is still the recorded group. Another run's
/// record is left in place.
pub fn disarm_stop(pgid: i32) {
    let _ = ARMED_PGID.compare_exchange(pgid, 0, Ordering::AcqRel, Ordering::Acquire);
}

/// Reap direct children in `pgid` that the waited child did not reap.
pub fn reap(pgid: i32) {
    if pgid <= 0 {
        return;
    }
    loop {
        let rc = unsafe { libc::waitpid(-pgid, std::ptr::null_mut(), libc::WNOHANG) };
        if rc <= 0 {
            break;
        }
    }
}

fn install_stop_handler() {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = stop_handler as *const () as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut());
        libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut());
    }
}

extern "C" fn stop_handler(_signal: i32) {
    let pgid = ARMED_PGID.load(Ordering::Acquire);
    if pgid > 0 {
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}
