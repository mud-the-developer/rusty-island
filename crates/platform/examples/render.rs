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

/// A few made-up notifications, newest first.
fn notes_snap() -> Snapshot {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let n = |id, app: &str, title: &str, body: &str, ago| Note { id, app: app.into(), title: title.into(), body: body.into(), at: now - ago, icon: None };
    Snapshot {
        app: "Code".into(),
        title: "main.rs — rusty-island".into(),
        media: Some(Media { title: "밤양갱".into(), artist: "비비 (BIBI)".into(), playing: true }),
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
                media: Some(Media { title: "밤양갱".into(), artist: "비비 (BIBI)".into(), playing: true }),
                workspaces: vec!["1".into(), "2".into(), "3".into()],
                active_workspace: 1,
                ..Snapshot::default()
            },
            true,
        ),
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
}
