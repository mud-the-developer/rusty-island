//! Draws the island's states to BMP files with the real fonts, to look at without a desktop:
//! `cargo run -p island-platform --example render -- <out dir> [scale]`.

use island_core::{Media, Note, Snapshot, config::Config, i18n::Lang, island::AppEvent};
use island_draw::Fonts;
use island_platform::{Island, default_fonts};

fn bmp(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) {
    let mut out = Vec::with_capacity(54 + rgba.len());
    let size = 54 + rgba.len() as u32;
    out.extend_from_slice(b"BM");
    for v in [size, 0, 54, 40] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    for v in [0u32, rgba.len() as u32, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    // over a grey "menu bar" so the edges show
    for p in rgba.as_chunks::<4>().0 {
        let a = u32::from(p[3]);
        let bg = 70 * (255 - a) / 255;
        out.extend_from_slice(&[(u32::from(p[2]) + bg) as u8, (u32::from(p[1]) + bg) as u8, (u32::from(p[0]) + bg) as u8, 255]);
    }
    std::fs::write(path, out).unwrap();
}

/// A song with a made-up cover: a sunset gradient, no real artwork.
fn song(playing: bool, art: bool) -> Media {
    let side = 96u32;
    let mut px = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let t = (x + y) as f32 / (2 * side) as f32;
            px.extend_from_slice(&[(250.0 - 60.0 * t) as u8, (90.0 + 40.0 * t) as u8, (120.0 + 110.0 * t) as u8, 255]);
        }
    }
    let icon = island_core::Icon { w: side, h: side, rgba: px.into() };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    Media {
        title: "밤양갱".into(),
        artist: "비비 (BIBI)".into(),
        playing,
        app: "Spotify".into(),
        tint: Some(island_core::tint_of(&icon.rgba)),
        art: art.then_some(icon),
        position_ms: 61_000,
        duration_ms: 146_000,
        updated_ms: now,
    }
}

/// A few made-up notifications, newest first.
fn notes_snap() -> Snapshot {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let n = |id, app: &str, title: &str, body: &str, ago| Note { id, app: app.into(), title: title.into(), body: body.into(), at: now - ago, icon: None };
    Snapshot {
        app: "Code".into(),
        title: "main.rs — rusty-island".into(),
        media: Some(song(true, true)),
        notes: vec![
            n(5, "Claude Code", "✅ cargo test finished in 2m05s", "all 25 passed", 20),
            n(7, "Slack", "디자인 리뷰", "노치 목록 시안 올렸어요, 확인 부탁해요", 140),
            n(6, "Slack", "#release", "v0.3 태그 찍었습니다", 600),
            n(4, "Slack", "점심", "오늘 12시 반 어때요?", 3_000),
            n(3, "Outlook", "Weekly sync moved to 3 PM", "", 1_900),
            n(2, "Windows Security", "Scan finished", "No threats found", 7_400),
            n(1, "Calendar", "Lunch", "12:30 · 2F", 30_000),
        ],
        workspaces: vec!["1".into(), "2".into()],
        ..Snapshot::default()
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let scale: f32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let (r, b) = default_fonts();
    let shots: Vec<(&str, Lang, Snapshot, bool)> = vec![
        ("compact", Lang::Ko, Snapshot { app: "Windows Terminal".into(), workspaces: vec!["1".into(), "2".into(), "3".into()], ..Snapshot::default() }, false),
        (
            "media",
            Lang::Ko,
            Snapshot {
                app: "Spotify".into(),
                title: "".into(),
                media: Some(song(true, true)),
                workspaces: vec!["1".into(), "2".into(), "3".into()],
                active_workspace: 1,
                ..Snapshot::default()
            },
            true,
        ),
        ("media-paused", Lang::Ko, Snapshot { media: Some(song(false, false)), ..Snapshot::default() }, true),
        ("compact-song", Lang::Ko, Snapshot { app: "Spotify".into(), media: Some(song(true, true)), ..Snapshot::default() }, false),
        ("banner", Lang::Ko, notes_snap(), false),
        ("list", Lang::Ko, notes_snap(), true),
        ("list-open", Lang::Ko, notes_snap(), true),
    ];
    for (name, lang, snapshot, hover) in shots {
        let mut island = Island::new(Config::default(), lang, Fonts::new(&r, &b), scale);
        // the first snapshot is what was there at start; the banner shows what comes after
        let old = Snapshot { notes: snapshot.notes.iter().skip(2).cloned().collect(), ..snapshot.clone() };
        island.event(AppEvent::SnapshotUpdated { snapshot: old, now_ms: 0 });
        island.event(AppEvent::SnapshotUpdated { snapshot, now_ms: 1 });
        if hover {
            island.event(AppEvent::HoverChanged(true));
        }
        if name == "list-open" {
            island.event(AppEvent::ToggleGroup { app: "Slack".into() });
        }
        let mut n = 0;
        while island.frame(16.0) && n < 500 {
            n += 1;
        }
        let (w, h) = island.size();
        bmp(&dir.join(format!("{name}.bmp")), w, h, island.pixels());
    }
    // the right-click menu while paused, the pointer on "1시간" under "알림 일시중지"
    let mut island = Island::new(Config::default(), Lang::Ko, Fonts::new(&r, &b), scale);
    use island_core::i18n::{Key, t};
    use island_draw::{MenuGlyph, MenuLine};
    let ko = |k| t(Lang::Ko, k);
    let lines = [
        MenuLine::Action(1, MenuGlyph::Bell, ko(Key::ResumeNotifications)),
        MenuLine::Separator,
        MenuLine::Title(MenuGlyph::Moon, ko(Key::PauseNotifications)),
        MenuLine::Choice(2, ko(Key::ForAnHour)),
        MenuLine::Choice(3, ko(Key::ForToday)),
        MenuLine::Choice(4, ko(Key::UntilResumed)),
        MenuLine::Separator,
        MenuLine::Title(MenuGlyph::Hidden, ko(Key::HideNotch)),
        MenuLine::Choice(5, ko(Key::ForAnHour)),
        MenuLine::Choice(6, ko(Key::UntilResumedHint)),
    ];
    if let Some((pm, _, _)) = island.menu_frame(&lines, Some(3)) {
        bmp(&dir.join("menu.bmp"), pm.width(), pm.height(), pm.data());
    }
}
