//! The dock (Linux): a plate of app icons at the bottom centre, a running dot under running apps, the focused app
//! highlighted, and above the hovered icon a tooltip with its name. The surface is taller than the plate to leave
//! room for the tooltip; that room is transparent and outside the input region.

use crate::{
    Fonts, Rect, Rgba, Weight, inside,
    island::{EDGE, TEXT, baseline, fill, rrect, stroke},
};
use island_core::{Icon, dock::DockItem};
use tiny_skia::{FilterQuality, PathBuilder, Pixmap, PixmapPaint, PixmapRef, Transform};

/// The plate: translucent graphite with the island's faint rim.
const PLATE: Rgba = Rgba(28, 28, 31, 205);
/// The tooltip: solid, so its text keeps 7:1 over any window.
const TIP: Rgba = Rgba(28, 28, 31, 255);
/// Behind the focused app's icon, and a softer one under the pointer.
const FOCUS: Rgba = Rgba(255, 255, 255, 44);
const HOVER: Rgba = Rgba(255, 255, 255, 26);

/// Every text colour on the plate it is drawn on (R14).
#[cfg(test)]
pub(crate) const PAIRS: &[(Rgba, Rgba)] = &[(TEXT, TIP)];

// The layout at 100 %.
const PAD: f32 = 8.0;
const GAP: f32 = 8.0;
/// Under the plate, inside the surface (part of the exclusive zone).
const MARGIN: f32 = 6.0;
const RADIUS: f32 = 18.0;
const TIP_H: f32 = 26.0;
const TIP_GAP: f32 = 6.0;
const TIP_PX: f32 = 12.5;
/// The surface is at least this wide, so a tooltip over a short dock is not cut.
const TIP_MAX: f32 = 220.0;
const LIFT: f32 = 2.0;

/// The dock surface's geometry in physical px for a number of items.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DockSize {
    /// The surface (and buffer) size: the plate, the bottom margin under it and the tooltip room above it.
    pub w: u32,
    pub h: u32,
    /// The plate inside the surface: the input region.
    pub plate: Rect,
    /// The exclusive zone: from the surface's bottom edge to the plate's top (plate height + bottom margin).
    pub zone: u32,
}

/// How the dock is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockLayout {
    /// The icons' size in px at 100 % (`[dock] icon_px`).
    pub icon_px: f32,
    /// 1.0 at 100 % display scale (the island's R3 draw scale).
    pub scale: f32,
    /// The hovered item's index: highlighted, with its tooltip.
    pub hover: Option<usize>,
}

/// Where things landed in a dock frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DockDrawn {
    /// Each item's icon cell in physical px with its index into the items.
    pub hits: Vec<(Rect, usize)>,
}

impl DockDrawn {
    /// The item at (x, y), if any.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        self.hits.iter().find(|(r, _)| inside(*r, x, y)).map(|h| h.1)
    }
}

/// `v` logical px at scale `s`, on whole physical pixels (R3).
fn px(v: f32, s: f32) -> f32 {
    (v * s).round()
}

/// The icon's side in physical px: `ceil(icon_px × scale)`, the size the icons are resolved at, so they are drawn
/// 1:1 (the small epsilon keeps 40 × 1.2 at 48).
fn icon_side(icon_px: f32, s: f32) -> f32 {
    (icon_px * s - 0.01).ceil().max(1.0)
}

/// The surface geometry for `n_items` icons of `icon_px` (at 100 %) at `scale`. Pure: the surface resizes when this
/// changes.
#[must_use]
pub fn dock_size(n_items: usize, icon_px: f32, scale: f32) -> DockSize {
    let s = scale.max(0.1);
    let icon = icon_side(icon_px, s);
    let (pad, gap) = (px(PAD, s), px(GAP, s));
    let n = n_items as f32;
    let plate_w = 2.0 * pad + n * icon + (n - 1.0).max(0.0) * gap;
    let plate_h = 2.0 * pad + icon;
    let margin = px(MARGIN, s);
    let tip = px(TIP_H + TIP_GAP, s);
    let w = plate_w.max(px(TIP_MAX, s));
    let h = tip + plate_h + margin;
    DockSize { w: w as u32, h: h as u32, plate: (((w - plate_w) / 2.0).floor(), tip, plate_w, plate_h), zone: (plate_h + margin) as u32 }
}

/// Draws the dock into `pm` (cleared first; sized by [`dock_size`] for `items.len()`).
pub fn draw_dock(pm: &mut Pixmap, fonts: &mut Fonts, items: &[DockItem], layout: &DockLayout) -> DockDrawn {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let s = layout.scale.max(0.1);
    let size = dock_size(items.len(), layout.icon_px, s);
    let (x, y, w, h) = size.plate;
    let sw = s.round().max(1.0);
    if let Some(p) = rrect(x, y, w, h, px(RADIUS, s)) {
        fill(pm, &p, PLATE);
    }
    if let Some(p) = rrect(x + sw / 2.0, y + sw / 2.0, w - sw, h - sw, px(RADIUS, s) - sw / 2.0) {
        stroke(pm, &p, EDGE, sw);
    }
    let icon = icon_side(layout.icon_px, s);
    let (pad, gap) = (px(PAD, s), px(GAP, s));
    let mut drawn = DockDrawn { hits: Vec::with_capacity(items.len()) };
    for (i, item) in items.iter().enumerate() {
        let ix = x + pad + i as f32 * (icon + gap);
        let iy = y + pad;
        // cells meet halfway between icons; the outer ones reach the plate's ends
        let x0 = if i == 0 { x } else { ix - (gap / 2.0).floor() };
        let x1 = if i + 1 == items.len() { x + w } else { ix + icon + (gap / 2.0).ceil() };
        drawn.hits.push(((x0, y, x1 - x0, h), i));
        let hovered = layout.hover == Some(i);
        if item.focused || hovered {
            let r = px(4.0, s);
            if let Some(p) = rrect(ix - r, iy - r, icon + 2.0 * r, icon + 2.0 * r, px(12.0, s)) {
                fill(pm, &p, if item.focused { FOCUS } else { HOVER });
            }
        }
        let lift = if hovered { px(LIFT, s) } else { 0.0 };
        match &item.icon {
            Some(i) => paint_icon(pm, i, ix, iy - lift, icon, 1.0),
            None => chip(pm, fonts, &item.name, ix, iy - lift, icon, letter_color(&item.app_id)),
        }
        if item.running() {
            let r = (1.75 * s).max(1.0);
            if let Some(p) = PathBuilder::from_circle(ix + icon / 2.0, y + h - pad / 2.0, r) {
                fill(pm, &p, TEXT.with_alpha(if item.focused { 1.0 } else { 0.7 }));
            }
        }
    }
    if let Some(i) = layout.hover
        && let Some(item) = items.get(i)
    {
        let cx = x + pad + i as f32 * (icon + gap) + icon / 2.0;
        tooltip(pm, fonts, &item.name, cx, y - px(TIP_GAP, s), s);
    }
    drawn
}

/// The name in a small plate centred on `cx`, its bottom at `bottom`, kept inside the surface.
fn tooltip(pm: &mut Pixmap, fonts: &mut Fonts, name: &str, cx: f32, bottom: f32, s: f32) {
    let surface_w = pm.width() as f32;
    let tpx = TIP_PX * s;
    let side = px(10.0, s);
    let text = fonts.fit(&island_core::text::one_line(&[name]), tpx, Weight::Regular, (surface_w - 2.0 * side).max(0.0));
    let tw = fonts.measure(&text, tpx, Weight::Regular).ceil();
    let (w, h) = (tw + 2.0 * side, px(TIP_H, s));
    let x = (cx - w / 2.0).clamp(0.0, (surface_w - w).max(0.0)).round();
    let y = bottom - h;
    if let Some(p) = rrect(x, y, w, h, px(8.0, s)) {
        fill(pm, &p, TIP);
    }
    let sw = s.round().max(1.0);
    if let Some(p) = rrect(x + sw / 2.0, y + sw / 2.0, w - sw, h - sw, px(8.0, s) - sw / 2.0) {
        stroke(pm, &p, EDGE, sw);
    }
    fonts.draw(pm, &text, x + side, baseline(y + h / 2.0, tpx), tpx, Weight::Regular, TEXT);
}

/// An app's colour for its letter chip, the same for the same app (the island's palette for app squares).
fn letter_color(app: &str) -> Rgba {
    const COLORS: [Rgba; 8] = [
        Rgba(10, 132, 255, 255),
        Rgba(94, 92, 230, 255),
        Rgba(191, 90, 242, 255),
        Rgba(255, 55, 95, 255),
        Rgba(255, 149, 0, 255),
        Rgba(52, 199, 89, 255),
        Rgba(0, 199, 190, 255),
        Rgba(142, 142, 147, 255),
    ];
    let hash = app.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    COLORS[hash as usize % COLORS.len()]
}

/// A picture fitted into the square at (x, y); drawn pixel for pixel when it already has the square's size.
pub(crate) fn paint_icon(pm: &mut Pixmap, icon: &Icon, x: f32, y: f32, side: f32, opacity: f32) {
    let Some(src) = PixmapRef::from_bytes(&icon.rgba, icon.w, icon.h) else { return };
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, opacity, ..PixmapPaint::default() };
    let k = side / icon.w.max(icon.h) as f32;
    let (dx, dy) = ((x + (side - icon.w as f32 * k) / 2.0).round(), (y + (side - icon.h as f32 * k) / 2.0).round());
    if (k - 1.0).abs() < 1e-3 {
        pm.draw_pixmap(dx as i32, dy as i32, src, &PixmapPaint { quality: FilterQuality::Nearest, ..paint }, Transform::identity(), None);
    } else {
        pm.draw_pixmap(0, 0, src, &paint, Transform::from_row(k, 0.0, 0.0, k, dx, dy), None);
    }
}

/// A rounded square in `color` with the first letter of `label` (a bullet when it has none).
pub(crate) fn chip(pm: &mut Pixmap, fonts: &mut Fonts, label: &str, x: f32, y: f32, side: f32, color: Rgba) {
    if let Some(p) = rrect(x, y, side, side, side * 0.27) {
        fill(pm, &p, color);
    }
    let letter: String = label.chars().find(|c| c.is_alphanumeric()).map_or_else(|| "•".into(), |c| c.to_uppercase().collect());
    let lp = side * 0.55;
    let lw = fonts.measure(&letter, lp, Weight::Bold);
    fonts.draw(pm, &letter, (x + (side - lw) / 2.0).round(), baseline(y + side / 2.0, lp), lp, Weight::Bold, TEXT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    fn item(app_id: &str, windows: &[u64], focused: bool, icon: Option<Icon>) -> DockItem {
        DockItem { app_id: app_id.into(), name: app_id.into(), icon, pinned: true, focused, windows: windows.to_vec(), badge: 0 }
    }

    #[test]
    fn the_surface_holds_the_tooltip_room_the_plate_and_the_margin() {
        let d = dock_size(4, 40.0, 1.25);
        // 4 icons of 50 px, 10 px pads and gaps
        assert_eq!(d.plate.2, 20.0 + 4.0 * 50.0 + 3.0 * 10.0);
        assert_eq!(d.plate.3, 70.0);
        assert_eq!(d.zone, 70 + 8, "plate + margin (6 × 1.25 rounded)");
        assert_eq!(d.h as f32, d.plate.1 + d.plate.3 + 8.0);
        assert_eq!(d.plate.1, 40.0, "the tooltip room above: (26 + 6) × 1.25");
        assert_eq!(d.w, 275, "at least the widest tooltip");
        assert_eq!(d.plate.0, ((275.0 - 250.0) / 2.0f32).floor());
        let big = dock_size(9, 40.0, 1.0);
        assert_eq!((big.w as f32, big.plate.0), (big.plate.2, 0.0), "wider than a tooltip: the plate fills it");
        assert_eq!(dock_size(1, 40.0, 1.2).plate.3, 48.0 + 2.0 * 10.0, "40 × 1.2 is 48, not 49");
        let none = dock_size(0, 40.0, 1.0);
        assert!(none.plate.2 > 0.0 && none.zone > 0);
    }

    #[test]
    fn cells_cover_the_plate_and_find_their_items() {
        let items = [item("kitty", &[1], true, None), item("firefox", &[], false, None), item("thunar", &[3], false, None)];
        let mut pm = Pixmap::new(dock_size(3, 40.0, 1.25).w, dock_size(3, 40.0, 1.25).h).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let size = dock_size(3, 40.0, 1.25);
        let d = draw_dock(&mut pm, &mut fonts, &items, &DockLayout { icon_px: 40.0, scale: 1.25, hover: Some(1) });
        assert_eq!(d.hits.len(), 3);
        let (px, py, pw, ph) = size.plate;
        assert_eq!(d.hits[0].0.0, px);
        let last = d.hits[2].0;
        assert_eq!(last.0 + last.2, px + pw);
        for pair in d.hits.windows(2) {
            assert_eq!(pair[0].0.0 + pair[0].0.2, pair[1].0.0, "cells meet");
        }
        assert_eq!(d.at(px + pw / 2.0, py + ph / 2.0), Some(1));
        assert_eq!(d.at(px + pw / 2.0, py - 5.0), None, "the tooltip room is not a cell");
        // the running dot under kitty, none under firefox
        let dot_y = (py + ph - 5.0) as u32;
        let icon_cx = |i: usize| (px + 10.0 + i as f32 * 60.0 + 25.0) as u32;
        assert!(pm.pixel(icon_cx(0), dot_y).unwrap().alpha() > 230);
        let under_firefox = pm.pixel(icon_cx(1), dot_y).unwrap();
        assert!(under_firefox.alpha() < 230, "only the plate under a pinned app that is not running");
        // the hovered item's tooltip sits above the plate
        assert!((0..py as u32).any(|y| pm.pixel(icon_cx(1), y).unwrap().alpha() == 255), "the tooltip plate");
    }

    #[test]
    fn icons_draw_one_to_one_at_their_size() {
        let icon = testkit::sample_icon(50);
        let items = [item("kitty", &[1], false, Some(icon))];
        let size = dock_size(1, 40.0, 1.25);
        let mut pm = Pixmap::new(size.w, size.h).unwrap();
        draw_dock(&mut pm, &mut Fonts::new(&[], &[]), &items, &DockLayout { icon_px: 40.0, scale: 1.25, hover: None });
        let (ix, iy) = ((size.plate.0 + 10.0) as u32, (size.plate.1 + 10.0) as u32);
        // the sample's top-left pixel lands exactly on the icon's corner
        assert_eq!(pm.pixel(ix, iy + 25).unwrap(), testkit::sample_icon_pixel(0, 25));
    }

    #[test]
    fn preview() {
        let Some(mut fonts) = testkit::system_fonts() else { return };
        let s = 1.25;
        let items = [
            item("kitty", &[4, 2], true, Some(testkit::sample_icon(50))),
            item("firefox", &[], false, None),
            item("org.xfce.thunar", &[7], false, None),
            DockItem { pinned: false, name: "mpv Media Player".into(), ..item("mpv", &[9], false, None) },
        ];
        let size = dock_size(items.len(), 40.0, s);
        let mut pm = Pixmap::new(size.w, size.h).unwrap();
        draw_dock(&mut pm, &mut fonts, &items, &DockLayout { icon_px: 40.0, scale: s, hover: Some(3) });
        testkit::shot("dock-1.25.png", &pm);
        let size = dock_size(items.len(), 40.0, 1.0);
        let mut pm = Pixmap::new(size.w, size.h).unwrap();
        draw_dock(&mut pm, &mut fonts, &items, &DockLayout { icon_px: 40.0, scale: 1.0, hover: Some(1) });
        testkit::shot("dock-1.0.png", &pm);
    }
}
