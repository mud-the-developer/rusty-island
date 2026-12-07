//! When to read Windows' notifications again, without asking every half second. Listing them is a cross-process call
//! (~6 ms of CPU), and the listener's own change event is only for packaged apps. A toast shows as a window of the
//! shell processes that draw toasts, so a WinEvent hook on just those processes says "maybe new" the moment one pops
//! up; the reader then looks. Toasts that never pop up (Do not disturb, the lock screen) wait for its slow fallback.

use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE},
    System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{EVENT_OBJECT_SHOW, WINEVENT_OUTOFCONTEXT},
    },
};

/// Something may have changed: read the notifications on the next look. True at start.
pub static DIRTY: AtomicBool = AtomicBool::new(true);

/// The processes that show toast popups (Windows 11 has moved them between these).
const HOSTS: [&str; 2] = ["shellexperiencehost.exe", "shellhost.exe"];

thread_local! {
    static HOOKS: RefCell<Vec<(u32, HWINEVENTHOOK)>> = const { RefCell::new(Vec::new()) };
}

/// Hooks the toast hosts that run now, and lets go of ones that are gone. Call on a thread with a message loop, and
/// again from time to time to follow a restarted shell.
pub fn watch() {
    let pids = host_pids();
    HOOKS.with(|h| {
        let mut h = h.borrow_mut();
        h.retain(|(pid, hook)| {
            let keep = pids.contains(pid);
            if !keep {
                unsafe { UnhookWinEvent(*hook) };
            }
            keep
        });
        for pid in pids {
            if h.iter().any(|(p, _)| *p == pid) {
                continue;
            }
            let hook = unsafe { SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, std::ptr::null_mut(), Some(shown), pid, 0, WINEVENT_OUTOFCONTEXT) };
            if !hook.is_null() {
                h.push((pid, hook));
            }
        }
    });
}

/// Read again soon, for a reason other than a popup (the user came back to the desktop, say).
pub fn poke() {
    DIRTY.store(true, Relaxed);
}

unsafe extern "system" fn shown(_: HWINEVENTHOOK, _: u32, _: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    const OBJID_WINDOW: i32 = 0;
    const CHILDID_SELF: i32 = 0;
    if id_object == OBJID_WINDOW && id_child == CHILDID_SELF {
        DIRTY.store(true, Relaxed);
    }
}

fn host_pids() -> Vec<u32> {
    let mut out = Vec::new();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return out;
    }
    let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..unsafe { std::mem::zeroed() } };
    let mut ok = unsafe { Process32FirstW(snap, &mut e) } != 0;
    while ok {
        let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
        let name = String::from_utf16_lossy(&e.szExeFile[..n]).to_ascii_lowercase();
        if HOSTS.contains(&name.as_str()) {
            out.push(e.th32ProcessID);
        }
        ok = unsafe { Process32NextW(snap, &mut e) } != 0;
    }
    unsafe { CloseHandle(snap) };
    out
}
