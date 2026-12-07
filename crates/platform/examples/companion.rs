//! Renders the companion in every look into one PNG sheet: `cargo run -p island-platform --example companion -- out.png [art dir]`.

use island_core::{companion::Mode, config::Art, i18n::Lang};
use island_draw::{Bubble, CompanionView, Fonts, Look, Pixmap, Sprites, companion_size, draw_companion};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "companion.png".into());
    let art = args.next().map(std::path::PathBuf::from);
    let (regular, bold) = island_platform::default_fonts();
    let mut fonts = Fonts::new(&regular, &bold);
    let scale = 1.25;
    let sprites = Sprites::load(art.as_deref(), Art::default(), (128.0 * scale) as u32);
    let (w, h) = companion_size(sprites.px(), scale);
    let ask = Bubble::Ask {
        agent: "rusty-island".into(),
        tool: "Bash".into(),
        text: "cargo test --workspace".into(),
        detail: "Run the test suite".into(),
        index: 0,
        count: 2,
    };
    let done = Bubble::Note { mode: Mode::Done, agent: "Fix notch edges".into(), text: String::new() };
    let err = Bubble::Note { mode: Mode::Error, agent: "paseo-bridge".into(), text: "Rate limited, retry in 30 s".into() };
    let off = Bubble::Info { text: "Paseo 비밀번호가 필요해요 · 클릭해서 입력".into() };
    let cells: [(Look, Option<&Bubble>, bool); 8] = [
        (Look::Idle, None, false),
        (Look::Working, None, false),
        (Look::Ask, Some(&ask), false),
        (Look::Done, Some(&done), false),
        (Look::Error, Some(&err), false),
        (Look::Offline, Some(&off), false),
        (Look::Ask, Some(&ask), true),
        (Look::Poke, None, false),
    ];
    let mut sheet = Pixmap::new(w * 4, h * 2).unwrap();
    sheet.fill(tiny_skia_bg());
    let mut pm = Pixmap::new(w, h).unwrap();
    for (i, (look, bubble, below)) in cells.into_iter().enumerate() {
        draw_companion(&mut pm, &mut fonts, &sprites, &CompanionView { look, t_ms: 700, bubble, below, scale, lang: Lang::Ko });
        sheet.draw_pixmap(((i % 4) as u32 * w) as i32, ((i / 4) as u32 * h) as i32, pm.as_ref(), &Default::default(), Default::default(), None);
    }
    sheet.save_png(&out).unwrap();
    println!("{out}: {}x{}", sheet.width(), sheet.height());
    dashboard(&out.replace(".png", "-dashboard.png"), &mut fonts, scale);
}

/// The dashboard with made-up sessions.
fn dashboard(out: &str, fonts: &mut Fonts, scale: f32) {
    use island_core::paseo::{Agent, Permission, Status};
    let now = 1_796_634_000;
    let mk = |id: &str, title: &str, status, model: &str, branch: &str, ago: i64| Agent {
        id: id.into(),
        title: title.into(),
        status,
        provider: if model.starts_with("gpt") { "codex".into() } else { "claude".into() },
        model: model.into(),
        branch: branch.into(),
        updated: Some(now - ago),
        ..Agent::default()
    };
    let mut ask = mk("1", "Companion dashboard", Status::Running, "opus-5.5", "main", 20);
    ask.pending.push(Permission { id: "p".into(), tool: "Bash".into(), title: "cargo test --workspace".into(), detail: String::new() });
    let a2 = mk("2", "Notch edge polish", Status::Running, "sonnet-5.5", "notch-edges", 95);
    let a3 = mk("3", "WinRust web-app pins", Status::Idle, "opus-5.5", "mac-style", 1800);
    let a4 = mk("4", "Linux layer-shell backend", Status::Idle, "opus-5.5", "m3-linux", 7200);
    let mut a5 = mk("5", "Relay pairing probe", Status::Error, "gpt-5.5-codex", "main", 300);
    a5.last_error = Some("Rate limited · retry in 30 s".into());
    let a6 = mk("6", "Docs: companion art", Status::Idle, "haiku-5.5", "main", 90_000);
    let sample = vec![&ask, &a2, &a3, &a4, &a5, &a6];
    // DASH_AGENTS=<a fetch_agents_response frame saved as JSON>: the real list instead of the made-up one
    let mut state = island_core::companion::Companion::new(3000, 3000);
    state.set_connected(true, "");
    let real = std::env::var("DASH_AGENTS").ok().and_then(|f| std::fs::read_to_string(f).ok());
    let now = match &real {
        Some(t) => {
            state.apply(island_core::paseo::parse(t), 0);
            std::env::var("DASH_NOW").ok().and_then(|n| n.parse().ok()).unwrap_or(now)
        }
        None => {
            state.apply(island_core::paseo::Incoming::Agents(sample.into_iter().cloned().collect()), 0);
            now
        }
    };
    let sections = state.board(now);
    let show_old = std::env::var("DASH_OLD").is_ok();
    let max_h = std::env::var("DASH_MAX_H").ok().and_then(|n| n.parse().ok()).unwrap_or(2000);
    let (w, h) = island_draw::dashboard_size(&sections, show_old, scale, max_h);
    let mut pm = Pixmap::new(w, h).unwrap();
    island_draw::draw_dashboard(
        &mut pm,
        fonts,
        &island_draw::DashView { sections: &sections, show_old, now, scale, lang: Lang::Ko, scroll: 0.0, connected: true },
    );
    let mut bg = Pixmap::new(w + 40, h + 40).unwrap();
    bg.fill(tiny_skia_bg());
    bg.draw_pixmap(20, 20, pm.as_ref(), &Default::default(), Default::default(), None);
    bg.save_png(out).unwrap();
    println!("{out}: {w}x{h}");
}

fn tiny_skia_bg() -> island_draw::Color {
    island_draw::Color::from_rgba8(120, 110, 140, 255)
}
