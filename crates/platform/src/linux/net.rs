//! The bar's Wi-Fi: NetworkManager on the system bus. Signal-driven, never polled.

use super::desk::DeskMsg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// Starts the `net` thread: finds the device with `DeviceType` 2 (Wi-Fi) and its `ActiveAccessPoint` (`Ssid` as lossy
/// UTF-8, `Strength`), follows one `PropertiesChanged` match rule on NetworkManager's sender filtered by path, and
/// sends [`DeskMsg::Net`] when the SSID or the strength bucket (4 bars) changes. [`island_core::bar::Net::Offline`]
/// only when there is no access point; None when NetworkManager or the Wi-Fi device is absent. `sys` is shared with
/// the UPower reader.
pub(super) fn spawn(sys: zbus::blocking::Connection, tx: Sender<DeskMsg>) {
    let _ = (sys, tx); // contract stub: C1
}
