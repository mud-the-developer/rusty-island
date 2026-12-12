//! rusty-island's renderer: tiny-skia shapes and ab_glyph text into a premultiplied RGBA pixmap. The platforms only
//! copy the pixels to their surface (a layered window on Windows, a wl_shm buffer on Wayland), so both look the same.

mod activity;
mod bar;
mod companion;
mod control;
mod dashboard;
mod dock;
mod drawer;
mod emoji;
mod island;
mod launcher;
mod menu;
mod text;

pub use bar::{BarDrawn, BarLayout, draw_bar};
pub use companion::{Bubble, CompanionView, Hits, Look, Sprites, body_origin, companion_size, draw_companion, pose};
pub use dashboard::{DashHits, DashView, ago, dashboard_size, draw_dashboard};
// milestone 4: the builders' own modules export everything they make pub (W2 control, W3 dock, W4 launcher)
pub use control::*;
pub use dock::*;
pub use drawer::{DrawerPainter, DrawerView};
pub use emoji::clear_emoji_cache;
pub use island::{Accent, Drawn, IslandView, PLAYER, Rect, SHOULDER, draw_island, inside, open_height, shows_player, shrink};
pub use launcher::*;
pub use menu::{MenuDrawn, MenuLayout, draw_menu, menu_size};
pub use text::{FontSpec, Fonts, Weight};
pub use tiny_skia::{Color, IntSize, Pixmap};

/// A colour as straight (not premultiplied) RGBA.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    #[must_use]
    pub fn with_alpha(self, a: f32) -> Self {
        Self(self.0, self.1, self.2, (f32::from(self.3) * a.clamp(0.0, 1.0)).round() as u8)
    }

    fn skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.0, self.1, self.2, self.3)
    }
}

/// Helpers for the bar, dock and menu tests: the system's fonts, a sample icon, the contrast ratio, and previews
/// written to `$RI_SHOTS` (nothing is written without it).
#[cfg(test)]
pub(crate) mod testkit {
    use crate::{FontSpec, Fonts, Rgba};
    use tiny_skia::{Pixmap, PixmapPaint, PremultipliedColorU8, Transform};

    /// Arch's Noto chain (as the Linux backend falls back to), None where it is not installed.
    pub fn system_fonts() -> Option<Fonts> {
        let f = |p: &str, index| FontSpec { path: p.into(), index };
        let regular = [f("/usr/share/fonts/noto/NotoSans-Regular.ttf", 0), f("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 1)];
        let bold = [f("/usr/share/fonts/noto/NotoSans-Bold.ttf", 0), f("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc", 1)];
        regular.iter().chain(&bold).all(|s| s.path.exists()).then(|| Fonts::new(&regular, &bold))
    }

    /// The sample icon's pixel at (x, y): an opaque diagonal gradient.
    pub fn sample_icon_pixel(x: u32, y: u32) -> PremultipliedColorU8 {
        PremultipliedColorU8::from_rgba((40 + x * 3).min(255) as u8, (90 + y * 2).min(255) as u8, 200, 255).unwrap()
    }

    /// An opaque `side` px square app icon with a rounded look.
    pub fn sample_icon(side: u32) -> island_core::Icon {
        let mut rgba = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            for x in 0..side {
                let p = sample_icon_pixel(x, y);
                rgba.extend_from_slice(&[p.red(), p.green(), p.blue(), p.alpha()]);
            }
        }
        island_core::Icon { w: side, h: side, rgba: rgba.into() }
    }

    fn luminance(c: Rgba) -> f32 {
        let lin = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
    }

    /// WCAG's contrast ratio of `fg` (blended by its alpha) over the opaque `bg`.
    pub fn contrast(fg: Rgba, bg: Rgba) -> f32 {
        let a = f32::from(fg.3) / 255.0;
        let mix = |f: u8, b: u8| (f32::from(f) * a + f32::from(b) * (1.0 - a)).round() as u8;
        let fg = Rgba(mix(fg.0, bg.0), mix(fg.1, bg.1), mix(fg.2, bg.2), 255);
        let (l1, l2) = (luminance(fg), luminance(bg));
        (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
    }

    /// The compact notch drawn over the bar's centre, as the island sits on it (the bar test's look only).
    pub fn with_notch(bar: &mut Pixmap, fonts: &mut Fonts, s: f32) {
        let st = island_core::island::AppState { app: "Firefox".into(), workspaces: vec!["1".into(), "2".into()], ..Default::default() };
        let h = (28.0 * s).round();
        let mut pm = Pixmap::new(bar.width(), bar.height()).unwrap();
        let v = crate::IslandView {
            state: &st,
            lang: island_core::i18n::Lang::En,
            w: 190.0 * s,
            h,
            compact_h: h,
            open_h: 88.0 * s,
            scale: s,
            font_px: 13.0,
            now: 0,
            now_ms: 0,
            pointer: None,
            activities: &island_core::activity::Activities::default(),
        };
        crate::draw_island(&mut pm, fonts, &v);
        bar.draw_pixmap(0, 0, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }

    /// Writes `pm` over a wallpaper-like backdrop to `$RI_SHOTS/name`, and the same 2× enlarged as `x2-name`.
    pub fn shot(name: &str, pm: &Pixmap) {
        let Some(dir) = std::env::var_os("RI_SHOTS") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let m = 24;
        let mut bg = Pixmap::new(pm.width() + 2 * m, pm.height() + 2 * m).unwrap();
        let (bw, bh) = (bg.width(), bg.height());
        for (i, p) in bg.pixels_mut().iter_mut().enumerate() {
            let (x, y) = (i as u32 % bw, i as u32 / bw);
            let t = (x as f32 / bw as f32 + y as f32 / bh as f32) / 2.0;
            *p = PremultipliedColorU8::from_rgba((70.0 + 150.0 * t) as u8, (110.0 + 40.0 * t) as u8, (170.0 - 60.0 * t) as u8, 255).unwrap();
        }
        bg.draw_pixmap(m as i32, m as i32, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        bg.save_png(dir.join(name)).unwrap();
        let mut big = Pixmap::new(bw * 2, bh * 2).unwrap();
        let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Nearest, ..PixmapPaint::default() };
        big.draw_pixmap(0, 0, bg.as_ref(), &paint, Transform::from_scale(2.0, 2.0), None);
        big.save_png(dir.join(format!("x2-{name}"))).unwrap();
    }

    #[test]
    fn every_text_colour_has_seven_to_one_on_its_plate() {
        for (fg, bg) in crate::bar::PAIRS.iter().chain(crate::dock::PAIRS).chain(crate::drawer::PAIRS).chain(crate::menu::PAIRS) {
            assert_eq!(bg.3, 255, "plates under text are solid: {bg:?}");
            let c = contrast(*fg, *bg);
            assert!(c >= 7.0, "{fg:?} on {bg:?}: {c:.2}:1");
        }
        // the island's DIM on the bar's graphite is why the bar has its own secondary colour
        assert!(contrast(Rgba(255, 255, 255, 150), crate::bar::BAR) < 7.0);
        assert!((contrast(Rgba(255, 255, 255, 255), Rgba(0, 0, 0, 255)) - 21.0).abs() < 0.01);
    }
}
