//! The bar's 한/EN: fcitx5's `CurrentInputMethod` (`org.fcitx.Fcitx5` `/controller`
//! `org.fcitx.Fcitx.Controller1`). fcitx5 has no change signal; the reader reads at start, after a toggle and on each
//! [`ImeHint`] from the tray reader (R4), and polls every 10 s only while no Fcitx tray item is registered.

use super::desk::{DeskMsg, ImeHint};
use island_core::bar::Ime as Method;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    sync::mpsc::{self, RecvTimeoutError},
    time::Duration,
};
use zbus::blocking::Connection;

const NAME: &str = "org.fcitx.Fcitx5";
const PATH: &str = "/controller";
const IFACE: &str = "org.fcitx.Fcitx.Controller1";
/// The poll while no Fcitx tray item tells of changes.
const POLL: Duration = Duration::from_secs(10);

/// The ime reader.
#[derive(Debug)]
pub struct Ime {
    hint: mpsc::Sender<ImeHint>,
    conn: Connection,
}

impl Ime {
    /// Where the tray reader sends its [`ImeHint`]s.
    #[must_use]
    pub fn hint(&self) -> mpsc::Sender<ImeHint> {
        self.hint.clone()
    }

    /// Calls `Toggle()` on a short thread, then reads the input method again.
    pub fn toggle(&self) {
        let (conn, hint) = (self.conn.clone(), self.hint.clone());
        let run = move || {
            if !running(&conn) {
                return;
            }
            if let Err(e) = conn.call_method(Some(NAME), PATH, Some(IFACE), "Toggle", &()) {
                eprintln!("rusty-island: fcitx5 Toggle: {e}");
            }
            let _ = hint.send(ImeHint::Changed);
        };
        if let Err(e) = std::thread::Builder::new().name("ime-toggle".into()).spawn(run) {
            eprintln!("rusty-island: no thread: {e}");
        }
    }
}

/// Starts the `ime` thread on the session bus `conn`, sending [`DeskMsg::Ime`] when the input method changes
/// (`hangul` → [`island_core::bar::Ime::Hangul`], anything else Latin; None when fcitx5 is absent).
pub(super) fn spawn(conn: Connection, tx: Sender<DeskMsg>) -> Ime {
    let (hint, hints) = mpsc::channel();
    let reader = conn.clone();
    let run = move || {
        let mut last = None;
        let mut fcitx_item = false;
        loop {
            let now = current(&reader);
            if last != Some(now) {
                if tx.send(DeskMsg::Ime(now)).is_err() {
                    return;
                }
                last = Some(now);
            }
            let next = if fcitx_item { hints.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { hints.recv_timeout(POLL) };
            match next {
                Ok(ImeHint::Fcitx(there)) => fcitx_item = there,
                Ok(ImeHint::Changed) | Err(RecvTimeoutError::Timeout) => {}
                // the reader's owner is gone
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("ime".into()).spawn(run) {
        eprintln!("rusty-island: no ime thread: {e}");
    }
    Ime { hint, conn }
}

/// Whether fcitx5 owns its name (asked first, so a call never starts it through D-Bus activation).
fn running(conn: &Connection) -> bool {
    let bus = "org.freedesktop.DBus";
    conn.call_method(Some(bus), "/org/freedesktop/DBus", Some(bus), "NameHasOwner", &NAME)
        .ok()
        .and_then(|r| r.body().deserialize::<bool>().ok())
        .unwrap_or(false)
}

/// fcitx5's input method now; None when fcitx5 is not running.
fn current(conn: &Connection) -> Option<Method> {
    if !running(conn) {
        return None;
    }
    let reply = conn.call_method(Some(NAME), PATH, Some(IFACE), "CurrentInputMethod", &()).ok()?;
    reply.body().deserialize::<String>().ok().map(|m| method(&m))
}

/// fcitx5's input method name as the bar shows it.
fn method(name: &str) -> Method {
    if name == "hangul" { Method::Hangul } else { Method::Latin }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hangul_is_korean_and_everything_else_latin() {
        assert_eq!(method("hangul"), Method::Hangul);
        assert_eq!(method("keyboard-us"), Method::Latin);
        assert_eq!(method(""), Method::Latin);
    }
}
