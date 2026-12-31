// Copyright (c) Michael Grier.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};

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
    if unsafe { libc::setpgid(0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // After fork this is the child's copy of the record. Publishing here lets
    // the child's handler name the group if a signal arrives before exec.
    // It does not update the parent. The parent publishes after add. The
    // exchange fails unless this process reserved the record, so a child that
    // was not reserved does not replace another run.
    let pid = unsafe { libc::getpid() };
    let _ = ARMED_PGID.compare_exchange(RESERVED, pid, Ordering::AcqRel, Ordering::Acquire);
    Ok(())
}

/// Free record. A positive value is a published group id.
const FREE: i32 = 0;
/// Reserved before the group is published. Not a group id.
const RESERVED: i32 = -1;

/// One armed foreground run per process. A second run does not replace the
/// recorded group: the handler would otherwise kill the wrong tree.
static ARMED_PGID: AtomicI32 = AtomicI32::new(FREE);

/// Dispositions the reservation replaced. The handler does not read them.
struct Saved {
    interrupt: libc::sigaction,
    terminate: libc::sigaction,
}

/// Serializes install and restore. The handler does not take this lock.
static INSTALL: Mutex<Option<Saved>> = Mutex::new(None);

/// Reservation of the process-wide stop record. Drop restores the previous
/// dispositions and clears the record.
pub struct StopReservation;

impl Drop for StopReservation {
    fn drop(&mut self) {
        release_stop();
    }
}

/// Reserve the stop record and install the handler before a child exists.
///
/// A second reservation fails. The caller does not spawn in that case.
pub fn reserve_stop() -> Option<StopReservation> {
    let mut saved = INSTALL.lock().unwrap_or_else(|err| err.into_inner());
    if ARMED_PGID
        .compare_exchange(FREE, RESERVED, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return None;
    }
    // The phase is waiting before the handler is installed, so a stop that
    // arrives on the new disposition can be claimed.
    super::stop_phase::begin();
    let Some(previous) = install_stop_handler() else {
        ARMED_PGID.store(FREE, Ordering::Release);
        super::stop_phase::reset();
        return None;
    };
    *saved = Some(previous);
    Some(StopReservation)
}

/// Publish `pgid` when this process still holds the reservation.
///
/// A stop claimed while the group was unnamed is applied here. The store
/// happens before that check, and the handler's claim happens before it
/// reloads the record, so one of the two sides observes the other.
pub fn publish_stop(pgid: i32) {
    if pgid <= 0 {
        return;
    }
    if ARMED_PGID
        .compare_exchange(RESERVED, pgid, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    if super::stop_phase::stop_requested() {
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}

fn release_stop() {
    let mut saved = INSTALL.lock().unwrap_or_else(|err| err.into_inner());
    let armed = ARMED_PGID.load(Ordering::Acquire);
    if armed != RESERVED && armed <= 0 {
        return;
    }
    // Free before restore. A handler that has not loaded the id yet does not
    // kill, and a new reservation cannot take the lock until restore returns.
    ARMED_PGID.store(FREE, Ordering::Release);
    if let Some(previous) = saved.take() {
        restore_stop_handler(&previous);
    }
    super::stop_phase::reset();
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

fn install_stop_handler() -> Option<Saved> {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = stop_handler as *const () as libc::sighandler_t;
        if libc::sigemptyset(&mut action.sa_mask) != 0 {
            return None;
        }
        // Both stops stay blocked while this handler runs, so a second stop
        // is not delivered into it.
        if libc::sigaddset(&mut action.sa_mask, libc::SIGINT) != 0
            || libc::sigaddset(&mut action.sa_mask, libc::SIGTERM) != 0
        {
            return None;
        }
        let mut interrupt: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGINT, &action, &mut interrupt) != 0 {
            return None;
        }
        let mut terminate: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGTERM, &action, &mut terminate) != 0 {
            let mut discarded: libc::sigaction = std::mem::zeroed();
            libc::sigaction(libc::SIGINT, &interrupt, &mut discarded);
            return None;
        }
        Some(Saved {
            interrupt,
            terminate,
        })
    }
}

fn restore_stop_handler(saved: &Saved) {
    unsafe {
        let mut discarded: libc::sigaction = std::mem::zeroed();
        libc::sigaction(libc::SIGINT, &saved.interrupt, &mut discarded);
        libc::sigaction(libc::SIGTERM, &saved.terminate, &mut discarded);
    }
}

pub(super) extern "C" fn stop_handler(_signal: i32) {
    let pgid = ARMED_PGID.load(Ordering::Acquire);
    if pgid > 0 {
        let _ = super::stop_phase::claim_stop();
        kill_if_still(pgid);
        return;
    }
    // The group is not published yet. Claim the stop and do not chain: the
    // saved disposition may be the default, and chaining it would kill this
    // process while the child is still alive. Publish applies the claim.
    if pgid == RESERVED {
        let _ = super::stop_phase::claim_stop();
        kill_if_still(ARMED_PGID.load(Ordering::Acquire));
    }
}

fn kill_if_still(pgid: i32) {
    if pgid > 0 && ARMED_PGID.load(Ordering::Acquire) == pgid {
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}
