// Copyright (c) Michael Grier.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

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
    let word = SLOT.load(Ordering::Acquire);
    if state(word) == RESERVED {
        let _ = SLOT.compare_exchange(
            word,
            pack(generation(word), pid),
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
    Ok(())
}

/// Free record. A positive value is a published group id.
const FREE: i32 = 0;
/// Reserved before the group is published. Not a group id.
const RESERVED: i32 = -1;
/// Reserved, and this reservation's stop is already claimed.
const RESERVED_STOP: i32 = -2;
/// A handler holds the reserved word until its claim returns.
const RESERVED_BUSY: i32 = -3;
/// A published id is below this bit. The handler sets it while it claims.
const BUSY_BIT: i32 = 1 << 30;
/// A published id whose stop is already claimed.
const STOP_BIT: i32 = 1 << 29;

/// One armed foreground run per process. The high half is the reservation's
/// generation. The low half is the state. A second run does not replace the
/// recorded group: its compare-exchange fails against the current word.
static SLOT: AtomicU64 = AtomicU64::new(0);

fn generation(word: u64) -> u32 {
    (word >> 32) as u32
}

fn state(word: u64) -> i32 {
    word as u32 as i32
}

fn pack(generation: u32, state: i32) -> u64 {
    ((generation as u64) << 32) | (state as u32 as u64)
}

fn is_busy(state: i32) -> bool {
    state == RESERVED_BUSY || (state > 0 && state & BUSY_BIT != 0)
}

fn published_pgid(state: i32) -> i32 {
    if state <= 0 {
        return 0;
    }
    let pgid = state & !BUSY_BIT & !STOP_BIT;
    if pgid > 0 { pgid } else { 0 }
}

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
    let word = SLOT.load(Ordering::Acquire);
    if state(word) != FREE {
        return None;
    }
    let reserved = pack(generation(word).wrapping_add(1), RESERVED);
    if SLOT
        .compare_exchange(word, reserved, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return None;
    }
    // The phase is waiting before the handler is installed, so a stop that
    // arrives on the new disposition can be claimed.
    super::stop_phase::begin();
    let Some(previous) = install_stop_handler() else {
        let _ = SLOT.compare_exchange(
            reserved,
            pack(generation(reserved), FREE),
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        super::stop_phase::reset();
        return None;
    };
    *saved = Some(previous);
    Some(StopReservation)
}

/// Publish `pgid` when this process still holds the reservation.
///
/// A stop claimed while the group was unnamed is applied here. The claim is
/// a compare-exchange of this reservation's word, so a handler that observed
/// an earlier word cannot make this publish kill a different run.
pub fn publish_stop(pgid: i32) {
    if pgid <= 0 {
        return;
    }
    loop {
        let word = SLOT.load(Ordering::Acquire);
        let current = state(word);
        if current == RESERVED || current == RESERVED_STOP {
            let published = if current == RESERVED_STOP {
                pgid | STOP_BIT
            } else {
                pgid
            };
            let next = pack(generation(word), published);
            if SLOT
                .compare_exchange(word, next, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                continue;
            }
            if published & STOP_BIT != 0 || super::stop_phase::observe_claimed() {
                kill_group(pgid);
            }
            return;
        }
        if current == RESERVED_BUSY {
            std::hint::spin_loop();
            continue;
        }
        return;
    }
}

fn release_stop() {
    let mut saved = INSTALL.lock().unwrap_or_else(|err| err.into_inner());
    loop {
        let word = SLOT.load(Ordering::Acquire);
        let current = state(word);
        if current == FREE {
            return;
        }
        // A handler that won its compare-exchange still holds the word. Wait
        // so its claim lands on this reservation, then free it.
        if is_busy(current) {
            std::hint::spin_loop();
            continue;
        }
        let freed = pack(generation(word), FREE);
        if SLOT
            .compare_exchange(word, freed, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            continue;
        }
        break;
    }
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
    apply_stop(SLOT.load(Ordering::Acquire));
}

/// Claim the observed reservation, or do nothing if that reservation is gone.
///
/// The compare-exchange is the claim. A word from an earlier reservation does
/// not match, so this does not claim whatever reserved the record since, and
/// it does not kill a group id that reservation no longer owns.
fn apply_stop(word: u64) {
    let current = state(word);
    if current == RESERVED {
        let busy = pack(generation(word), RESERVED_BUSY);
        match SLOT.compare_exchange(word, busy, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                let _ = super::stop_phase::claim_stop();
                let restored = pack(generation(word), RESERVED_STOP);
                let _ = SLOT.compare_exchange(busy, restored, Ordering::AcqRel, Ordering::Acquire);
                kill_published_same_generation(word);
            }
            Err(now) => {
                if generation(now) == generation(word) && published_pgid(state(now)) > 0 {
                    claim_published(now);
                }
            }
        }
        return;
    }
    if current == RESERVED_STOP {
        kill_published_same_generation(word);
        return;
    }
    claim_published(word);
}

fn claim_published(word: u64) {
    let pgid = published_pgid(state(word));
    if pgid == 0 || state(word) & BUSY_BIT != 0 {
        return;
    }
    let busy = pack(generation(word), pgid | BUSY_BIT | (state(word) & STOP_BIT));
    if SLOT
        .compare_exchange(word, busy, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let _ = super::stop_phase::claim_stop();
    kill_group(pgid);
    let restored = pack(generation(word), pgid | STOP_BIT);
    let _ = SLOT.compare_exchange(busy, restored, Ordering::AcqRel, Ordering::Acquire);
}

/// Kill the group this reservation still publishes.
///
/// The kill claims the reservation word first. Releasing the reservation
/// waits while that claim is held, so the slot cannot be freed, and its
/// group id reused, between the observation and the signal. A word from a
/// later reservation does not match the compare-exchange and is not signaled.
fn kill_published_same_generation(observed: u64) {
    let now = SLOT.load(Ordering::Acquire);
    if generation(now) != generation(observed) {
        return;
    }
    #[cfg(test)]
    pause_before_claim();
    claim_published(now);
}

/// Tests hold the kill after the word is observed and before it is claimed.
#[cfg(test)]
fn pause_before_claim() {
    if !PAUSE_BEFORE_CLAIM.load(Ordering::Acquire) {
        return;
    }
    CLAIM_REACHED.store(true, Ordering::Release);
    while PAUSE_BEFORE_CLAIM.load(Ordering::Acquire) {
        std::hint::spin_loop();
    }
}

#[cfg(test)]
static PAUSE_BEFORE_CLAIM: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
static CLAIM_REACHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn kill_group(pgid: i32) {
    if pgid > 0 {
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}

/// Kill and reap a group that was never recorded.
///
/// The child's `pre_exec` already made `pid` the group id. Descendants are
/// in that group. A blocking reap runs only after the group signal succeeds,
/// so a group this process cannot signal is not waited on.
pub(super) fn kill_unrecorded_group(pid: u32) {
    let Ok(pgid) = i32::try_from(pid) else {
        return;
    };
    if pgid <= 0 {
        return;
    }
    let signaled = unsafe { libc::kill(-pgid, libc::SIGKILL) };
    if signaled != 0 {
        return;
    }
    loop {
        let waited = unsafe { libc::waitpid(-pgid, std::ptr::null_mut(), 0) };
        if waited <= 0 {
            break;
        }
    }
}

#[cfg(test)]
pub(super) fn armed_word() -> u64 {
    SLOT.load(Ordering::Acquire)
}

/// Apply a previously observed reservation word, as a handler does.
#[cfg(test)]
pub(super) fn apply_observed(word: u64) {
    apply_stop(word);
}

#[cfg(test)]
mod unrecorded_group {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    #[test]
    fn a_group_kill_reaches_a_descendant_the_child_created() {
        let marker = std::env::temp_dir().join(format!(
            "master-control-unrecorded-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let script = format!("sleep 30 & echo $! > '{}'; wait", marker.display());
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(&script)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: runs in the child after fork and before exec. No other
        // thread is running there. The child is the group leader before it
        // creates the descendant.
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(|| super::enter_own_process_group());
        }
        let mut child = command.spawn().expect("sh");
        let started = Instant::now();
        let descendant = loop {
            if started.elapsed() > Duration::from_secs(5) {
                super::kill_unrecorded_group(child.id());
                let _ = child.wait();
                let _ = std::fs::remove_file(&marker);
                panic!("descendant did not report");
            }
            if let Ok(text) = std::fs::read_to_string(&marker)
                && let Ok(pid) = text.trim().parse::<i32>()
                && pid > 0
            {
                break pid;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        super::kill_unrecorded_group(child.id());
        let _ = child.wait();
        let _ = std::fs::remove_file(&marker);
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let alive = unsafe { libc::kill(descendant, 0) == 0 };
            if !alive {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("descendant still alive");
    }
}

#[cfg(test)]
mod lost_reservation {
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    struct Reap(Option<std::process::Child>);

    impl Drop for Reap {
        fn drop(&mut self) {
            let Some(child) = self.0.as_mut() else {
                return;
            };
            let _ = child.kill();
            match child.try_wait() {
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => {
                    let _ = child.wait();
                }
            }
        }
    }

    struct Join(Option<std::thread::JoinHandle<()>>);

    impl Drop for Join {
        fn drop(&mut self) {
            super::PAUSE_BEFORE_CLAIM.store(false, Ordering::Release);
            if let Some(thread) = self.0.take() {
                let _ = thread.join();
            }
        }
    }

    fn group_leader() -> std::process::Child {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("sleep 30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: runs in the child after fork and before exec. No other
        // thread is running there. The child is the group leader, so a group
        // signal names this process.
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(|| super::enter_own_process_group());
        }
        command.spawn().expect("sh")
    }

    #[test]
    fn a_lost_reservation_word_does_not_signal_either_group() {
        let _lock = super::super::stop_slot_test_lock();
        super::PAUSE_BEFORE_CLAIM.store(false, Ordering::Release);
        super::CLAIM_REACHED.store(false, Ordering::Release);
        let reservation = super::reserve_stop().expect("reserve");
        let mut first = Reap(Some(group_leader()));
        let pgid = i32::try_from(first.0.as_ref().expect("child").id()).expect("pid");
        super::publish_stop(pgid);
        let observed = super::armed_word();
        assert_eq!(
            super::published_pgid(super::state(observed)),
            pgid,
            "the reservation did not publish the group"
        );
        super::PAUSE_BEFORE_CLAIM.store(true, Ordering::Release);
        let join = Join(Some(std::thread::spawn(move || {
            super::kill_published_same_generation(observed);
        })));
        let started = Instant::now();
        while !super::CLAIM_REACHED.load(Ordering::Acquire) {
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "the kill did not reach the claim"
            );
            std::hint::spin_loop();
        }
        drop(reservation);
        let again = super::reserve_stop().expect("reserve again");
        let mut second = Reap(Some(group_leader()));
        let reused = i32::try_from(second.0.as_ref().expect("child").id()).expect("pid");
        super::publish_stop(reused);
        drop(join);
        drop(again);
        assert!(
            first
                .0
                .as_mut()
                .expect("child")
                .try_wait()
                .expect("wait")
                .is_none(),
            "a released group was signaled"
        );
        assert!(
            second
                .0
                .as_mut()
                .expect("child")
                .try_wait()
                .expect("wait")
                .is_none(),
            "the reservation that replaced it was signaled"
        );
    }
}
