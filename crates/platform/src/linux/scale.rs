//! Fractional scale: the logical surface size, the buffer size and the pointer mapping for a canvas drawn at a
//! physical scale, so 125 % stays crisp.
//!
//! The compositor shows a surface of `logical` px at `scale` physical px each and expects a buffer of
//! `round(logical × scale)` px (wp-fractional-scale-v1); any other buffer size gets resampled and blurs. So the
//! surface is the canvas divided by the scale, rounded up, and the buffer is that times the scale, rounded: never
//! smaller than the canvas, which sits in its top-left corner with the rest cleared.

/// A scale in 120ths, as wp-fractional-scale-v1 sends it (150 = 125 %). The integer fallback passes 120 × its
/// buffer scale, which makes the buffer an exact multiple of the surface.
pub type Scale120 = u32;

/// Where a canvas goes at one scale.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Map {
    /// The surface's size in logical px: the layer surface's size and the viewport's destination.
    pub logical: (u32, u32),
    /// The buffer's size in physical px.
    pub buffer: (u32, u32),
}

impl Map {
    /// The buffer for a surface of `logical` px at `scale120`, a size the compositor chose (the bar's width).
    #[must_use]
    pub fn from_logical(logical: (u32, u32), scale120: Scale120) -> Self {
        let s = u64::from(scale120.max(1));
        let buffer = |l: u32| ((u64::from(l) * s + 60) / 120) as u32;
        Self { logical, buffer: (buffer(logical.0), buffer(logical.1)) }
    }

    /// The surface and buffer for a canvas of `canvas` physical px at `scale120`.
    #[must_use]
    pub fn new(canvas: (u32, u32), scale120: Scale120) -> Self {
        let s = u64::from(scale120.max(1));
        let logical = |px: u32| (u64::from(px) * 120).div_ceil(s) as u32;
        Self::from_logical((logical(canvas.0), logical(canvas.1)), scale120)
    }

    /// A point on the surface (logical px, as the pointer reports it) in buffer px, where the canvas draws.
    #[must_use]
    pub fn to_buffer(&self, x: f64, y: f64) -> (f32, f32) {
        let (kx, ky) = self.ratio();
        ((x * kx) as f32, (y * ky) as f32)
    }

    /// A point in buffer px on the surface (logical px).
    #[must_use]
    pub fn to_logical(&self, x: f32, y: f32) -> (f64, f64) {
        let (kx, ky) = self.ratio();
        (f64::from(x) / kx, f64::from(y) / ky)
    }

    /// A rectangle in buffer px (x, y, w, h) as whole logical px that cover it: for the input region.
    #[must_use]
    pub fn region(&self, (x, y, w, h): (f32, f32, f32, f32)) -> (i32, i32, i32, i32) {
        let (x0, y0) = self.to_logical(x, y);
        let (x1, y1) = self.to_logical(x + w, y + h);
        let (x0, y0) = (x0.floor() as i32, y0.floor() as i32);
        (x0, y0, x1.ceil() as i32 - x0, y1.ceil() as i32 - y0)
    }

    fn ratio(&self) -> (f64, f64) {
        let k = |b: u32, l: u32| if l == 0 { 1.0 } else { f64::from(b) / f64::from(l) };
        (k(self.buffer.0, self.logical.0), k(self.buffer.1, self.logical.1))
    }
}

/// Copies a premultiplied RGBA canvas `cw` px wide into the top-left of an ARGB8888 buffer (BGRA in memory) `bw` px
/// wide, and clears the rest of the buffer.
pub fn blit(dst: &mut [u8], bw: usize, src: &[u8], cw: usize) {
    let rows = src.len() / (cw * 4).max(1);
    let (body, below) = dst.split_at_mut((rows * bw * 4).min(dst.len()));
    for (drow, srow) in body.chunks_exact_mut(bw * 4).zip(src.chunks_exact(cw * 4)) {
        let (pixels, pad) = drow.split_at_mut(cw * 4);
        for (d, s) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(srow.as_chunks::<4>().0) {
            *d = [s[2], s[1], s[0], s[3]];
        }
        pad.fill(0);
    }
    below.fill(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    // the canvas Island makes at each scale: (460 + 2 shoulders) × scale + 4 by 88 × scale + 4
    const CASES: [(Scale120, (u32, u32)); 4] = [(120, (482, 92)), (150, (602, 114)), (180, (721, 136)), (240, (960, 180))];

    #[test]
    fn the_buffer_is_the_surface_times_the_scale_and_holds_the_canvas() {
        for (s, canvas) in CASES {
            let m = Map::new(canvas, s);
            let f = f64::from(s) / 120.0;
            for (c, l, b) in [(canvas.0, m.logical.0, m.buffer.0), (canvas.1, m.logical.1, m.buffer.1)] {
                assert_eq!(f64::from(b), (f64::from(l) * f).round(), "the protocol's buffer size at {s}");
                assert!(b >= c, "the canvas fits at {s}: {c} in {b}");
                assert!(f64::from(l - 1) * f < f64::from(c), "no logical px more than needed at {s}");
            }
        }
        assert_eq!(Map::new((602, 114), 150), Map { logical: (482, 92), buffer: (603, 115) });
        assert_eq!(Map::new((482, 92), 120), Map { logical: (482, 92), buffer: (482, 92) });
    }

    #[test]
    fn the_integer_fallback_gives_whole_multiples() {
        let m = Map::new((975, 181), 240);
        assert_eq!(m, Map { logical: (488, 91), buffer: (976, 182) });
    }

    #[test]
    fn a_compositor_sized_surface_gets_the_protocol_buffer() {
        // the bar on a 1920 px panel at 125 %: 1536 logical px wide, 28 tall
        assert_eq!(Map::from_logical((1536, 28), 150), Map { logical: (1536, 28), buffer: (1920, 35) });
        assert_eq!(Map::from_logical((1537, 28), 150).buffer, (1921, 35), "rounded, as the protocol says");
        assert_eq!(Map::from_logical((800, 28), 240).buffer, (1600, 56));
    }

    #[test]
    fn pointer_points_go_there_and_back() {
        for (s, canvas) in CASES {
            let m = Map::new(canvas, s);
            for (x, y) in [(0.0, 0.0), (10.5, 3.25), (f64::from(m.logical.0) - 0.5, f64::from(m.logical.1) - 0.5)] {
                let (bx, by) = m.to_buffer(x, y);
                let (lx, ly) = m.to_logical(bx, by);
                assert!((lx - x).abs() < 1e-3 && (ly - y).abs() < 1e-3, "{s}: ({x}, {y}) came back as ({lx}, {ly})");
            }
            let (bx, _) = m.to_buffer(f64::from(m.logical.0), 0.0);
            assert!((bx - m.buffer.0 as f32).abs() < 1e-3, "{s}: the right edge is the buffer's");
        }
    }

    #[test]
    fn the_input_region_covers_the_pill() {
        for (s, canvas) in CASES {
            let m = Map::new(canvas, s);
            let pill = (101.3, 0.0, 237.6, 35.2);
            let (x, y, w, h) = m.region(pill);
            let (x0, y0) = m.to_buffer(f64::from(x), f64::from(y));
            let (x1, y1) = m.to_buffer(f64::from(x + w), f64::from(y + h));
            assert!(x0 <= pill.0 && y0 <= pill.1 && x1 >= pill.0 + pill.2 && y1 >= pill.1 + pill.3, "{s}: {:?}", (x, y, w, h));
            let f = s as f32 / 120.0;
            assert!(x1 - x0 < pill.2 + 2.0 * f + 0.01, "{s}: at most a logical px more on each side");
        }
    }

    #[test]
    fn blit_swaps_red_and_blue_and_clears_the_padding() {
        let src = [1, 2, 3, 4, 5, 6, 7, 8];
        let mut dst = [9u8; 3 * 4 * 2];
        blit(&mut dst, 3, &src, 2);
        assert_eq!(dst, [3, 2, 1, 4, 7, 6, 5, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
}
