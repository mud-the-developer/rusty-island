//! Pictures for notifications, covers, the dock and the tray: image-data hints, PNG / JPEG / SVG files and
//! icon-theme names, scaled down.

use island_core::Icon;
use island_draw::{IntSize, Pixmap, shrink};
use std::{
    fs::{File, Metadata},
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
    time::UNIX_EPOCH,
};

/// Notification pictures are drawn at most this big (px).
pub const NOTE: u32 = 64;
/// Covers are drawn at most this big (px).
pub const COVER: u32 = 256;
/// Larger pictures are not decoded at all.
const MAX_SIDE: u32 = 4096;
/// Nor are larger files read.
const MAX_FILE: u64 = 16 << 20;
/// Nor are longer names or paths looked up (PATH_MAX).
const MAX_SPEC: usize = 4096;
/// How many pictures the cache keeps.
const CACHED: usize = 32;

/// The icon themes searched, in order: hicolor has the apps' icons, Adwaita the symbolic and status ones.
const THEMES: [&str; 2] = ["hicolor", "Adwaita"];

/// A notification's `image-data` hint, `(iiibiiay)`: width, height, rowstride, has alpha, bits per sample, channels,
/// straight (not premultiplied) RGB or RGBA rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageData {
    pub w: i32,
    pub h: i32,
    pub rowstride: i32,
    pub alpha: bool,
    pub bits: i32,
    pub channels: i32,
    pub data: Vec<u8>,
}

/// The picture of an `image-data` hint, at most `max` px, or None when the hint does not add up (sizes, channels or
/// length). Cached by content, so an app sending the same picture again shares one [`Icon`].
#[must_use]
pub fn from_image_data(d: &ImageData, max: u32) -> Option<Icon> {
    let key = format!("data:{}x{}:{:016x}", d.w, d.h, fnv(&d.data));
    cached(&key, || image_data_rgba(d, max).and_then(|(w, h, px)| icon_of(w, h, px, max)))
}

/// The picture named by `spec`: a path, a `file://` URI or an icon-theme name (PNG or SVG), at most `max` px. Cached.
#[must_use]
pub fn lookup(spec: &str, max: u32) -> Option<Icon> {
    lookup_at(spec, max, true)
}

/// Looks up an icon for a caller that owns its cache and drops it when the view closes.
pub(super) fn lookup_uncached(spec: &str, max: u32) -> Option<Icon> {
    lookup_at(spec, max, false)
}

fn lookup_at(spec: &str, max: u32, cache: bool) -> Option<Icon> {
    let spec = spec.trim();
    if spec.is_empty() || spec.len() > MAX_SPEC {
        return None;
    }
    let path = match file_path(spec) {
        Some(p) => Some(p),
        None if spec.starts_with('/') => Some(PathBuf::from(spec)),
        None if spec.contains('/') => return None,
        None => None,
    };
    match path {
        // a file is known by its path, time and size: one written again is a new picture
        Some(p) if cache => {
            let m = regular(&p)?;
            let mtime = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
            cached(&format!("{max}:{spec}:{mtime}:{}", m.len()), || load(&p, max))
        }
        Some(p) => load(&p, max),
        None if cache => cached(&format!("{max}:{spec}"), || load(&theme(&super::desktop::data_dirs(), spec, max)?, max)),
        None => load(&theme(&super::desktop::data_dirs(), spec, max)?, max),
    }
}

/// The tray's icon `name` at most `max` px, searched in the item's own `IconThemePath` first (the icon right in it,
/// or a theme in it or in its `hicolor`), then like [`lookup`]. Cached.
#[must_use]
pub fn named(name: &str, theme_path: &str, max: u32) -> Option<Icon> {
    let (name, dir) = (name.trim(), theme_path.trim());
    if name.is_empty() || name.contains('/') || name.len() > MAX_SPEC || !dir.starts_with('/') || dir.len() > MAX_SPEC {
        return lookup(name, max);
    }
    let dir = Path::new(dir);
    let own = || {
        ["png", "svg"]
            .iter()
            .map(|ext| dir.join(format!("{name}.{ext}")))
            .find(|p| p.is_file())
            .or_else(|| best([dir.to_path_buf(), dir.join("hicolor")].iter(), name, max))
    };
    cached(&format!("{max}:{}:{name}", dir.display()), || load(&own()?, max)).or_else(|| lookup(name, max))
}

/// A cover from a `file://` URL, at most [`COVER`] px. Not cached here: the MPRIS reader keeps the one it shows.
#[must_use]
pub fn cover(url: &str) -> Option<Icon> {
    load(&file_path(url)?, COVER)
}

/// The path of a `file://` URI (`file:///a%20b.png`, `file://localhost/x.png`).
#[must_use]
pub fn file_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    rest.starts_with('/').then(|| PathBuf::from(percent_decode(rest)))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Icon `name` for `px` in the [`THEMES`] of the data `dirs` (the first theme that has it wins; within it, the data
/// dirs merge): the PNG of exactly `px`, else the nearest larger PNG, else the SVG (`scalable/`, `symbolic/`), else
/// the nearest smaller PNG; then `/usr/share/pixmaps/<name>.png` or `.svg`.
#[must_use]
pub fn theme(dirs: &[PathBuf], name: &str, px: u32) -> Option<PathBuf> {
    THEMES
        .iter()
        .find_map(|t| best(dirs.iter().map(|d| d.join("icons").join(t)).collect::<Vec<_>>().iter(), name, px))
        .or_else(|| ["png", "svg"].iter().map(|ext| Path::new("/usr/share/pixmaps").join(format!("{name}.{ext}"))).find(|p| p.is_file()))
}

/// The best file for `name` at `px` among the theme directories `bases` (each `<base>/<N>x<N>/<context>/<name>.png`
/// or `<base>/{scalable,symbolic}/<context>/<name>.svg`); an earlier base wins a tie.
fn best<'a>(bases: impl Iterator<Item = &'a PathBuf>, name: &str, px: u32) -> Option<PathBuf> {
    let (png, svg) = (format!("{name}.png"), format!("{name}.svg"));
    // the nearest larger (or exact) PNG and the nearest smaller one, by size; the first SVG
    let mut up: Option<(u32, PathBuf)> = None;
    let mut down: Option<(u32, PathBuf)> = None;
    let mut vector: Option<PathBuf> = None;
    for base in bases {
        let Ok(dirs) = std::fs::read_dir(base) else { continue };
        let mut dirs: Vec<(String, PathBuf)> = dirs.flatten().filter_map(|e| Some((e.file_name().into_string().ok()?, e.path()))).collect();
        dirs.sort();
        for (dname, dir) in dirs {
            let size = match dname.as_str() {
                "scalable" | "symbolic" => None,
                d => match d.split_once('x').map(|(w, h)| (w.parse::<u32>(), h.parse::<u32>())) {
                    Some((Ok(w), Ok(h))) if w == h && w > 0 => Some(w),
                    _ => continue,
                },
            };
            let better = match size {
                None => vector.is_none(),
                Some(s) if s >= px => up.as_ref().is_none_or(|(u, _)| s < *u),
                Some(s) => down.as_ref().is_none_or(|(d, _)| s > *d),
            };
            if !better {
                continue;
            }
            let Ok(contexts) = std::fs::read_dir(&dir) else { continue };
            let mut contexts: Vec<PathBuf> = contexts.flatten().map(|e| e.path()).collect();
            contexts.sort();
            let file = if size.is_some() { &png } else { &svg };
            let Some(found) = contexts.into_iter().map(|c| c.join(file)).find(|p| p.is_file()) else { continue };
            match size {
                None => vector = Some(found),
                Some(s) if s >= px => up = Some((s, found)),
                Some(s) => down = Some((s, found)),
            }
        }
    }
    up.map(|u| u.1).or(vector).or(down.map(|d| d.1))
}

/// The file's metadata when it is a regular file of at most [`MAX_FILE`]: never a device, a FIFO or a directory.
fn regular(path: &Path) -> Option<Metadata> {
    let m = std::fs::metadata(path).ok()?;
    (m.is_file() && m.len() <= MAX_FILE).then_some(m)
}

/// A PNG or JPEG file, its size checked from the header before decoding, at most `max` px; an `.svg` file goes to
/// [`super::svgicon`].
fn load(path: &Path, max: u32) -> Option<Icon> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        return super::svgicon::load(path, max);
    }
    regular(path)?;
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(MAX_FILE).read_to_end(&mut bytes).ok()?;
    let pm = decode(&bytes)?;
    let pm = shrink(pm, max);
    Some(Icon { w: pm.width(), h: pm.height(), rgba: pm.data().into() })
}

/// PNG (through tiny-skia, premultiplied) or JPEG (through zune-jpeg, opaque); None for anything else or past
/// [`MAX_SIDE`].
fn decode(bytes: &[u8]) -> Option<Pixmap> {
    match header(bytes)? {
        Kind::Png => Pixmap::decode_png(bytes).ok(),
        Kind::Jpeg => {
            use zune_jpeg::zune_core::{colorspace::ColorSpace, options::DecoderOptions};
            let opts = DecoderOptions::default().set_max_width(MAX_SIDE as usize).set_max_height(MAX_SIDE as usize).jpeg_set_out_colorspace(ColorSpace::RGBA);
            let mut dec = zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(bytes), opts);
            dec.decode_headers().ok()?;
            let info = dec.info()?;
            let (w, h) = (u32::from(info.width), u32::from(info.height));
            if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
                return None;
            }
            let px = dec.decode().ok()?;
            Pixmap::from_vec(px, IntSize::from_wh(w, h)?)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Png,
    Jpeg,
}

/// The file's kind when it is a PNG within [`MAX_SIDE`] (read from IHDR) or a JPEG (its decoder checks the size).
fn header(b: &[u8]) -> Option<Kind> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let dim = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
        let (w, h) = (dim(16)?, dim(20)?);
        (b.get(12..16) == Some(b"IHDR") && (1..=MAX_SIDE).contains(&w) && (1..=MAX_SIDE).contains(&h)).then_some(Kind::Png)
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(Kind::Jpeg)
    } else {
        None
    }
}

/// Premultiplied RGBA of an `image-data` hint: rowstride and channels honoured, lengths checked. A picture far bigger
/// than `max` is sampled down by whole steps on the way (the final scaling is smooth).
fn image_data_rgba(d: &ImageData, max: u32) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h) = (usize::try_from(d.w).ok()?, usize::try_from(d.h).ok()?);
    let (stride, ch) = (usize::try_from(d.rowstride).ok()?, usize::try_from(d.channels).ok()?);
    let alpha = match (ch, d.alpha) {
        (4, _) => true,
        (3, false) => false,
        _ => return None,
    };
    if d.bits != 8 || w == 0 || h == 0 || w > MAX_SIDE as usize || h > MAX_SIDE as usize || stride < w * ch {
        return None;
    }
    // the last row may stop at its last pixel (GdkPixbuf does that)
    if d.data.len() < stride * (h - 1) + w * ch {
        return None;
    }
    let step = (w.max(h) / (4 * max as usize).max(1)).max(1);
    let (ow, oh) = (w.div_ceil(step), h.div_ceil(step));
    let mut out = Vec::with_capacity(ow * oh * 4);
    for y in (0..h).step_by(step) {
        let row = &d.data[y * stride..];
        for x in (0..w).step_by(step) {
            let p = &row[x * ch..x * ch + ch];
            let a = if alpha { p[3] } else { 255 };
            let pre = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
            out.extend_from_slice(&[pre(p[0]), pre(p[1]), pre(p[2]), a]);
        }
    }
    Some((ow as u32, oh as u32, out))
}

/// Premultiplied RGBA `px` of `w` × `h` as an [`Icon`] of at most `max` px.
pub(super) fn icon_of(w: u32, h: u32, px: Vec<u8>, max: u32) -> Option<Icon> {
    let pm = shrink(Pixmap::from_vec(px, IntSize::from_wh(w, h)?)?, max);
    Some(Icon { w: pm.width(), h: pm.height(), rgba: pm.data().into() })
}

/// The picture for `key`, made once: the most recently used [`CACHED`] are kept (misses too, so a missing icon is
/// not searched for again and again).
fn cached(key: &str, make: impl FnOnce() -> Option<Icon>) -> Option<Icon> {
    static CACHE: Mutex<Vec<(String, Option<Icon>)>> = Mutex::new(Vec::new());
    if let Ok(mut c) = CACHE.lock()
        && let Some(i) = c.iter().position(|(k, _)| k == key)
    {
        let hit = c.remove(i);
        let icon = hit.1.clone();
        c.insert(0, hit);
        return icon;
    }
    // made without the lock: decoding may take a while
    let icon = make();
    if let Ok(mut c) = CACHE.lock() {
        c.retain(|(k, _)| k != key);
        c.insert(0, (key.to_string(), icon.clone()));
        c.truncate(CACHED);
    }
    icon
}

/// FNV-1a, enough to tell pictures apart in the cache.
fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &x| (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(w: i32, h: i32, rowstride: i32, channels: i32, data: Vec<u8>) -> ImageData {
        ImageData { w, h, rowstride, alpha: channels == 4, bits: 8, channels, data }
    }

    #[test]
    fn rgba_is_premultiplied_and_rowstride_padding_skipped() {
        // 2×2 RGBA, rows padded to 12 bytes
        let mut px = vec![255, 0, 0, 255, 0, 255, 0, 128, 9, 9, 9, 9];
        px.extend([0, 0, 255, 0, 255, 255, 255, 255, 9, 9, 9, 9]);
        let (w, h, out) = image_data_rgba(&data(2, 2, 12, 4, px), 64).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(out, vec![255, 0, 0, 255, 0, 128, 0, 128, 0, 0, 0, 0, 255, 255, 255, 255]);
    }

    #[test]
    fn rgb_is_opaque_and_the_last_row_may_be_short() {
        // 2×2 RGB, rowstride 8 (2 padding bytes), the last row without its padding
        let px = vec![1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12];
        let (_, _, out) = image_data_rgba(&data(2, 2, 8, 3, px), 64).unwrap();
        assert_eq!(out, vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]);
    }

    #[test]
    fn bad_hints_are_refused() {
        assert!(image_data_rgba(&data(2, 2, 7, 4, vec![0; 16]), 64).is_none(), "rowstride below a row");
        assert!(image_data_rgba(&data(2, 2, 8, 4, vec![0; 15]), 64).is_none(), "too short");
        assert!(image_data_rgba(&data(2, 2, 8, 2, vec![0; 16]), 64).is_none(), "two channels");
        assert!(image_data_rgba(&ImageData { alpha: true, ..data(2, 2, 6, 3, vec![0; 12]) }, 64).is_none(), "alpha with three channels");
        assert!(image_data_rgba(&ImageData { bits: 16, ..data(1, 1, 4, 4, vec![0; 4]) }, 64).is_none());
        assert!(image_data_rgba(&data(0, 1, 4, 4, vec![]), 64).is_none());
        assert!(image_data_rgba(&data(-1, 1, 4, 4, vec![0; 4]), 64).is_none());
        assert!(image_data_rgba(&data(5000, 1, 20_000, 4, vec![0; 20_000]), 64).is_none(), "past the size limit");
    }

    #[test]
    fn big_pictures_end_up_small_and_the_same_one_is_shared() {
        let d = data(600, 300, 2400, 4, [200u8, 30, 40, 255].repeat(600 * 300));
        let a = from_image_data(&d, NOTE).unwrap();
        assert_eq!((a.w, a.h), (64, 32));
        assert_eq!(a.rgba.len(), 64 * 32 * 4);
        let b = from_image_data(&d.clone(), NOTE).unwrap();
        assert_eq!(a, b, "one Icon for one picture");
    }

    #[test]
    fn headers_are_checked_before_decoding() {
        let png = |w: u32, h: u32| {
            let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            b.extend(w.to_be_bytes());
            b.extend(h.to_be_bytes());
            b
        };
        assert_eq!(header(&png(4096, 10)), Some(Kind::Png));
        assert_eq!(header(&png(4097, 10)), None);
        assert_eq!(header(&png(10, 0)), None);
        assert_eq!(header(&[0xff, 0xd8, 0xff, 0xe0]), Some(Kind::Jpeg));
        assert_eq!(header(b"<svg"), None);
    }

    #[test]
    fn png_and_jpeg_files_decode_and_shrink() {
        let root = std::env::temp_dir().join(format!("ri-icons-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut pm = Pixmap::new(300, 150).unwrap();
        pm.fill(island_draw::Color::from_rgba8(10, 200, 30, 255));
        let png = root.join("a b.png");
        pm.save_png(&png).unwrap();
        let icon = cover(&format!("file://{}", root.join("a%20b.png").display())).unwrap();
        assert_eq!((icon.w, icon.h), (256, 128));
        assert_eq!(&icon.rgba[..4], &[10, 200, 30, 255]);
        // a 16×8 grey baseline JPEG
        let jpeg = root.join("c.jpg");
        std::fs::write(&jpeg, tiny_jpeg()).unwrap();
        let icon = load(&jpeg, NOTE).unwrap();
        assert_eq!((icon.w, icon.h), (16, 8));
        assert!(icon.rgba.chunks(4).all(|p| p[3] == 255));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn theme_icons_are_found_by_size_preference_then_pixmaps() {
        let root = std::env::temp_dir().join(format!("ri-theme-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        let put = |d: &Path, rel: &str| {
            let p = d.join("icons").join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        };
        for (d, rel) in [
            (&a, "hicolor/32x32/apps/app.png"),
            (&b, "hicolor/48x48/apps/app.png"),
            (&b, "hicolor/32x32/apps/app.png"),
            (&a, "hicolor/scalable/apps/app.svg"),
            (&b, "hicolor/256x256/apps/app.png"),
            (&b, "hicolor/96x96/apps/app.png"),
            (&a, "hicolor/64x64@2/apps/app.png"),
            (&a, "hicolor/64x64/status/app.png"),
            (&b, "hicolor/64x64/apps/app.png"),
            (&b, "Adwaita/symbolic/status/net-symbolic.svg"),
            (&a, "Adwaita/16x16/status/net-symbolic.png"),
            (&b, "hicolor/16x16/apps/net-symbolic.png"),
        ] {
            put(d, rel);
        }
        let dirs = vec![a.clone(), b.clone()];
        let found = |name: &str, px: u32| theme(&dirs, name, px).map(|p| p.strip_prefix(&root).unwrap().display().to_string());
        assert_eq!(found("app", 64).as_deref(), Some("a/icons/hicolor/64x64/status/app.png"), "exact, in any context, the first data dir first");
        assert_eq!(found("app", 50).as_deref(), Some("a/icons/hicolor/64x64/status/app.png"), "the nearest larger");
        assert_eq!(found("app", 100).as_deref(), Some("b/icons/hicolor/256x256/apps/app.png"));
        assert_eq!(found("app", 300).as_deref(), Some("a/icons/hicolor/scalable/apps/app.svg"), "the SVG before a smaller PNG");
        assert_eq!(found("net-symbolic", 24).as_deref(), Some("b/icons/hicolor/16x16/apps/net-symbolic.png"), "hicolor first");
        assert_eq!(theme(&dirs, "ri-no-such-icon", 64), None);
        std::fs::remove_dir_all(b.join("icons/hicolor")).unwrap();
        assert_eq!(found("net-symbolic", 24).as_deref(), Some("b/icons/Adwaita/symbolic/status/net-symbolic.svg"), "then Adwaita");
        std::fs::remove_dir_all(a.join("icons/hicolor/scalable")).unwrap();
        assert_eq!(found("app", 300).as_deref(), Some("a/icons/hicolor/64x64/status/app.png"), "the nearest smaller last");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tray_icons_are_searched_in_the_items_theme_path_first() {
        let root = std::env::temp_dir().join(format!("ri-tray-theme-{}", std::process::id()));
        let save = |rel: &str, w: u32| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let mut pm = Pixmap::new(w, w).unwrap();
            pm.fill(island_draw::Color::from_rgba8(1, 2, 3, 255));
            pm.save_png(p).unwrap();
        };
        save("flat/ri-flat-icon.png", 5);
        save("themed/hicolor/22x22/apps/ri-themed-icon.png", 22);
        let dir = |d: &str| root.join(d).display().to_string();
        assert_eq!(named("ri-flat-icon", &dir("flat"), 64).map(|i| i.w), Some(5));
        assert_eq!(named("ri-themed-icon", &dir("themed"), 64).map(|i| i.w), Some(22));
        assert_eq!(named("ri-flat-icon", &dir("themed"), 64), None);
        assert_eq!(named("ri-flat-icon", "relative/dir", 64), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_regular_files_of_bounded_size_are_read() {
        assert!(load(Path::new("/dev/zero"), NOTE).is_none(), "a device is never read");
        assert!(lookup("file:///dev/zero", NOTE).is_none());
        assert!(load(&std::env::temp_dir(), NOTE).is_none(), "nor a directory");
        let root = std::env::temp_dir().join(format!("ri-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let fifo = root.join("f.png");
        // opening a FIFO would block for ever: it must not even be opened
        if std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success()) {
            assert!(load(&fifo, NOTE).is_none());
            assert!(lookup(fifo.to_str().unwrap(), NOTE).is_none());
        }
        std::fs::remove_dir_all(root).unwrap();
        assert!(lookup(&format!("/{}", "a".repeat(MAX_SPEC)), NOTE).is_none(), "a path past PATH_MAX");
        assert!(lookup(&"a".repeat(MAX_SPEC + 1), NOTE).is_none(), "a theme name past it");
    }

    #[test]
    fn a_file_written_again_is_a_new_picture() {
        let root = std::env::temp_dir().join(format!("ri-rewrite-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("shot.png");
        let save = |w: u32, c: island_draw::Color| {
            let mut p = Pixmap::new(w, 10).unwrap();
            p.fill(c);
            p.save_png(&path).unwrap();
        };
        save(10, island_draw::Color::from_rgba8(255, 0, 0, 255));
        let a = lookup(path.to_str().unwrap(), NOTE).unwrap();
        assert_eq!(a, lookup(path.to_str().unwrap(), NOTE).unwrap(), "the same file is one Icon");
        save(20, island_draw::Color::from_rgba8(0, 0, 255, 255));
        let b = lookup(&format!("file://{}", path.display()), NOTE).unwrap();
        let c = lookup(path.to_str().unwrap(), NOTE).unwrap();
        assert_eq!(((b.w, b.h), (c.w, c.h)), ((20, 10), (20, 10)));
        assert_ne!(a, c);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn file_uris_are_decoded() {
        assert_eq!(file_path("file:///tmp/a%20b%E2%80%99s.png"), Some(PathBuf::from("/tmp/a b’s.png")));
        assert_eq!(file_path("file://localhost/x.png"), Some(PathBuf::from("/x.png")));
        assert_eq!(file_path("https://x.org/a.png"), None);
        assert_eq!(file_path("file://host/x.png"), None);
    }

    /// A 16×8 grey baseline JPEG (one 4:4:4 grey component), written by hand.
    fn tiny_jpeg() -> Vec<u8> {
        let mut j = vec![0xff, 0xd8];
        // DQT: all ones
        j.extend([0xff, 0xdb, 0, 67, 0]);
        j.extend([1u8; 64]);
        // SOF0: 8 bit, 8 high, 16 wide, one component
        j.extend([0xff, 0xc0, 0, 11, 8, 0, 8, 0, 16, 1, 1, 0x11, 0]);
        // DHT DC 0: one code of length 1 for category 0
        j.extend([0xff, 0xc4, 0, 20, 0x00, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // DHT AC 0: one code of length 1 for EOB
        j.extend([0xff, 0xc4, 0, 20, 0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // SOS, then two blocks of "DC diff 0, EOB": bits 0 0 0 0, padded with ones
        j.extend([0xff, 0xda, 0, 8, 1, 1, 0x00, 0, 63, 0]);
        j.extend([0x0f]);
        j.extend([0xff, 0xd9]);
        j
    }
}
