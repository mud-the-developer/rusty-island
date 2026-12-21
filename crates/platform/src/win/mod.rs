//! The Windows backend: one per-pixel-alpha layered window (transparent pixels let clicks through), frames paced by
//! DwmFlush only while the pill moves, and a worker thread that reads the desktop every half second.

mod companion;
mod desk;
pub mod paseo;
mod pause;
mod toasts;

pub use pause::wake_running;

use crate::Island;
use island_core::{
    Snapshot,
    island::{AppEvent, Effect, QUIET_FOREVER},
};
use std::{
    cell::RefCell,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicPtr, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
    Graphics::{
        Dwm::DwmFlush,
        Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
            GetMonitorInfoW, HBITMAP, HDC, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, ReleaseDC, ScreenToClient, SelectObject,
        },
    },
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook},
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext},
        Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GW_HWNDPREV, GetMessageW, GetWindow, HWND_TOPMOST, IDC_ARROW,
            KillTimer, LoadCursorW, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer,
            SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WINEVENT_OUTOFCONTEXT, WM_APP, WM_DESTROY, WM_DISPLAYCHANGE,
            WM_DPICHANGED, WM_HOTKEY, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        },
    },
};

const FRAME: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3; // in windows-sys' Controls feature, which nothing else here needs
const SNAPSHOT: u32 = WM_APP + 2;
const TICK: usize = 1;
const DEMO: usize = 2;
const RAISE: usize = 3;
const RAISE_SOON: usize = 4;

/// The system's language tag ("ko-KR").
#[must_use]
pub fn locale() -> String {
    let mut buf = [0u16; 85];
    let n = unsafe { windows_sys::Win32::Globalization::GetUserDefaultLocaleName(buf.as_mut_ptr(), 85) };
    String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize])
}

/// False when another rusty-island runs in this session.
#[must_use]
pub fn single_instance() -> bool {
    let name = desk::wide("Local\\rusty-island");
    let h = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
    !h.is_null() && unsafe { GetLastError() } != 183 // ERROR_ALREADY_EXISTS; the handle lives as long as the process
}

/// `%APPDATA%\rusty-island`.
#[must_use]
pub fn config_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("rusty-island"))
}

struct App {
    hwnd: HWND,
    island: Island,
    hovered: bool,
    last_frame: Option<Instant>,
    start: Instant,
    last: Snapshot,
    demo: bool,
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u8,
    bmp_size: (u32, u32),
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

static WND: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
static ANIMATING: AtomicBool = AtomicBool::new(false);
static POSTED: AtomicBool = AtomicBool::new(false);
static PACER: OnceLock<std::thread::Thread> = OnceLock::new();

/// Runs the island until the window closes. `demo` shows a made-up notification now and then (for screenshots).
pub fn run(island: Island, demo: bool) {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let class = desk::wide("rusty_island");
    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: hinst,
        lpszClassName: class.as_ptr(),
        hCursor: unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) },
        ..unsafe { std::mem::zeroed() }
    };
    unsafe { RegisterClassW(&wc) };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return;
    }
    WND.store(hwnd, Relaxed);
    let mut island = island;
    island.set_scale(scale_of(hwnd, &island.config));
    let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
    APP.with_borrow_mut(|a| {
        *a = Some(App {
            hwnd,
            island,
            hovered: false,
            last_frame: None,
            start: Instant::now(),
            last: Snapshot::default(),
            demo,
            dc,
            bmp: std::ptr::null_mut(),
            bits: std::ptr::null_mut(),
            bmp_size: (0, 0),
        });
    });
    with(|a| {
        a.island.frame(16.0);
        a.present();
    });
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    spawn_pacer();
    spawn_reader(hwnd as usize);
    with(|a| companion::start(&a.island.config, a.island.lang()));
    unsafe {
        SetTimer(hwnd, RAISE, 500, None);
        // WinRust's menu bar raises itself when the front window changes: follow it at once, and once more just after
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, std::ptr::null_mut(), Some(foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
    }
    toasts::watch();
    pause::register_hotkey(hwnd);
    if demo {
        unsafe { SetTimer(hwnd, DEMO, 2_500, None) };
    }
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

/// Wakes the frame thread: it posts FRAME after each DWM composition while the pill moves.
fn animate() {
    if !ANIMATING.swap(true, Relaxed)
        && let Some(t) = PACER.get()
    {
        t.unpark();
    }
}

/// A thread with a name, which Windows shows to profilers and debuggers.
pub(super) fn named<F: FnOnce() + Send + 'static>(name: &str, f: F) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new().name(name.into()).spawn(f).expect("a thread")
}

fn spawn_pacer() {
    let t = named("island-pacer", || {
        loop {
            if !ANIMATING.load(Relaxed) {
                std::thread::park();
                continue;
            }
            if unsafe { DwmFlush() } < 0 {
                std::thread::sleep(Duration::from_millis(13));
            }
            if !POSTED.swap(true, Relaxed) {
                unsafe { PostMessageW(WND.load(Relaxed), FRAME, 0, 0) };
            }
        }
    });
    let _ = PACER.set(t.thread().clone());
}

fn spawn_reader(hwnd: usize) {
    named("island-reader", move || {
        desk::com();
        let mut r = desk::Reader::new(hwnd as HWND);
        let mut last: Option<Snapshot> = None;
        loop {
            let s = r.read();
            if last.as_ref() != Some(&s) {
                last = Some(s.clone());
                let ptr = Box::into_raw(Box::new(s));
                if unsafe { PostMessageW(hwnd as HWND, SNAPSHOT, 0, ptr as LPARAM) } == 0 {
                    drop(unsafe { Box::from_raw(ptr) });
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

impl App {
    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    /// Back above the other topmost bars: WinRust's menu bar raises itself when the front window changes.
    fn raise(&self) {
        if pause::menu_open() {
            return; // the menu stays above the notch while it is open
        }
        unsafe {
            if !GetWindow(self.hwnd, GW_HWNDPREV).is_null() {
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    fn event(&mut self, e: AppEvent) {
        self.raise();
        let effects = self.island.event(e);
        for fx in effects {
            run_effect(fx, self.island.config.island.dismiss_shown.unwrap_or(false));
        }
        if self.island.waiting() {
            unsafe { SetTimer(self.hwnd, TICK, 200, None) };
        } else {
            unsafe { KillTimer(self.hwnd, TICK) };
        }
        animate();
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let dt = self.last_frame.map_or(16.0, |t| (now - t).as_secs_f32() * 1000.0).min(50.0);
        self.last_frame = Some(now);
        if pause::hidden() {
            // nobody sees it: stop until the notch is shown again (show_again draws it then)
            ANIMATING.store(false, Relaxed);
            self.last_frame = None;
            return;
        }
        let moving = self.island.frame(dt);
        self.present();
        if !moving {
            ANIMATING.store(false, Relaxed);
            self.last_frame = None;
        }
    }

    /// Copies the frame (RGBA) into the DIB (BGRA) and hands it to the window at the top centre of the primary screen.
    fn present(&mut self) {
        if pause::hidden() {
            return; // drawn again when it comes back
        }
        let (w, h) = self.island.size();
        if self.bmp_size != (w, h) {
            if !self.bmp.is_null() {
                unsafe { DeleteObject(self.bmp) };
            }
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..unsafe { std::mem::zeroed() }
                },
                ..unsafe { std::mem::zeroed() }
            };
            let mut bits = std::ptr::null_mut();
            self.bmp = unsafe { CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0) };
            self.bits = bits.cast();
            self.bmp_size = (w, h);
            unsafe { SelectObject(self.dc, self.bmp) };
        }
        if self.bits.is_null() {
            return;
        }
        let src = self.island.pixels();
        let dst = unsafe { std::slice::from_raw_parts_mut(self.bits, src.len()) };
        for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
        let mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            ..unsafe { std::mem::zeroed() }
        };
        unsafe { GetMonitorInfoW(mon, &mut mi) };
        let r = mi.rcMonitor;
        let top = (self.island.config.island.top.max(0) as f32 * self.island.scale()).round() as i32;
        let pos = POINT { x: r.left + (r.right - r.left - w as i32) / 2, y: r.top + top };
        let size = SIZE { cx: w as i32, cy: h as i32 };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let screen = unsafe { GetDC(std::ptr::null_mut()) };
        unsafe {
            UpdateLayeredWindow(self.hwnd, screen, &pos, &size, self.dc, &origin, 0, &blend, ULW_ALPHA);
            ReleaseDC(std::ptr::null_mut(), screen);
        }
    }
}

fn run_effect(fx: Effect, dismiss_shown: bool) {
    match fx {
        // shown on the banner: Windows keeps it in its notification center (and so does the list) unless configured
        Effect::DismissNotification { auto: true, .. } if !dismiss_shown => {}
        Effect::DismissNotification { id, delay_ms, .. } => {
            std::thread::spawn(move || {
                desk::com();
                std::thread::sleep(Duration::from_millis(delay_ms));
                desk::dismiss(id);
            });
        }
        Effect::OpenNotification { id } => {
            std::thread::spawn(move || {
                desk::com();
                desk::open_app(id);
            });
        }
        Effect::MediaToggle | Effect::MediaPrev | Effect::MediaNext => {
            std::thread::spawn(move || {
                desk::com();
                desk::media(&fx);
            });
        }
        Effect::WorkspaceUp => desk::switch_desktop(false),
        Effect::WorkspaceDown => desk::switch_desktop(true),
        // the control center (palette) arrives in milestone 2
        Effect::OpenControlCenter => {}
    }
}

unsafe extern "system" fn foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    toasts::poke(); // back from another app or the lock screen: anything new is worth a look
    let w = WND.load(Relaxed);
    unsafe {
        SetWindowPos(w, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        SetTimer(w, RAISE_SOON, 120, None);
    }
}

fn lo(l: LPARAM) -> f32 {
    f32::from(l as u16 as i16)
}

fn hi(l: LPARAM) -> f32 {
    f32::from((l >> 16) as u16 as i16)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = match msg {
        FRAME => {
            POSTED.store(false, Relaxed);
            with(App::frame)
        }
        SNAPSHOT => {
            let s = *unsafe { Box::from_raw(lp as *mut Snapshot) };
            with(|a| {
                a.last = s.clone();
                let now_ms = a.now();
                a.event(AppEvent::SnapshotUpdated { snapshot: s, now_ms });
            })
        }
        WM_MOUSEMOVE => with(|a| {
            let on = a.island.hit(lo(lp), hi(lp));
            if a.island.set_pointer(Some((lo(lp), hi(lp)))) {
                animate(); // a card lit up or went dark
            }
            if on && !a.hovered {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                unsafe { TrackMouseEvent(&mut t) };
            }
            if on != a.hovered {
                a.hovered = on;
                a.event(AppEvent::HoverChanged(on));
            }
        }),
        WM_MOUSELEAVE => with(|a| {
            a.island.set_pointer(None);
            if a.hovered {
                a.hovered = false;
                a.event(AppEvent::HoverChanged(false));
            }
        }),
        WM_LBUTTONUP if pause::swallow_up() => Some(()),
        WM_LBUTTONUP => with(|a| {
            let now_ms = a.now();
            let e = a.island.click(lo(lp), hi(lp), now_ms);
            a.event(e);
        }),
        // the pause menu; the borrow is let go while it is open, as the menu runs its own message loop
        WM_RBUTTONUP if pause::swallow_up() => Some(()),
        WM_RBUTTONUP => {
            let Some((lang, quiet)) = with(|a| (a.island.lang(), a.island.state.quiet(a.now()))) else { return 0 };
            match pause::menu(lang, quiet, &mut |lines, hover| with(|a| a.island.menu_frame(lines, hover)).flatten()) {
                Some(pause::Pick::Quiet(d)) => with(|a| {
                    let now_ms = a.now();
                    let until = d.map(|d| if d == QUIET_FOREVER { QUIET_FOREVER } else { now_ms + d });
                    unsafe {
                        match d {
                            Some(d) if d != QUIET_FOREVER => SetTimer(hwnd, pause::QUIET_END, pause::timer_ms(d), None),
                            _ => KillTimer(hwnd, pause::QUIET_END) as usize,
                        };
                    }
                    a.event(AppEvent::SetQuiet { until, now_ms });
                }),
                Some(pause::Pick::Hide(d)) => with(|a| {
                    if a.hovered {
                        a.hovered = false;
                        a.island.set_pointer(None);
                        a.event(AppEvent::HoverChanged(false));
                    }
                    pause::hide(hwnd, d);
                }),
                None => Some(()),
            }
        }
        WM_HOTKEY if wp == pause::HOTKEY as usize => {
            if pause::hidden() {
                show_again(hwnd)
            } else {
                with(|a| {
                    if a.hovered {
                        a.hovered = false;
                        a.island.set_pointer(None);
                        a.event(AppEvent::HoverChanged(false));
                    }
                    pause::hide(hwnd, None);
                })
            }
        }
        pause::SHOW_AGAIN => show_again(hwnd),
        WM_TIMER if wp == pause::UNHIDE => show_again(hwnd),
        WM_TIMER if wp == pause::QUIET_END => with(|a| {
            unsafe { KillTimer(hwnd, pause::QUIET_END) };
            let now_ms = a.now();
            a.event(AppEvent::SetQuiet { until: None, now_ms });
        }),
        WM_MOUSEWHEEL => with(|a| {
            let now_ms = a.now();
            let up = (wp >> 16) as u16 as i16 > 0;
            // the wheel's point is on the screen
            let mut p = POINT { x: lo(lp) as i32, y: hi(lp) as i32 };
            unsafe { ScreenToClient(hwnd, &mut p) };
            let e = a.island.wheel(p.x as f32, p.y as f32, up, now_ms);
            a.event(e);
        }),
        WM_TIMER if wp == TICK => with(|a| {
            let now_ms = a.now();
            a.event(AppEvent::Tick { now_ms });
        }),
        WM_TIMER if wp == RAISE => with(|a| {
            let s = scale_of(hwnd, &a.island.config);
            if (s - a.island.scale()).abs() > f32::EPSILON {
                a.island.set_scale(s); // WinRust's UI scale was changed
                a.island.frame(16.0);
                a.present();
            }
            a.raise();
            if pause::today_over() {
                // "for today" ends at the local midnight, whatever the app's own clock says after a sleep
                unsafe { KillTimer(hwnd, pause::QUIET_END) };
                let now_ms = a.now();
                a.event(AppEvent::SetQuiet { until: None, now_ms });
            }
            static TICKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if TICKS.fetch_add(1, Relaxed) % 120 == 119 {
                toasts::watch(); // once a minute: follows a restarted shell
            }
        }),
        WM_TIMER if wp == RAISE_SOON => with(|a| {
            unsafe { KillTimer(hwnd, RAISE_SOON) };
            a.raise();
        }),
        WM_TIMER if wp == DEMO => with(|a| {
            unsafe { SetTimer(hwnd, DEMO, 12_000, None) };
            if a.demo {
                let mut s = a.last.clone();
                let n = a.now() / 1000;
                s.notes.insert(
                    0,
                    island_core::Note {
                        id: n,
                        app: "rusty-island".into(),
                        title: format!("데모 알림 {n}"),
                        body: "demo notification".into(),
                        at: 0,
                        icon: None,
                    },
                );
                let now_ms = a.now();
                a.event(AppEvent::SnapshotUpdated { snapshot: s, now_ms });
            }
        }),
        WM_DPICHANGED | WM_DISPLAYCHANGE => with(|a| {
            a.island.set_scale(scale_of(hwnd, &a.island.config));
            a.island.frame(16.0);
            a.present();
        }),
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            Some(())
        }
        _ => None,
    };
    if handled.is_some() {
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Brings a hidden notch back, drawn as it is now.
fn show_again(hwnd: HWND) -> Option<()> {
    pause::show(hwnd);
    with(|a| {
        a.island.frame(16.0);
        a.present();
        a.raise();
    })
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// The window's DPI scale times the island's own: the config's `scale`, else WinRust's UI scale.
fn scale_of(hwnd: HWND, config: &island_core::config::Config) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    dpi * ui_factor(config.island.scale)
}

/// The size the user picked on top of DPI: `island.scale` from the config, else WinRust's UI scale.
pub(super) fn ui_factor(fixed: Option<f32>) -> f32 {
    fixed.unwrap_or_else(winrust_ui_scale).clamp(0.5, 3.0)
}

/// `%ProgramData%\WinRust\ui-scale.txt` (a percent), as WinRust's size page writes it; 1.0 without it.
fn winrust_ui_scale() -> f32 {
    std::env::var_os("ProgramData")
        .and_then(|p| std::fs::read_to_string(std::path::Path::new(&p).join("WinRust").join("ui-scale.txt")).ok())
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| (100.0..=200.0).contains(v))
        .map_or(1.0, |v| v / 100.0)
}

/// The song the island would show now, as the reader sees it (for the `now-playing` example).
#[must_use]
pub fn now_playing() -> Option<island_core::Media> {
    desk::com();
    desk::Reader::new(std::ptr::null_mut()).read().media
}

/// Runs one part of the desktop reader `n` times on this thread, for the leak probe example.
#[doc(hidden)]
pub fn probe(part: &str, n: usize) {
    desk::com();
    let mut r = desk::Reader::new(std::ptr::null_mut());
    for _ in 0..n {
        r.probe(part);
    }
}
