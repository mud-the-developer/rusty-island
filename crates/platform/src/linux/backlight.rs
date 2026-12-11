//! The backlight (milestone 4, W1 owns this file): `/sys/class/backlight/backlight/{brightness,max_brightness}`
//! read at start and on inotify `IN_MODIFY` of `brightness` (rustix), sent as `DeskMsg::Brightness` in %; and
//! `SetBrightness("backlight", "backlight", value)` on logind's `/org/freedesktop/login1/session/auto` for the
//! control center's slider. No polling.

use super::desk::DeskMsg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// Starts the `backlight` reader: `DeskMsg::Brightness` now and on every change (None: no backlight).
pub(super) fn spawn(tx: Sender<DeskMsg>) {
    // contract stub (W1): no reader yet
    let _ = tx;
}

/// Sets the backlight to `pct` % (clamped to 5..=100) through logind on the system bus `sys`, off the main thread.
pub(super) fn set(sys: Option<zbus::blocking::Connection>, pct: u8) {
    // contract stub (W1)
    let _ = (sys, pct);
}
