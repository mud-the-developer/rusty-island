//! The bar's tray: owns `org.kde.StatusNotifierWatcher` (and is its only host), follows the registered
//! StatusNotifierItems and reads their `com.canonical.dbusmenu` menus.

use super::desk::{DeskMsg, ImeHint, TrayClick};
use island_core::bar::TrayKey;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::sync::mpsc;

/// The tray reader: the watcher and the items' calls.
#[derive(Debug)]
pub struct Tray; // contract stub: C2

/// Starts the tray on the session bus `conn`: takes `org.kde.StatusNotifierWatcher` (`RegisterStatusNotifierItem`,
/// `RegisterStatusNotifierHost`, `RegisteredStatusNotifierItems`, `IsStatusNotifierHostRegistered` = true,
/// `ProtocolVersion` = 0 and the signals), keys items by (sender, path) (R5), follows `NewIcon` / `NewTitle` /
/// `NewStatus` / `NewToolTip` and `NameOwnerChanged`, and sends [`DeskMsg::Tray`] (at most 32 items; `Passive` ones
/// removed). The Fcitx item's registration and its `NewIcon` / `NewToolTip` go to `ime` as [`ImeHint`]s (R4).
/// None when another process owns the watcher name (logged).
pub(super) fn start(conn: &zbus::blocking::Connection, tx: Sender<DeskMsg>, ime: mpsc::Sender<ImeHint>) -> Option<Tray> {
    let _ = (conn, tx, ime); // contract stub: C2
    None
}

impl Tray {
    /// `Activate(x, y)` or `SecondaryActivate(x, y)` on item `key`, on a short thread.
    pub fn activate(&self, key: &TrayKey, kind: TrayClick, x: i32, y: i32) {
        let _ = (key, kind, x, y); // contract stub: C2
    }

    /// Item `key`'s menu, on a short thread: `AboutToShow(0)`, `Event(0, "opened")`, `GetLayout(0, -1, …)` (R15),
    /// sent as [`DeskMsg::TrayMenu`]; `ContextMenu(x, y)` instead when the item has no `Menu`.
    pub fn menu(&self, key: &TrayKey, x: i32, y: i32) {
        let _ = (key, x, y); // contract stub: C2
    }

    /// `Event(id, "clicked")` on item `key`'s menu, on a short thread.
    pub fn menu_event(&self, key: &TrayKey, id: i32) {
        let _ = (key, id); // contract stub: C2
    }

    /// `Event(0, "closed")` on item `key`'s menu (the popup closed), on a short thread.
    pub fn menu_closed(&self, key: &TrayKey) {
        let _ = key; // contract stub: C2
    }
}
