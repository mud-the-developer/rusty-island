//! SVG icons through resvg (no text, raster images or svgz): theme icons, `scalable/apps/*.svg`, tray icons.
//! `-symbolic` icons are recoloured to the bar's text colour.

use island_core::Icon;
use island_draw::Pixmap;
use resvg::{tiny_skia::Transform, usvg};
use std::{fs::File, io::Read, path::Path};

/// Larger SVG files are not read.
const MAX_FILE: u64 = 1 << 20;
/// Nor are SVGs rendered bigger (px).
const MAX_PX: u32 = 128;
/// The bar's text colour (the island's `TEXT`), which `-symbolic` icons take.
const SYMBOLIC: [u8; 3] = [255, 255, 255];

/// The SVG file at `path` rendered to fit `max` px (≤ 128), premultiplied; None when it is not a regular file of at
/// most 1 MiB or does not parse. Called by [`super::icons`] for `.svg` paths; cached there.
#[must_use]
pub fn load(path: &Path, max: u32) -> Option<Icon> {
    let m = std::fs::metadata(path).ok()?;
    if !m.is_file() || m.len() > MAX_FILE {
        return None;
    }
    let mut bytes = Vec::with_capacity(m.len() as usize);
    File::open(path).ok()?.take(MAX_FILE + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    let symbolic = path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.ends_with("-symbolic"));
    render(&bytes, max, symbolic)
}

/// `svg` rendered to fit `max` px (at most [`MAX_PX`]), the aspect kept; a symbolic one in [`SYMBOLIC`]. None for
/// svgz, text that is not UTF-8, or an SVG that does not parse or has no size.
fn render(svg: &[u8], max: u32, symbolic: bool) -> Option<Icon> {
    // svgz is not supported: no decompressor is built in
    let text = std::str::from_utf8(svg).ok()?;
    let opt = usvg::Options {
        // never read another file (nor data URLs): an icon is one file
        image_href_resolver: usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _| None), resolve_string: Box::new(|_, _| None) },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(text, &opt).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let max = max.clamp(1, MAX_PX) as f32;
    let scale = max / w.max(h);
    let side = |v: f32| ((v * scale).round() as u32).clamp(1, MAX_PX);
    let mut pm = Pixmap::new(side(w), side(h))?;
    resvg::render(&tree, Transform::from_scale(scale, scale), &mut pm.as_mut());
    let mut rgba = pm.take();
    if symbolic {
        recolour(&mut rgba, SYMBOLIC);
    }
    Some(Icon { w: side(w), h: side(h), rgba: rgba.into() })
}

/// Premultiplied RGBA pixels painted in `rgb`, each keeping its coverage (alpha).
fn recolour(rgba: &mut [u8], rgb: [u8; 3]) {
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        for (c, v) in p[..3].iter_mut().zip(rgb) {
            *c = ((u16::from(v) * a + 127) / 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="8" viewBox="0 0 16 8">
        <rect x="0" y="0" width="8" height="8" fill="#ff0000"/>
        <rect x="8" y="0" width="8" height="8" fill="#0000ff" fill-opacity="0.5"/></svg>"##;

    #[test]
    fn a_small_svg_renders_to_fit_the_size_asked() {
        let icon = render(SQUARE.as_bytes(), 32, false).unwrap();
        assert_eq!((icon.w, icon.h), (32, 16));
        assert_eq!(icon.rgba.len(), 32 * 16 * 4);
        let px = |x: u32, y: u32| &icon.rgba[((y * 32 + x) * 4) as usize..][..4];
        assert_eq!(px(4, 8), [255, 0, 0, 255]);
        let blue = px(28, 8);
        assert_eq!((blue[0], blue[1]), (0, 0));
        assert!((126..=130).contains(&blue[3]) && blue[2] == blue[3], "premultiplied half blue: {blue:?}");
        let big = render(SQUARE.as_bytes(), 4096, false).unwrap();
        assert_eq!((big.w, big.h), (128, 64), "at most 128 px");
    }

    #[test]
    fn symbolic_icons_take_the_text_colour_and_keep_their_shape() {
        let icon = render(SQUARE.as_bytes(), 16, true).unwrap();
        let px = |x: u32| &icon.rgba[(x * 4) as usize..][..4];
        assert_eq!(px(2), [255, 255, 255, 255]);
        let half = px(12);
        assert!(half.iter().all(|&c| c == half[3]) && (126..=130).contains(&half[3]), "half-covered white: {half:?}");
        let mut clear = [0, 0, 0, 0, 10, 20, 30, 40];
        recolour(&mut clear, [200, 100, 0]);
        assert_eq!(clear, [0, 0, 0, 0, 31, 16, 0, 40]);
    }

    #[test]
    fn files_are_bounded_and_svgz_or_junk_refused() {
        let root = std::env::temp_dir().join(format!("ri-svg-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let sym = root.join("audio-volume-high-symbolic.svg");
        std::fs::write(&sym, SQUARE).unwrap();
        let icon = load(&sym, 16).unwrap();
        assert_eq!(&icon.rgba[..4], &[255, 255, 255, 255], "recoloured by its name");
        let big = root.join("big.svg");
        let mut text = SQUARE.replace("</svg>", "");
        text.push_str(&" ".repeat(MAX_FILE as usize));
        text.push_str("</svg>");
        std::fs::write(&big, text).unwrap();
        assert!(load(&big, 16).is_none(), "past 1 MiB");
        assert!(load(Path::new("/dev/zero"), 16).is_none());
        assert!(load(&root, 16).is_none());
        std::fs::remove_dir_all(root).unwrap();
        assert!(render(&[0x1f, 0x8b, 8, 0], 16, false).is_none(), "svgz");
        assert!(render(b"<svg", 16, false).is_none());
        assert!(render(br#"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0"/>"#, 16, false).is_none());
    }
}
