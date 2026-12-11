//! The top bar (Linux): a graphite strip across the output. Left: workspace buttons and the focused app's name.
//! Centre: empty, for the notch. Right: tray, UE status, 한/EN, volume, Wi-Fi, battery, clock. Status icons are vector
//! paths, not font glyphs.

use crate::{Fonts, Rect, inside};
use island_core::{
    bar::{BarHit, BarState},
    i18n::Lang,
};
use tiny_skia::Pixmap;

/// How the bar is laid out. The pixmap is the bar's buffer (its size is the surface's in physical px).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarLayout {
    /// 1.0 at 100 % display scale (the island's R3 draw scale).
    pub scale: f32,
    /// The empty centre's width in physical px, centred on the pixmap: the notch's compact width with its
    /// shoulders, plus room. Left and right groups are elided before it.
    pub center_gap_px: f32,
    /// The clock's and labels' language.
    pub lang: Lang,
}

/// Where things landed in a bar frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BarDrawn {
    /// Clickable areas in physical px, in no particular order; they do not overlap.
    pub hits: Vec<(Rect, BarHit)>,
}

impl BarDrawn {
    /// What a click (or the wheel) at (x, y) hits, if anything.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<&BarHit> {
        self.hits.iter().find(|(r, _)| inside(*r, x, y)).map(|h| &h.1)
    }

    /// The rect of `hit` (to anchor the tray menu under its icon).
    #[must_use]
    pub fn rect_of(&self, hit: &BarHit) -> Option<Rect> {
        self.hits.iter().find(|(_, h)| h == hit).map(|h| h.0)
    }
}

/// Draws the whole bar into `pm` (cleared first). Items whose state is None are left out; long values are elided,
/// never drawn into the centre gap.
pub fn draw_bar(pm: &mut Pixmap, fonts: &mut Fonts, state: &BarState, layout: &BarLayout) -> BarDrawn {
    let _ = (pm, fonts, state, layout);
    todo!("D: the bar renderer") // contract stub
}
