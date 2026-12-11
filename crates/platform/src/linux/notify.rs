//! The notification server: `org.freedesktop.Notifications` (spec 1.3) and the island's own control interface
//! `dev.mud.RustyIsland`, both on one session-bus connection.

use super::desk::Control;

/// Who owns `org.freedesktop.Notifications` now (unique name and pid when known), for `doctor` and `install`.
pub fn owner() -> Result<Option<String>, String> {
    todo!("B")
}

/// Asks the running island to dismiss the newest notification or clear them all (`rusty-island dismiss` / `clear`).
pub fn control(c: Control) -> Result<(), String> {
    let _ = c;
    todo!("B")
}
