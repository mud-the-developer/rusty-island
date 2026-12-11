//! The bar's 한/EN: fcitx5's `CurrentInputMethod` (`org.fcitx.Fcitx5` `/controller`
//! `org.fcitx.Fcitx.Controller1`). fcitx5 has no change signal; the reader reads at start, after a toggle and on each
//! [`ImeHint`] from the tray reader (R4), and polls every 10 s only while no Fcitx tray item is registered.

use super::desk::{DeskMsg, ImeHint};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::sync::mpsc;

/// The ime reader.
#[derive(Debug)]
pub struct Ime {
    hint: mpsc::Sender<ImeHint>,
}

impl Ime {
    /// Where the tray reader sends its [`ImeHint`]s.
    #[must_use]
    pub fn hint(&self) -> mpsc::Sender<ImeHint> {
        self.hint.clone()
    }

    /// Calls `Toggle()` on a short thread, then reads the input method again.
    pub fn toggle(&self) {
        // contract stub: C1
    }
}

/// Starts the `ime` thread on the session bus `conn`, sending [`DeskMsg::Ime`] when the input method changes
/// (`hangul` → [`island_core::bar::Ime::Hangul`], anything else Latin; None when fcitx5 is absent).
pub(super) fn spawn(conn: zbus::blocking::Connection, tx: Sender<DeskMsg>) -> Ime {
    let _ = (conn, tx); // contract stub: C1
    let (hint, _) = mpsc::channel();
    Ime { hint }
}
