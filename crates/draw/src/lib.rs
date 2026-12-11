//! rusty-island's renderer: tiny-skia shapes and ab_glyph text into a premultiplied RGBA pixmap. The platforms only
//! copy the pixels to their surface (a layered window on Windows, a wl_shm buffer on Wayland), so both look the same.

mod bar;
mod companion;
mod dashboard;
mod dock;
mod island;
mod menu;
mod text;

pub use bar::{BarDrawn, BarLayout, draw_bar};
pub use companion::{Bubble, CompanionView, Hits, Look, Sprites, body_origin, companion_size, draw_companion, pose};
pub use dashboard::{DashHits, DashView, ago, dashboard_size, draw_dashboard};
pub use dock::{DockDrawn, DockLayout, DockSize, dock_size, draw_dock};
pub use island::{Accent, Drawn, IslandView, PLAYER, Rect, SHOULDER, draw_island, inside, open_height, shows_player, shrink};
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
