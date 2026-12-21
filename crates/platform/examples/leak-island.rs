//! A week of the island in a minute: new notifications (with text never seen before), new songs with covers, hovering
//! open and closed, frames drawn all along, while this process's private bytes are printed. Something that grows with
//! use shows here; the desktop readers have their own probe (`leak-probe`).

use island_core::{Icon, Media, Note, Snapshot, config::Config, i18n::Lang, island::AppEvent};
use island_draw::Fonts;
use island_platform::{Island, default_fonts};

#[cfg(windows)]
fn private_kb() -> u64 {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(), c.cb) };
    c.PrivateUsage as u64 / 1024
}
#[cfg(not(windows))]
fn private_kb() -> u64 {
    0
}

fn cover(k: u32) -> Icon {
    let side = 160u32;
    let mut px = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            px.extend_from_slice(&[((x + k * 7) % 256) as u8, ((y + k * 13) % 256) as u8, (k % 256) as u8, 255]);
        }
    }
    Icon { w: side, h: side, rgba: px.into() }
}

fn main() {
    let rounds: u32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(20);
    let (r, b) = default_fonts();
    let mut island = Island::new(Config::default(), Lang::Ko, Fonts::new(&r, &b), 1.5);
    let mut now_ms = 0u64;
    let mut notes: Vec<Note> = Vec::new();
    let hangul = |k: u32| -> String { (0..12).map(|i| char::from_u32(0xAC00 + (k * 37 + i * 101) % 11_172).unwrap_or('가')).collect() };
    let start = private_kb();
    println!("start {start} KB");
    let mut events = 0u64;
    for round in 1..=rounds {
        for step in 0..100u32 {
            let k = round * 100 + step;
            now_ms += 30_000;
            notes.insert(0, Note { id: u64::from(k), app: format!("App {}", k % 9), title: hangul(k), body: hangul(k + 1), at: i64::from(k), icon: None });
            notes.truncate(30);
            let art = cover(k / 4);
            let media = Media {
                title: hangul(k / 4),
                artist: "artist".into(),
                playing: true,
                app: "Spotify".into(),
                tint: Some(island_core::tint_of(&art.rgba)),
                art: Some(art),
                position_ms: 1000,
                duration_ms: 200_000,
                updated_ms: 0,
            };
            let snap = Snapshot { app: format!("앱 {}", k % 17), title: hangul(k + 2), media: Some(media), notes: notes.clone(), ..Snapshot::default() };
            let _ = island.event(AppEvent::SnapshotUpdated { snapshot: snap, now_ms });
            let hover = step % 3 == 0;
            let _ = island.event(AppEvent::HoverChanged(hover));
            for _ in 0..20 {
                now_ms += 16;
                island.frame(16.0);
                events += 1;
            }
            let _ = island.event(AppEvent::Tick { now_ms: now_ms + 10_000 });
        }
        println!("  {:>6} snapshots, {events} frames: {} KB (+{})", round * 100, private_kb(), private_kb() as i64 - start as i64);
    }
}
