//! The backlight (milestone 4, W1 owns this file): `/sys/class/backlight/<dev>/{brightness,max_brightness}` read at
//! start and on inotify `IN_MODIFY` of `brightness` (and of `actual_brightness`, which the kernel's own changes
//! notify), sent as `DeskMsg::Brightness` in %; and `SetBrightness("backlight", <dev>, value)` on logind's
//! `/org/freedesktop/login1/session/auto` for the control center's slider, at most 20 times a second, the last
//! value winning. No polling. The device is the one named `backlight` (as on the X13s), else the first.

use super::desk::DeskMsg;
use rustix::fs::inotify;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    mem::MaybeUninit,
    path::{Path, PathBuf},
    sync::{Condvar, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

const CLASS: &str = "/sys/class/backlight";
/// The slider's least level: a dark screen is no setting.
const FLOOR: u8 = 5;
/// The least gap between two writes (20 Hz).
const GAP: Duration = Duration::from_millis(50);

/// Starts the `backlight` reader: `DeskMsg::Brightness` now and on every change (None: no backlight).
pub(super) fn spawn(tx: Sender<DeskMsg>) {
    let Some(dev) = device() else { return };
    let run = move || watch(&dev, &tx);
    if let Err(e) = std::thread::Builder::new().name("backlight".into()).spawn(run) {
        eprintln!("rusty-island: no backlight thread: {e}");
    }
}

/// The backlight's level now, in % (None: no backlight); for `rusty-island osd brightness`.
pub(super) fn level() -> Option<u8> {
    read(&device()?)
}

fn watch(dev: &Path, tx: &Sender<DeskMsg>) {
    let mut last = read(dev);
    if last.is_some() && tx.send(DeskMsg::Brightness(last)).is_err() {
        return;
    }
    let fd = match inotify::init(inotify::CreateFlags::CLOEXEC) {
        Ok(fd) => fd,
        Err(e) => {
            eprintln!("rusty-island: backlight inotify: {e}");
            return;
        }
    };
    let flags = inotify::WatchFlags::MODIFY;
    if let Err(e) = inotify::add_watch(&fd, dev.join("brightness"), flags) {
        eprintln!("rusty-island: backlight watch: {e}");
        return;
    }
    let _ = inotify::add_watch(&fd, dev.join("actual_brightness"), flags);
    let mut buf = [MaybeUninit::<u8>::uninit(); 1024];
    let mut events = inotify::Reader::new(&fd, &mut buf);
    loop {
        match events.next() {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => {
                eprintln!("rusty-island: backlight events: {e}");
                return;
            }
        }
        let now = read(dev);
        if now != last {
            last = now;
            if tx.send(DeskMsg::Brightness(now)).is_err() {
                return;
            }
        }
    }
}

/// The backlight device: `backlight` if there is one, else the first by name.
fn device() -> Option<PathBuf> {
    let named = Path::new(CLASS).join("backlight");
    if named.exists() {
        return Some(named);
    }
    let mut all: Vec<PathBuf> = std::fs::read_dir(CLASS).ok()?.filter_map(|e| e.ok().map(|e| e.path())).collect();
    all.sort();
    all.into_iter().next()
}

fn number(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The level in % of `max_brightness`.
fn read(dev: &Path) -> Option<u8> {
    Some(pct(number(&dev.join("brightness"))?, number(&dev.join("max_brightness"))?))
}

fn pct(cur: u32, max: u32) -> u8 {
    if max == 0 {
        return 0;
    }
    (u64::from(cur.min(max)) * 100 + u64::from(max) / 2).checked_div(u64::from(max)).map_or(0, |p| p.min(100) as u8)
}

/// The raw value for `pct` % (at least [`FLOOR`] %) of `max`.
fn raw(pct: u8, max: u32) -> u32 {
    let pct = u64::from(pct.clamp(FLOOR, 100));
    ((u64::from(max) * pct + 50) / 100).max(1) as u32
}

/// The slider's wish, for the writer thread.
#[derive(Default)]
struct Wish {
    pct: Option<u8>,
    sys: Option<zbus::blocking::Connection>,
}

/// The slider's wish and its writer thread, started with the first wish.
static WRITER: LazyLock<(Mutex<Wish>, Condvar)> = LazyLock::new(|| {
    if let Err(e) = std::thread::Builder::new().name("backlight-set".into()).spawn(write_loop) {
        eprintln!("rusty-island: no backlight-set thread: {e}");
    }
    (Mutex::new(Wish::default()), Condvar::new())
});

/// Sets the backlight to `pct` % (clamped to 5..=100) through logind on the system bus `sys`, off the main thread.
pub(super) fn set(sys: Option<zbus::blocking::Connection>, pct: u8) {
    let Some(sys) = sys else {
        eprintln!("rusty-island: no system bus: the backlight stays");
        return;
    };
    let (lock, cv) = &*WRITER;
    let mut w = lock.lock().unwrap_or_else(PoisonError::into_inner);
    w.pct = Some(pct);
    w.sys = Some(sys);
    cv.notify_one();
}

/// The writer: waits for a wish, writes the newest, and keeps [`GAP`] between writes.
fn write_loop() {
    let Some(dev) = device() else { return };
    let name = dev.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (lock, cv) = &*WRITER;
    loop {
        let (pct, sys) = {
            let mut w = lock.lock().unwrap_or_else(PoisonError::into_inner);
            while w.pct.is_none() {
                w = cv.wait(w).unwrap_or_else(PoisonError::into_inner);
            }
            (w.pct.take().unwrap_or(FLOOR), w.sys.clone())
        };
        let started = Instant::now();
        if let (Some(sys), Some(max)) = (sys, number(&dev.join("max_brightness"))) {
            let path = "/org/freedesktop/login1/session/auto";
            let body = ("backlight", name.as_str(), raw(pct, max));
            if let Err(e) = sys.call_method(Some("org.freedesktop.login1"), path, Some("org.freedesktop.login1.Session"), "SetBrightness", &body) {
                eprintln!("rusty-island: SetBrightness: {e}");
            }
        }
        if let Some(rest) = GAP.checked_sub(started.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_round_both_ways_with_a_floor() {
        assert_eq!(pct(4095, 4095), 100);
        assert_eq!(pct(0, 4095), 0);
        assert_eq!(pct(2047, 4095), 50);
        assert_eq!(pct(9000, 4095), 100);
        assert_eq!(pct(5, 0), 0);
        for p in 5..=100 {
            assert_eq!(pct(raw(p, 4095), 4095), p, "{p} % comes back as itself");
        }
        assert_eq!(raw(0, 4095), raw(5, 4095), "at least 5 %");
        assert_eq!(raw(200, 4095), 4095);
        assert_eq!(raw(5, 7), 1, "never 0");
    }
}
