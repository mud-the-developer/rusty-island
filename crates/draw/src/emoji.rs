//! Colour emoji from NotoColorEmoji's CBDT bitmaps (milestone 4, W4 owns this file): `ab_glyph`'s
//! `glyph_raster_image2` and `tiny_skia::Pixmap::decode_png`, cached as RGBA rasters. The text renderer falls back to
//! it for characters no font of its chains has (`Fonts::draw` / `Fonts::measure`), so emoji in notifications and the
//! launcher show. The font is memory-mapped.
//!
//! One face serves the whole process (the island's `Fonts` and the launcher's emoji column, which asks for colour
//! even where a text face has a monochrome glyph): it lives in [`FACE`], and a [`ColorFont`] only says whether its
//! `Fonts` uses it.

use crate::text::FontSpec;
use ab_glyph::{Font, FontRef, GlyphId, GlyphImageFormat, PxScale, ScaleFont};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

/// How many rasters (one glyph at one size each, a few KB) the cache keeps before it starts over.
const CACHED: usize = 192;

/// The colour emoji font, or none.
#[derive(Default)]
pub(crate) struct ColorFont {
    on: bool,
}

/// A glyph's picture at one size: premultiplied RGBA, placed relative to the pen on the baseline.
struct Raster {
    left: i32,
    top: i32,
    pm: Pixmap,
}

struct Face {
    font: FontRef<'static>,
    cache: HashMap<(u16, u16), Option<Raster>>,
}

/// The mapped font file: the first one a `Fonts` loads serves the process (there is one colour emoji font).
static FILE: OnceLock<(FontSpec, memmap2::Mmap)> = OnceLock::new();
/// The process's colour emoji face over [`FILE`], once a `Fonts` loaded one.
static FACE: Mutex<Option<Face>> = Mutex::new(None);

impl ColorFont {
    /// Maps the font at `spec`; empty when it cannot be read, has no bitmap glyphs, or another emoji font was
    /// loaded first.
    pub(crate) fn load(spec: &FontSpec) -> Self {
        let Ok(mut face) = FACE.lock() else { return Self::default() };
        if face.is_some() {
            return Self { on: FILE.get().is_some_and(|(s, _)| s == spec) };
        }
        let Some(font) = map(spec) else { return Self::default() };
        *face = Some(Face { font, cache: HashMap::new() });
        Self { on: true }
    }

    /// The advance of `c` at `px`; None when the font has no glyph for it.
    pub(crate) fn advance(&self, c: char, px: f32) -> Option<f32> {
        if !self.on {
            return None;
        }
        let face = FACE.lock().ok()?;
        let f = face.as_ref()?;
        let g = glyph(&f.font, c)?;
        Some(f.font.as_scaled(PxScale::from(px)).h_advance(g))
    }

    /// Draws `c` at pen `x` on baseline `y` at size `px`; returns its advance, or None when the font has no glyph.
    pub(crate) fn draw(&mut self, pm: &mut Pixmap, c: char, x: f32, y: f32, px: f32) -> Option<f32> {
        if !self.on {
            return None;
        }
        draw_color(pm, c, x, y, px)
    }
}

/// Draws `c` in colour from the process's emoji face (whichever `Fonts` loaded it), pen at `x` on baseline `y` at
/// text size `px`; returns its advance, or None without a face or a glyph.
pub(crate) fn draw_color(pm: &mut Pixmap, c: char, x: f32, y: f32, px: f32) -> Option<f32> {
    let mut face = FACE.lock().ok()?;
    let f = face.as_mut()?;
    let g = glyph(&f.font, c)?;
    let adv = f.font.as_scaled(PxScale::from(px)).h_advance(g);
    if f.cache.len() >= CACHED {
        f.cache.clear();
    }
    let font = &f.font;
    let r = f.cache.entry((g.0, (px * 4.0).round().clamp(1.0, 4096.0) as u16)).or_insert_with(|| raster(font, g, px));
    if let Some(r) = r {
        let paint = PixmapPaint { quality: FilterQuality::Nearest, ..PixmapPaint::default() };
        pm.draw_pixmap(x.round() as i32 + r.left, y.round() as i32 + r.top, r.pm.as_ref(), &paint, Transform::identity(), None);
    }
    Some(adv)
}

/// The width of `c` in colour at `px`, from the process's emoji face.
pub(crate) fn color_advance(c: char, px: f32) -> Option<f32> {
    let face = FACE.lock().ok()?;
    let f = face.as_ref()?;
    let g = glyph(&f.font, c)?;
    Some(f.font.as_scaled(PxScale::from(px)).h_advance(g))
}

/// Drops the cached rasters (the launcher's emoji column fills the cache; its owner calls this when it closes).
pub fn clear_emoji_cache() {
    if let Ok(mut face) = FACE.lock()
        && let Some(f) = face.as_mut()
    {
        f.cache = HashMap::new();
    }
}

fn map(spec: &FontSpec) -> Option<FontRef<'static>> {
    let (first, bytes) = match FILE.get() {
        Some(f) => f,
        None => {
            let file = std::fs::File::open(&spec.path).ok()?;
            // SAFETY: font files are not rewritten while the program runs; a changed file would only garble glyphs
            let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
            FILE.get_or_init(|| (spec.clone(), map))
        }
    };
    if first != spec {
        return None;
    }
    let font = FontRef::try_from_slice_and_index(bytes, spec.index).ok()?;
    // a colour font has a PNG strike; an outline face here would draw nothing
    let probe = font.glyph_id('😀');
    (probe.0 != 0 && font.glyph_raster_image2(probe, u16::MAX).is_some_and(|i| matches!(i.format, GlyphImageFormat::Png))).then_some(font)
}

fn glyph(font: &FontRef<'static>, c: char) -> Option<GlyphId> {
    let g = font.glyph_id(c);
    (g.0 != 0).then_some(g)
}

/// Glyph `g`'s PNG decoded and scaled to text size `px`: halved while it is twice too big (a box filter), then
/// resampled the rest of the way, so small emoji stay smooth.
fn raster(font: &FontRef<'static>, g: GlyphId, px: f32) -> Option<Raster> {
    let img = font.glyph_raster_image2(g, (px.ceil() as u16).max(1))?;
    if !matches!(img.format, GlyphImageFormat::Png) || img.pixels_per_em == 0 {
        return None;
    }
    let mut pm = Pixmap::decode_png(img.data).ok()?;
    let k = px / f32::from(img.pixels_per_em);
    let (w, h) = (((pm.width() as f32 * k).round() as u32).max(1), ((pm.height() as f32 * k).round() as u32).max(1));
    while pm.width() >= 2 * w && pm.height() >= 2 * h {
        pm = scaled(&pm, pm.width() / 2, pm.height() / 2, FilterQuality::Bilinear)?;
    }
    if (pm.width(), pm.height()) != (w, h) {
        pm = scaled(&pm, w, h, FilterQuality::Bicubic)?;
    }
    // origin: the image's bottom-left corner relative to the pen on the baseline, y up, at the strike's size
    let left = (img.origin.x * k).round() as i32;
    let top = -((img.origin.y + f32::from(img.height)) * k).round() as i32;
    Some(Raster { left, top, pm })
}

fn scaled(src: &Pixmap, w: u32, h: u32, quality: FilterQuality) -> Option<Pixmap> {
    let mut out = Pixmap::new(w, h)?;
    let (kx, ky) = (w as f32 / src.width() as f32, h as f32 / src.height() as f32);
    let paint = PixmapPaint { quality, ..PixmapPaint::default() };
    out.draw_pixmap(0, 0, src.as_ref(), &paint, Transform::from_scale(kx, ky), None);
    Some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const NOTO: &str = "/usr/share/fonts/noto/NotoColorEmoji.ttf";

    pub(crate) fn spec() -> Option<FontSpec> {
        std::path::Path::new(NOTO).exists().then(|| FontSpec { path: NOTO.into(), index: 0 })
    }

    #[test]
    fn a_cbdt_glyph_decodes_to_colour_at_text_size() {
        let Some(spec) = spec() else { return };
        let mut f = ColorFont::load(&spec);
        let adv = f.advance('😀', 20.0).expect("the font has 😀");
        assert!((20.0..30.0).contains(&adv), "about 1.25 em: {adv}");
        assert_eq!(f.advance('a', 20.0), None, "no letters in an emoji font");
        let mut pm = Pixmap::new(60, 40).unwrap();
        assert_eq!(f.draw(&mut pm, '😀', 10.0, 30.0, 20.0), Some(adv));
        // the face's yellow, opaque, around the glyph's middle: above the baseline, right of the pen
        let mid = pm.pixel(10 + (adv / 2.0) as u32, 30 - 8).unwrap();
        assert_eq!(mid.alpha(), 255);
        assert!(mid.red() > 200 && mid.green() > 150 && mid.blue() < 120, "yellow: {mid:?}");
        assert!(pm.pixel(55, 2).unwrap().alpha() == 0, "nothing far off");
        let painted: Vec<u32> = (0..40).filter(|y| (0..60).any(|x| pm.pixel(x, *y).unwrap().alpha() > 0)).collect();
        let (top, bottom) = (painted[0], *painted.last().unwrap());
        assert!(bottom > 30 && bottom <= 36 && top >= 6, "sits on the baseline like a glyph, a little below it: {top}..{bottom}");
    }

    #[test]
    fn an_unloaded_font_draws_nothing() {
        let mut f = ColorFont::default();
        assert_eq!(f.advance('😀', 20.0), None);
        let mut pm = Pixmap::new(4, 4).unwrap();
        assert_eq!(f.draw(&mut pm, '😀', 0.0, 3.0, 20.0), None);
        let missing = ColorFont::load(&FontSpec { path: "/nonexistent/emoji.ttf".into(), index: 0 });
        assert_eq!(missing.advance('😀', 20.0), None);
    }
}
