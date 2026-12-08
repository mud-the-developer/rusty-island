//! Prints the song the island sees in Windows' media session and draws the open player with it:
//! `cargo run -p island-platform --example now-playing -- [out.bmp] [scale]`.

#[cfg(windows)]
fn main() {
    use island_core::{Snapshot, config::Config, i18n::Lang, island::AppEvent};
    use island_draw::Fonts;
    use island_platform::{Island, default_fonts};
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "now-playing.bmp".into());
    let scale: f32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.5);
    let Some(m) = island_platform::win::now_playing() else {
        println!("nothing in the media session");
        return;
    };
    println!(
        "app={:?} playing={} cover={:?} tint={:?} position={} / {}",
        m.app,
        m.playing,
        m.art.as_ref().map(|a| (a.w, a.h)),
        m.tint,
        island_core::clock(m.position_at(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64)),
        island_core::clock(m.duration_ms)
    );
    let (r, b) = default_fonts();
    let mut island = Island::new(Config::default(), Lang::Ko, Fonts::new(&r, &b), scale);
    island.event(AppEvent::SnapshotUpdated { snapshot: Snapshot { media: Some(m), ..Snapshot::default() }, now_ms: 0 });
    island.event(AppEvent::HoverChanged(true));
    for _ in 0..200 {
        island.frame(16.0);
    }
    let (w, h) = island.size();
    let mut bmp = Vec::new();
    bmp.extend_from_slice(b"BM");
    let size = 54 + w * h * 4;
    for v in [size, 0, 54, 40] {
        bmp.extend_from_slice(&v.to_le_bytes());
    }
    bmp.extend_from_slice(&(w as i32).to_le_bytes());
    bmp.extend_from_slice(&(-(h as i32)).to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&32u16.to_le_bytes());
    for v in [0u32, w * h * 4, 2835, 2835, 0, 0] {
        bmp.extend_from_slice(&v.to_le_bytes());
    }
    for p in island.pixels().as_chunks::<4>().0 {
        let bg = 70 * (255 - u32::from(p[3])) / 255;
        bmp.extend_from_slice(&[(u32::from(p[2]) + bg) as u8, (u32::from(p[1]) + bg) as u8, (u32::from(p[0]) + bg) as u8, 255]);
    }
    std::fs::write(&out, bmp).unwrap();
    println!("drawn to {out}");
}

#[cfg(not(windows))]
fn main() {}
