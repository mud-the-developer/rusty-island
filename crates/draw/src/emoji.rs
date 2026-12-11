//! Colour emoji from NotoColorEmoji's CBDT bitmaps (milestone 4, W4 owns this file): `ab_glyph`'s
//! `glyph_raster_image2` and `tiny_skia::Pixmap::decode_png`, cached as RGBA rasters. The text renderer falls back to
//! it for characters no font of its chains has (`Fonts::draw` / `Fonts::measure`), so emoji in notifications and the
//! launcher show. The font is memory-mapped.

use crate::text::FontSpec;
use tiny_skia::Pixmap;

/// The colour emoji font, or none.
#[derive(Default)]
pub(crate) struct ColorFont {
    // contract stub (W4): fields are W4's
}

impl ColorFont {
    /// Maps the font at `spec`; empty when it cannot be read.
    pub(crate) fn load(spec: &FontSpec) -> Self {
        // contract stub (W4): no colour emoji
        let _ = spec;
        Self::default()
    }

    /// The advance of `c` at `px`; None when the font has no glyph for it.
    pub(crate) fn advance(&self, c: char, px: f32) -> Option<f32> {
        // contract stub (W4)
        let _ = (c, px);
        None
    }

    /// Draws `c` at pen `x` on baseline `y` at size `px`; returns its advance, or None when the font has no glyph.
    pub(crate) fn draw(&mut self, pm: &mut Pixmap, c: char, x: f32, y: f32, px: f32) -> Option<f32> {
        // contract stub (W4)
        let _ = (pm, c, x, y, px);
        None
    }
}
