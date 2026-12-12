//! Text with ab_glyph. Font files are memory-mapped (shared, file-backed pages: a 4 MB CJK font costs almost no
//! private memory), glyph outlines are read on demand, and rasterized glyphs are cached by size.
//! Each weight is a chain of fonts: a Latin UI face first, then a CJK face for Hangul and other scripts.

use crate::Rgba;
use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};
use std::{collections::HashMap, path::PathBuf};
use tiny_skia::Pixmap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Bold,
}

/// A font file and, for a collection (.ttc), the face in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontSpec {
    pub path: PathBuf,
    pub index: u32,
}

struct Raster {
    left: i32,
    top: i32,
    w: usize,
    h: usize,
    cov: Vec<u8>,
}

pub struct Fonts {
    regular: Vec<FontRef<'static>>,
    bold: Vec<FontRef<'static>>,
    cache: HashMap<(Weight, usize, u16, u16), Option<Raster>>,
    /// The colour emoji fallback for characters neither chain has (W4: `emoji.rs`).
    emoji: crate::emoji::ColorFont,
}

fn load(specs: &[FontSpec]) -> Vec<FontRef<'static>> {
    specs
        .iter()
        .filter_map(|s| {
            let file = std::fs::File::open(&s.path).ok()?;
            // SAFETY: font files are not rewritten while the program runs; a changed file would only garble glyphs
            let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
            let bytes: &'static [u8] = Box::leak(Box::new(map)); // kept for the program's life, like the fonts
            FontRef::try_from_slice_and_index(bytes, s.index).ok()
        })
        .collect()
}

impl Fonts {
    /// The regular and bold chains. Missing files are skipped; text in a script no font has is left out.
    #[must_use]
    pub fn new(regular: &[FontSpec], bold: &[FontSpec]) -> Self {
        let regular = load(regular);
        let mut bold = load(bold);
        if bold.is_empty() {
            bold = regular.clone();
        }
        Self { regular, bold, cache: HashMap::new(), emoji: crate::emoji::ColorFont::default() }
    }

    /// Uses the colour emoji font at `spec` (NotoColorEmoji's CBDT) for characters neither chain has.
    pub fn set_emoji(&mut self, spec: &FontSpec) {
        self.emoji = crate::emoji::ColorFont::load(spec);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.regular.is_empty()
    }

    fn chain(&self, w: Weight) -> &[FontRef<'static>] {
        if w == Weight::Bold { &self.bold } else { &self.regular }
    }

    /// The first font of the chain that has `c`.
    fn face_for(&self, w: Weight, c: char) -> Option<(usize, GlyphId)> {
        self.chain(w).iter().enumerate().find_map(|(i, f)| {
            let g = f.glyph_id(c);
            (g.0 != 0).then_some((i, g))
        })
    }

    /// Width of `s` in pixels.
    pub fn measure(&self, s: &str, px: f32, w: Weight) -> f32 {
        s.chars().map(|c| self.advance(c, px, w)).sum()
    }

    fn advance(&self, c: char, px: f32, w: Weight) -> f32 {
        self.face_for(w, c).map_or_else(|| self.emoji.advance(c, px).unwrap_or(0.0), |(i, g)| self.chain(w)[i].as_scaled(PxScale::from(px)).h_advance(g))
    }

    /// Byte end of the longest prefix fitting `room`, at a UTF-8 boundary.
    pub(crate) fn fitting_prefix(&self, s: &str, px: f32, w: Weight, mut room: f32) -> usize {
        for (i, c) in s.char_indices() {
            room -= self.advance(c, px, w);
            if room < 0.0 {
                return i;
            }
        }
        s.len()
    }

    /// Byte start of the longest suffix fitting `room`, at a UTF-8 boundary.
    pub(crate) fn fitting_suffix(&self, s: &str, px: f32, mut room: f32) -> usize {
        for (i, c) in s.char_indices().rev() {
            room -= self.advance(c, px, Weight::Regular);
            if room < 0.0 {
                return i + c.len_utf8();
            }
        }
        0
    }

    /// The longest start of `s` that fits in `max` pixels, with "…" when it was cut.
    pub fn fit(&self, s: &str, px: f32, w: Weight, max: f32) -> String {
        if self.measure(s, px, w) <= max {
            return s.to_string();
        }
        let ell = self.measure("…", px, w);
        let end = self.fitting_prefix(s, px, w, max - ell);
        s[..end].trim_end().to_string() + "…"
    }

    /// Draws `s` with its baseline at `y`, starting at `x`. Returns the pen position after it.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, pm: &mut Pixmap, s: &str, x: f32, y: f32, px: f32, w: Weight, color: Rgba) -> f32 {
        let mut pen = x;
        for c in s.chars() {
            let Some((face, g)) = self.face_for(w, c) else {
                // W4: a character no face has may be a colour emoji
                if let Some(adv) = self.emoji.draw(pm, c, pen, y, px) {
                    pen += adv;
                }
                continue;
            };
            let font = self.chain(w)[face].clone();
            let scaled = font.as_scaled(PxScale::from(px));
            let adv = scaled.h_advance(g);
            // the glyph at a quarter-pixel horizontal offset: even spacing without a raster per exact position
            let frac = ((pen - pen.floor()) * 4.0).round() as u16 % 4;
            let key = (w, face, g.0, (px * 4.0).round() as u16 * 4 + frac);
            if self.cache.len() > 4096 {
                self.cache.clear();
            }
            let raster = self.cache.entry(key).or_insert_with(|| {
                let glyph = g.with_scale_and_position(PxScale::from(px), ab_glyph::point(f32::from(frac) / 4.0, 0.0));
                let outlined = font.outline_glyph(glyph)?;
                let b = outlined.px_bounds();
                let (rw, rh) = (b.width() as usize, b.height() as usize);
                let mut cov = vec![0u8; rw * rh];
                outlined.draw(|gx, gy, v| {
                    if let Some(p) = cov.get_mut(gy as usize * rw + gx as usize) {
                        *p = (v.clamp(0.0, 1.0) * 255.0) as u8;
                    }
                });
                Some(Raster { left: b.min.x as i32, top: b.min.y as i32, w: rw, h: rh, cov })
            });
            if let Some(r) = raster {
                blend(pm, r, pen.floor() as i32, y.round() as i32, color);
            }
            pen += adv;
        }
        pen
    }
}

/// Coverage `r` in `color` over the premultiplied pixmap, at pen (x, baseline y).
fn blend(pm: &mut Pixmap, r: &Raster, x: i32, y: i32, color: Rgba) {
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let data = pm.data_mut();
    let ca = u32::from(color.3);
    for gy in 0..r.h as i32 {
        let py = y + r.top + gy;
        if py < 0 || py >= ph {
            continue;
        }
        for gx in 0..r.w as i32 {
            let px = x + r.left + gx;
            if px < 0 || px >= pw {
                continue;
            }
            let cov = u32::from(r.cov[(gy as usize) * r.w + gx as usize]);
            if cov == 0 {
                continue;
            }
            let a = cov * ca / 255; // the source's alpha
            let i = ((py * pw + px) * 4) as usize;
            let inv = 255 - a;
            let src = [color.0, color.1, color.2];
            for k in 0..3 {
                data[i + k] = ((u32::from(src[k]) * a + u32::from(data[i + k]) * inv) / 255) as u8;
            }
            data[i + 3] = (a + u32::from(data[i + 3]) * inv / 255) as u8;
        }
    }
}
