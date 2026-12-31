// Copyright (c) Michael Grier.

use std::sync::atomic::{AtomicU8, Ordering};

/// No run has reserved the stop slot.
const IDLE: u8 = 0;
/// A run is reserved or waiting. The handler may claim the stop.
const WAITING: u8 = 1;
/// The waiter observed an exit the handler did not claim.
const REAPED: u8 = 2;
/// The handler claimed the stop before the waiter recorded the exit.
const STOPPED: u8 = 3;

static PHASE: AtomicU8 = AtomicU8::new(IDLE);

pub(super) fn begin() {
    PHASE.store(WAITING, Ordering::Release);
}

pub(super) fn stop_requested() -> bool {
    PHASE.load(Ordering::Acquire) == STOPPED
}

/// Whether this reservation is already claimed.
///
/// A compare-exchange of `WAITING` with itself, not a load. It meets
/// `claim_stop` on this atomic. A successful exchange means the phase was
/// waiting; `Err(STOPPED)` means the handler already claimed it. Unix publish
/// is the caller: it and the handler meet on this word.
#[cfg(unix)]
pub(super) fn observe_claimed() -> bool {
    matches!(
        PHASE.compare_exchange(WAITING, WAITING, Ordering::AcqRel, Ordering::Acquire),
        Err(STOPPED)
    )
}

/// Claim the stop only from a waiting run. A reap that already won stays the
/// process exit. A signal after that reap may still kill descendants; it does
/// not rewrite the ending.
pub(super) fn claim_stop() -> bool {
    PHASE
        .compare_exchange(WAITING, STOPPED, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

/// Record the exit only from a waiting run.
///
/// `Err` means the handler already claimed the stop. Any other phase is not
/// that claim.
pub(super) fn finish_wait() -> Result<(), ()> {
    match PHASE.compare_exchange(WAITING, REAPED, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => Ok(()),
        Err(STOPPED) => Err(()),
        Err(_) => Ok(()),
    }
}

pub(super) fn reset() {
    PHASE.store(IDLE, Ordering::Release);
}
