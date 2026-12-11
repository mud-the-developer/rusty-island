//! The bar's clock: local time (chrono, the system's time zone), sent on minute boundaries.

use super::desk::DeskMsg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::time::{Duration, SystemTime};

use chrono as _; // contract stub: C1 reads local time with it

/// Starts the `clock` thread: sends [`DeskMsg::Clock`] now and then at each minute boundary, sleeping
/// [`next_minute_delay`] (computed again each tick, so it does not drift). Stops when the main loop is gone.
pub(super) fn spawn(tx: Sender<DeskMsg>) {
    let _ = tx; // contract stub: C1
}

/// How long from `now` to the start of the next minute (in (0, 60 s]; exactly on a boundary: a whole minute).
#[must_use]
pub fn next_minute_delay(now: SystemTime) -> Duration {
    let _ = now;
    todo!("C1: the clock delay") // contract stub
}
