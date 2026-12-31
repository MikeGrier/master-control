// Copyright (c) Michael Grier.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicPtr, AtomicUsize, Ordering};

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
    // After fork this is the child's copy of the slot. Publishing here lets
    // the child's handler name the group if a signal arrives before exec.
    // It does not update the parent. The parent publishes after add. The
    // exchange fails unless this process reserved the slot, so a child that
    // was not reserved does not replace another run.
    let pid = unsafe { libc::getpid() };
    let _ = ARMED_PGID.compare_exchange(RESERVED, pid, Ordering::AcqRel, Ordering::Acquire);
    Ok(())
}

/// Free slot. A positive value is a published group id.
const FREE: i32 = 0;
/// Reserved before spawn. Not a group id, so the handler does not signal it.
const RESERVED: i32 = -1;

/// One armed foreground run per process. A second run does not replace the
/// recorded group: the handler would otherwise kill the wrong tree.
static ARMED_PGID: AtomicI32 = AtomicI32::new(FREE);
/// Orders install and restore. The handler does not take this lock.
static INSTALL: Mutex<()> = Mutex::new(());

/// Dispositions one reservation replaced. Written before the pointer is
/// published and never written again. A handler that loaded the pointer keeps
/// a valid slot after a newer reservation publishes a different one.
struct SavedSlot {
    interrupt: libc::sigaction,
    terminate: libc::sigaction,
    in_flight: AtomicUsize,
}

// A published slot is shared with the handler. Publication is the Release
// store of `CURRENT` after the actions are written.
unsafe impl Sync for SavedSlot {}

static CURRENT: AtomicPtr<SavedSlot> = AtomicPtr::new(std::ptr::null_mut());

struct SlotHold(*mut SavedSlot);

impl Drop for SlotHold {
    fn drop(&mut self) {
        self.release();
    }
}

impl SlotHold {
    fn release(&mut self) {
        if self.0.is_null() {
            return;
        }
        unsafe {
            (*self.0).in_flight.fetch_sub(1, Ordering::Release);
        }
        self.0 = std::ptr::null_mut();
    }
}

fn hold_current() -> SlotHold {
    let slot = CURRENT.load(Ordering::Acquire);
    if slot.is_null() {
        return SlotHold(std::ptr::null_mut());
    }
    unsafe {
        (*slot).in_flight.fetch_add(1, Ordering::AcqRel);
    }
    SlotHold(slot)
}

fn wait_idle(slot: *mut SavedSlot) {
    if slot.is_null() {
        return;
    }
    while unsafe { (*slot).in_flight.load(Ordering::Acquire) } != 0 {
        std::hint::spin_loop();
    }
}

/// Reservation of the process-wide stop slot. Drop restores the previous
/// dispositions and clears the slot.
pub struct StopReservation;

impl Drop for StopReservation {
    fn drop(&mut self) {
        release_stop();
    }
}

/// Reserve the stop slot and install the handler before a child exists.
///
/// A second reservation fails. The caller does not spawn in that case.
pub fn reserve_stop() -> Option<StopReservation> {
    let _install = INSTALL.lock().unwrap_or_else(|err| err.into_inner());
    if ARMED_PGID
        .compare_exchange(FREE, RESERVED, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return None;
    }
    super::stop_phase::begin();
    let slot = Box::leak(Box::new(SavedSlot {
        interrupt: unsafe { std::mem::zeroed() },
        terminate: unsafe { std::mem::zeroed() },
        in_flight: AtomicUsize::new(0),
    }));
    if !install_stop_handler(slot) {
        ARMED_PGID.store(FREE, Ordering::Release);
        super::stop_phase::reset();
        drop(unsafe { Box::from_raw(slot) });
        return None;
    }
    CURRENT.store(slot, Ordering::Release);
    Some(StopReservation)
}

/// Publish `pgid` when this process still holds the reservation.
pub fn publish_stop(pgid: i32) {
    if pgid <= 0 {
        return;
    }
    let _ = ARMED_PGID.compare_exchange(RESERVED, pgid, Ordering::AcqRel, Ordering::Acquire);
}

fn release_stop() {
    let slot = {
        let _install = INSTALL.lock().unwrap_or_else(|err| err.into_inner());
        let slot = CURRENT.swap(std::ptr::null_mut(), Ordering::AcqRel);
        ARMED_PGID.store(FREE, Ordering::Release);
        slot
    };
    // A handler that already loaded this slot still reads it. Wait until that
    // read has released the slot, then restore only if no newer reservation
    // owns the process-wide slot.
    wait_idle(slot);
    let _install = INSTALL.lock().unwrap_or_else(|err| err.into_inner());
    if ARMED_PGID.load(Ordering::Acquire) == FREE {
        restore_stop_handler(slot);
        super::stop_phase::reset();
    }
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

fn install_stop_handler(slot: *mut SavedSlot) -> bool {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = stop_handler as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_SIGINFO;
        if libc::sigemptyset(&mut action.sa_mask) != 0 {
            return false;
        }
        // Both stops stay blocked for the handler and for a handler it calls.
        // A default disposition then stays queued until this handler returns,
        // so it is not delivered again into this function.
        if libc::sigaddset(&mut action.sa_mask, libc::SIGINT) != 0
            || libc::sigaddset(&mut action.sa_mask, libc::SIGTERM) != 0
        {
            return false;
        }
        if libc::sigaction(libc::SIGINT, &action, &mut (*slot).interrupt) != 0 {
            return false;
        }
        if libc::sigaction(libc::SIGTERM, &action, &mut (*slot).terminate) != 0 {
            libc::sigaction(libc::SIGINT, &(*slot).interrupt, std::ptr::null_mut());
            return false;
        }
        true
    }
}

fn restore_stop_handler(slot: *mut SavedSlot) {
    if slot.is_null() {
        return;
    }
    unsafe {
        libc::sigaction(libc::SIGINT, &(*slot).interrupt, std::ptr::null_mut());
        libc::sigaction(libc::SIGTERM, &(*slot).terminate, std::ptr::null_mut());
    }
}

extern "C" fn stop_handler(signal: i32, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let mut slot = hold_current();
    let pgid = ARMED_PGID.load(Ordering::Acquire);
    if pgid > 0 {
        let _ = super::stop_phase::claim_stop();
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
        return;
    }
    // No published group. Claim the reservation so the waiter does not start
    // a child, and deliver the signal to the disposition we replaced.
    let _ = super::stop_phase::claim_stop();
    chain(signal, info, context, &mut slot);
}

fn chain(signal: i32, info: *mut libc::siginfo_t, context: *mut libc::c_void, slot: &mut SlotHold) {
    let saved = unsafe {
        if slot.0.is_null() {
            return;
        }
        if signal == libc::SIGTERM {
            (*slot.0).terminate
        } else {
            (*slot.0).interrupt
        }
    };
    // Release before the chained handler. It may drop the reservation, and
    // that drop waits for this count.
    slot.release();
    let handler = saved.sa_sigaction as usize;
    let default = libc::SIG_DFL as usize;
    let ignore = libc::SIG_IGN as usize;
    if handler == 0 || handler == default {
        // Leave the default installed. The signal is blocked by this
        // handler's mask, so raise queues it and it runs once on return.
        unsafe {
            libc::sigaction(signal, &saved, std::ptr::null_mut());
            libc::raise(signal);
        }
        return;
    }
    if handler == ignore {
        unsafe {
            libc::sigaction(signal, &saved, std::ptr::null_mut());
        }
        return;
    }
    unsafe {
        if saved.sa_flags & libc::SA_SIGINFO != 0 {
            let function: extern "C" fn(i32, *mut libc::siginfo_t, *mut libc::c_void) =
                std::mem::transmute(handler);
            function(signal, info, context);
        } else {
            let function: extern "C" fn(i32) = std::mem::transmute(handler);
            function(signal);
        }
    }
}
