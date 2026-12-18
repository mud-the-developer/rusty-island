//! Text with swash. Font files are memory-mapped (shared, file-backed pages: a 4 MB CJK font costs almost no
//! private memory), glyph outlines are read on demand, and rasterized glyphs are cached by size.
//! Each weight is a chain of fonts: a Latin UI face first, then a CJK face for Hangul and other scripts.

use crate::Rgba;
use std::{collections::HashMap, path::PathBuf};
use swash::{
    CacheKey, FontRef, GlyphId,
    proxy::{CharmapProxy, MetricsProxy},
    scale::{Render, ScaleContext, Source, image::Image},
    zeno::{Format, Vector},
};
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

struct Face {
    data: memmap2::Mmap,
    offset: u32,
    key: CacheKey,
    cmap: CharmapProxy,
    metrics: MetricsProxy,
    height: f32,
}

impl Face {
    // Reuse the collection offset and cache identity from the initial lookup.
    fn font(&self) -> FontRef<'_> {
        FontRef { data: &self.data, offset: self.offset, key: self.key }
    }

    fn advance(&self, g: GlyphId, px: f32) -> f32 {
        let metrics = self.metrics.materialize_glyph_metrics(&self.font(), &[]);
        metrics.advance_width(g) * (px / self.height)
    }

    fn render(&self, context: &mut ScaleContext, g: GlyphId, px: f32, frac: u8) -> Option<Image> {
        // Zero requests unscaled outlines from swash, not invisible text.
        let ppem = px * f32::from(self.metrics.units_per_em()) / self.height;
        if !ppem.is_finite() || ppem <= 0.0 {
            return None;
        }
        let mut scaler = context.builder(self.font()).size(ppem).hint(false).build();
        let offset = Vector::new(f32::from(frac) / 4.0, 0.0);
        Render::new(&[Source::Outline]).format(Format::Alpha).offset(offset).render(&mut scaler, g)
    }
}

struct Faces {
    regular: Vec<Face>,
    bold: Vec<Face>,
}

impl Faces {
    fn chain(&self, w: Weight) -> &[Face] {
        if w == Weight::Bold && !self.bold.is_empty() { &self.bold } else { &self.regular }
    }
}

pub struct Fonts {
    faces: Faces,
    context: ScaleContext,
    cache: HashMap<(CacheKey, GlyphId, u32, u8), Option<Image>>,
}

fn load(specs: &[FontSpec]) -> Vec<Face> {
    specs
        .iter()
        .filter_map(|s| {
            let file = std::fs::File::open(&s.path).ok()?;
            // SAFETY: the system font files are not rewritten while mapped.
            let data = unsafe { memmap2::Mmap::map(&file) }.ok()?;
            let font = FontRef::from_index(&data, s.index as usize)?;
            let metrics = MetricsProxy::from_font(&font);
            let m = metrics.materialize_metrics(&font, &[]);
            // Our px is ascender minus descender; swash reports descent as a positive distance.
            let height = m.ascent + m.descent;
            if height <= 0.0 || m.units_per_em == 0 {
                return None;
            }
            Some(Face { offset: font.offset, key: font.key, cmap: font.charmap().proxy(), metrics, height, data })
        })
        .collect()
}

impl Fonts {
    /// The regular and bold chains. Missing files are skipped; text in a script no font has is left out.
    #[must_use]
    pub fn new(regular: &[FontSpec], bold: &[FontSpec]) -> Self {
        let faces = Faces { regular: load(regular), bold: load(bold) };
        Self { faces, context: ScaleContext::new(), cache: HashMap::new() }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.faces.regular.is_empty()
    }

    /// The first font of the chain that has `c`.
    fn face_for(chain: &[Face], c: char) -> Option<(&Face, GlyphId)> {
        chain.iter().find_map(|face| {
            let g = face.cmap.materialize(&face.font()).map(c);
            (g != 0).then_some((face, g))
        })
    }

    /// Width of `s` in pixels.
    pub fn measure(&self, s: &str, px: f32, w: Weight) -> f32 {
        if !px.is_finite() || px <= 0.0 {
            return 0.0;
        }
        self.advances(s, px, w).map(|a| a.1).sum()
    }

    fn advances(&self, s: &str, px: f32, w: Weight) -> impl Iterator<Item = (char, f32)> {
        let chain = self.faces.chain(w);
        s.chars().map(move |c| {
            let adv = Self::face_for(chain, c).map_or(0.0, |(face, g)| face.advance(g, px));
            (c, adv)
        })
    }

    /// The longest start of `s` that fits in `max` pixels, with "…" when it was cut.
    pub fn fit(&self, s: &str, px: f32, w: Weight, max: f32) -> String {
        if self.measure(s, px, w) <= max {
            return s.to_string();
        }
        let ell = self.measure("…", px, w);
        let mut used = 0.0;
        let mut out = String::new();
        for (c, a) in self.advances(s, px, w) {
            if used + a + ell > max {
                break;
            }
            used += a;
            out.push(c);
        }
        out.trim_end().to_string() + "…"
    }

    /// Draws `s` with its baseline at `y`, starting at `x`. Returns the pen position after it.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, pm: &mut Pixmap, s: &str, x: f32, y: f32, px: f32, w: Weight, color: Rgba) -> f32 {
        if !px.is_finite() || px <= 0.0 {
            return x;
        }
        let chain = self.faces.chain(w);
        let mut pen = x;
        for c in s.chars() {
            let Some((face, g)) = Self::face_for(chain, c) else { continue };
            let frac = ((pen - pen.floor()) * 4.0).round() as u8 % 4;
            let key = (face.key, g, px.to_bits(), frac);
            if self.cache.len() >= 4096 {
                self.cache.clear();
            }
            let raster = self.cache.entry(key).or_insert_with(|| face.render(&mut self.context, g, px, frac));
            if let Some(r) = raster {
                blend(pm, r, pen.floor() as i32, y.round() as i32, color);
            }
            pen += face.advance(g, px);
        }
        pen
    }
}

/// Coverage `r` in `color` over the premultiplied pixmap, at pen (x, baseline y).
fn blend(pm: &mut Pixmap, r: &Image, x: i32, y: i32, color: Rgba) {
    let b = r.placement;
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let data = pm.data_mut();
    let ca = u32::from(color.3);
    for gy in 0..b.height as i32 {
        let py = y - b.top + gy;
        if py < 0 || py >= ph {
            continue;
        }
        for gx in 0..b.width as i32 {
            let px = x + b.left + gx;
            if px < 0 || px >= pw {
                continue;
            }
            let cov = u32::from(r.data[gy as usize * b.width as usize + gx as usize]);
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
