//! Pausing the island from its right-click menu: no pop-ups for a while (notifications still collect in the list and
//! the notch shows a moon), or the notch hidden altogether. Ctrl+Alt+N, or starting rusty-island again, brings a
//! hidden notch back.

use island_core::{
    i18n::{Key, Lang, t},
    island::QUIET_FOREVER,
};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    System::SystemInformation::GetLocalTime,
    UI::{
        Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey},
        WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, FindWindowW, GetCursorPos, KillTimer, MF_POPUP, MF_SEPARATOR, MF_STRING, PostMessageW, SW_HIDE,
            SW_SHOWNOACTIVATE, SetForegroundWindow, SetTimer, ShowWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenu, WM_APP, WM_NULL,
        },
    },
};

/// Timers: the hidden notch comes back; the pause runs out.
pub(super) const UNHIDE: usize = 5;
pub(super) const QUIET_END: usize = 6;
/// Posted by a second `rusty-island` start: show the notch again.
pub(super) const SHOW_AGAIN: u32 = WM_APP + 3;
/// The Ctrl+Alt+N hot key's id.
pub(super) const HOTKEY: i32 = 1;

static HIDDEN: AtomicBool = AtomicBool::new(false);

pub(super) fn hidden() -> bool {
    HIDDEN.load(Relaxed)
}

/// Hides the notch, for `ms` or until shown again.
pub(super) fn hide(hwnd: HWND, ms: Option<u64>) {
    HIDDEN.store(true, Relaxed);
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
        match ms {
            Some(ms) => SetTimer(hwnd, UNHIDE, timer_ms(ms), None),
            None => KillTimer(hwnd, UNHIDE) as usize,
        };
    }
}

pub(super) fn show(hwnd: HWND) {
    HIDDEN.store(false, Relaxed);
    unsafe {
        KillTimer(hwnd, UNHIDE);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

/// A timer's period: Windows takes at most about 24 days.
pub(super) fn timer_ms(ms: u64) -> u32 {
    ms.clamp(1, 0x7FFF_FFFF) as u32
}

/// Ctrl+Alt+N shows or hides the notch. Another app may hold the keys; then only a second start brings it back.
pub(super) fn register_hotkey(hwnd: HWND) {
    unsafe { RegisterHotKey(hwnd, HOTKEY, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, u32::from(b'N')) };
}

/// For a second start: asks the running island to show itself. False when none runs.
#[must_use]
pub fn wake_running() -> bool {
    let class = super::desk::wide("rusty_island");
    let w = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    !w.is_null() && unsafe { PostMessageW(w, SHOW_AGAIN, 0, 0) } != 0
}

/// Milliseconds until the next local midnight.
fn to_midnight() -> u64 {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    let gone = ((u64::from(t.wHour) * 60 + u64::from(t.wMinute)) * 60 + u64::from(t.wSecond)) * 1000 + u64::from(t.wMilliseconds);
    (24 * 3_600_000u64).saturating_sub(gone).max(1000)
}

/// What the user picked in the menu.
pub(super) enum Pick {
    /// Pause pop-ups for this long (`QUIET_FOREVER`: until turned back on), or resume (None).
    Quiet(Option<u64>),
    /// Hide the notch for this long, or until Ctrl+Alt+N (None).
    Hide(Option<u64>),
}

const HOUR: u64 = 3_600_000;

/// The right-click menu at the cursor. `quiet`: pop-ups are paused now.
pub(super) fn menu(hwnd: HWND, lang: Lang, quiet: bool) -> Option<Pick> {
    let label = |k| super::desk::wide(t(lang, k));
    let picked = unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return None;
        }
        if quiet {
            AppendMenuW(m, MF_STRING, 1, label(Key::ResumeNotifications).as_ptr());
        }
        let pause = CreatePopupMenu();
        AppendMenuW(pause, MF_STRING, 2, label(Key::ForAnHour).as_ptr());
        AppendMenuW(pause, MF_STRING, 3, label(Key::ForToday).as_ptr());
        AppendMenuW(pause, MF_STRING, 4, label(Key::UntilResumed).as_ptr());
        AppendMenuW(m, MF_STRING | MF_POPUP, pause as usize, label(Key::PauseNotifications).as_ptr());
        let hide = CreatePopupMenu();
        AppendMenuW(hide, MF_STRING, 5, label(Key::ForAnHour).as_ptr());
        AppendMenuW(hide, MF_STRING, 6, label(Key::UntilResumedHint).as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(m, MF_STRING | MF_POPUP, hide as usize, label(Key::HideNotch).as_ptr());
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        // the menu closes on a click elsewhere only if its owner is in front
        SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_TOPALIGN, p.x, p.y, 0, hwnd, std::ptr::null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(m); // and the submenus with it
        picked
    };
    match picked {
        1 => Some(Pick::Quiet(None)),
        2 => Some(Pick::Quiet(Some(HOUR))),
        3 => Some(Pick::Quiet(Some(to_midnight()))),
        4 => Some(Pick::Quiet(Some(QUIET_FOREVER))),
        5 => Some(Pick::Hide(Some(HOUR))),
        6 => Some(Pick::Hide(None)),
        _ => None,
    }
}
