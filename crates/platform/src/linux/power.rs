//! The bar's battery: UPower's `DisplayDevice` on the system bus. Signal-driven, never polled.

use super::desk::DeskMsg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// Starts the `power` thread: reads `/org/freedesktop/UPower/devices/DisplayDevice` (`Percentage`, `State`,
/// `IsPresent`) on `sys` and follows its `PropertiesChanged`, sending [`DeskMsg::Power`] when the battery changes
/// (None: no battery, or UPower absent). `sys` is shared with the NetworkManager reader.
pub(super) fn spawn(sys: zbus::blocking::Connection, tx: Sender<DeskMsg>) {
    let _ = (sys, tx); // contract stub: C1
}
