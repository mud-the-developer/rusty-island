//! Pausing the island from its right-click menu: no pop-ups for a while (notifications still collect in the list and
//! the notch shows a moon), or the notch hidden altogether. Ctrl+Alt+N, or starting rusty-island again, brings a
//! hidden notch back.

use island_core::{
    i18n::{Key, Lang, t},
    island::QUIET_FOREVER,
};
use island_draw::{MenuGlyph, MenuLine, Pixmap, menu_hit};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetMonitorInfoW,
        MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, SelectObject,
    },
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemInformation::{GetLocalTime, GetTickCount64},
        Threading::GetCurrentThreadId,
    },
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON},
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetForegroundWindow, GetMessageW,
            GetWindowThreadProcessId, IDC_ARROW, KillTimer, LoadCursorW, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
            SetTimer, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_APP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE,
            WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WindowFromPoint,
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
/// The right-click menu is open: the notch must not raise itself over it.
static MENU_OPEN: AtomicBool = AtomicBool::new(false);
/// A click on the notch closed the menu: its button-up is not a click on the notch (until this tick count).
static SWALLOW_UNTIL: AtomicU64 = AtomicU64::new(0);
/// The local day (yyyymmdd) a "for today" pause belongs to; 0 when the pause is not one.
static TODAY: AtomicU32 = AtomicU32::new(0);

pub(super) fn menu_open() -> bool {
    MENU_OPEN.load(Relaxed)
}

/// True once for the button-up of the click that closed the menu.
pub(super) fn swallow_up() -> bool {
    let until = SWALLOW_UNTIL.swap(0, Relaxed);
    until != 0 && unsafe { GetTickCount64() } <= until
}

fn local_day() -> u32 {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    u32::from(t.wYear) * 10_000 + u32::from(t.wMonth) * 100 + u32::from(t.wDay)
}

/// A "for today" pause whose day is over (the clock passed midnight, also across sleep or a clock change): true once.
pub(super) fn today_over() -> bool {
    let day = TODAY.load(Relaxed);
    day != 0 && local_day() != day && TODAY.swap(0, Relaxed) != 0
}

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

/// Draws the menu: its surface, each choice's rectangle and id, and the shadow margin around the panel, for `hover` (an index into the lines).
pub(super) type Render<'a> = dyn FnMut(&[MenuLine<'static>], Option<usize>) -> Option<crate::MenuFrame> + 'a;

/// The menu's own window class.
const MENU_CLASS: &str = "rusty_island_menu";
/// How often the open menu looks at the keyboard, the mouse buttons and the front window, ms.
const WATCH: usize = 1;

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Whether a mouse button is down now.
fn button_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|&k| unsafe { GetAsyncKeyState(i32::from(k)) } < 0)
}

/// Copies `pm` (premultiplied RGBA) to the layered window `w` at `pos`.
fn put(w: HWND, pm: &Pixmap, pos: POINT) {
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: pw,
                biHeight: -ph,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            ..std::mem::zeroed()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            return;
        }
        let dst = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (pw * ph * 4) as usize);
        for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(pm.data().as_chunks::<4>().0) {
            *d = [s[2], s[1], s[0], s[3]];
        }
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let old = SelectObject(dc, bmp);
        let size = SIZE { cx: pw, cy: ph };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        UpdateLayeredWindow(w, std::ptr::null_mut(), &pos, &size, dc, &origin, 0, &blend, ULW_ALPHA);
        SelectObject(dc, old);
        DeleteDC(dc);
        DeleteObject(bmp);
    }
}

/// The right-click menu at the cursor, drawn in the island's own look by `render`. `quiet`: pop-ups are paused now.
/// It takes neither the mouse nor the keyboard focus (the window in front stays in front); a click outside, Esc, or
/// another window coming to the front closes it.
pub(super) fn menu(lang: Lang, quiet: bool, render: &mut Render) -> Option<Pick> {
    let mut lines = Vec::new();
    if quiet {
        lines.push(MenuLine::Action(1, MenuGlyph::Bell, t(lang, Key::ResumeNotifications)));
        lines.push(MenuLine::Separator);
    }
    lines.extend([
        MenuLine::Title(MenuGlyph::Moon, t(lang, Key::PauseNotifications)),
        MenuLine::Choice(2, t(lang, Key::ForAnHour)),
        MenuLine::Choice(3, t(lang, Key::ForToday)),
        MenuLine::Choice(4, t(lang, Key::UntilResumed)),
        MenuLine::Separator,
        MenuLine::Title(MenuGlyph::Hidden, t(lang, Key::HideNotch)),
        MenuLine::Choice(5, t(lang, Key::ForAnHour)),
        MenuLine::Choice(6, t(lang, Key::UntilResumedHint)),
    ]);
    let (pm, mut hits, margin) = render(&lines, None)?;
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let picked = unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let class = super::desk::wide(MENU_CLASS);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(menu_proc),
            hInstance: inst,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc); // fails harmlessly once registered
        let mut cur = POINT { x: 0, y: 0 };
        GetCursorPos(&mut cur);
        // the panel's corner at the cursor (the surface has a shadow margin around it), kept inside the work area
        let margin = margin.round() as i32;
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        GetMonitorInfoW(mon, &mut mi);
        let wa = mi.rcWork;
        let x = (cur.x - margin).min(wa.right - pw + margin).max(wa.left - margin);
        let y = (cur.y - margin + 2).min(wa.bottom - ph + margin).max(wa.top - margin);
        let pos = POINT { x, y };
        let w = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            x,
            y,
            pw,
            ph,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        );
        if w.is_null() {
            return None;
        }
        put(w, &pm, pos);
        drop(pm);
        ShowWindow(w, SW_SHOWNOACTIVATE);
        // no mouse capture: a window that is not in front gets no clicks from outside itself, so the menu watches
        // instead, and a click elsewhere still reaches what was clicked
        SetTimer(w, WATCH, 30, None);
        MENU_OPEN.store(true, Relaxed);
        let front = GetForegroundWindow();
        let mut hover: Option<usize> = None;
        let mut picked = 0u32;
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if r == 0 {
                PostQuitMessage(msg.wParam as i32); // the app is quitting: leave that to the main loop
                break;
            }
            if r < 0 {
                break;
            }
            if msg.hwnd == w {
                let (mx, my) = (f32::from(msg.lParam as u16 as i16), f32::from((msg.lParam >> 16) as u16 as i16));
                let inside = mx >= 0.0 && my >= 0.0 && mx < pw as f32 && my < ph as f32;
                match msg.message {
                    WM_MOUSEMOVE => {
                        let now = menu_hit(&lines, &hits, mx, my);
                        if now != hover {
                            hover = now;
                            if let Some((pm, h, _)) = render(&lines, hover) {
                                hits = h;
                                put(w, &pm, pos);
                            }
                        }
                        continue;
                    }
                    WM_LBUTTONUP | WM_RBUTTONUP => {
                        if let Some(i) = menu_hit(&lines, &hits, mx, my)
                            && let MenuLine::Choice(id, _) | MenuLine::Action(id, _, _) = lines[i]
                        {
                            picked = id;
                            break;
                        }
                        continue;
                    }
                    WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if !inside => break,
                    WM_TIMER if msg.wParam == WATCH => {
                        let mut c = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut c);
                        let over = c.x >= pos.x && c.y >= pos.y && c.x < pos.x + pw && c.y < pos.y + ph;
                        // Esc, a click anywhere else, or another window coming to the front (Alt+Tab) closes it
                        let away = !over && button_down();
                        if GetAsyncKeyState(i32::from(VK_ESCAPE)) < 0 || away || GetForegroundWindow() != front {
                            // seen here before its message arrived: a click on the notch must still not count
                            if away && GetWindowThreadProcessId(WindowFromPoint(c), std::ptr::null_mut()) == GetCurrentThreadId() {
                                SWALLOW_UNTIL.store(GetTickCount64() + 2_000, Relaxed);
                            }
                            break;
                        }
                        // the pointer left the menu: nothing stays lit
                        if !over && hover.is_some() {
                            hover = None;
                            if let Some((pm, h, _)) = render(&lines, None) {
                                hits = h;
                                put(w, &pm, pos);
                            }
                        }
                        continue;
                    }
                    _ => {}
                }
            } else if matches!(msg.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
                // a click on the notch (or another window of ours) closes the menu and is not a click on it: its
                // button-up is let go too
                SWALLOW_UNTIL.store(GetTickCount64() + 2_000, Relaxed);
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        KillTimer(w, WATCH);
        DestroyWindow(w);
        MENU_OPEN.store(false, Relaxed);
        picked
    };
    if matches!(picked, 1..=4) {
        TODAY.store(if picked == 3 { local_day() } else { 0 }, Relaxed);
    }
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
