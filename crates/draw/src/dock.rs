//! The dock (Linux): a plate of app icons at the bottom centre, a running dot under running apps, the focused app
//! highlighted, unread badges, and above the hovered icon a tooltip with its name. Under the pointer the icons grow
//! like macOS's (up to [`MAGNIFY`] at the cursor, standing on the plate's baseline) and the plate widens with them;
//! a dragged icon lifts off the plate while the others make room. The surface is wider and taller than the plate at
//! rest to leave room for the magnified icons and the tooltip; that room is transparent and outside the input region
//! unless the icons fill it.
//! A fixed button before the app cells opens the drawer; it participates in the layout, not reordering.

use crate::{
    Fonts, Rect, Rgba, Weight, inside,
    island::{EDGE, TEXT, baseline, fill, rrect, stroke},
};
use island_core::{
    Icon,
    dock::{DockItem, MAGNIFY, REACH, magnify},
    i18n::{self, Lang},
};
use tiny_skia::{FilterQuality, PathBuilder, Pixmap, PixmapPaint, PixmapRef, Transform};

/// The plate: translucent graphite with the island's faint rim.
const PLATE: Rgba = Rgba(28, 28, 31, 205);
/// The tooltip: solid, so its text keeps 7:1 over any window.
const TIP: Rgba = Rgba(28, 28, 31, 255);
/// Behind the focused app's icon, and a softer one under the pointer (or behind the app whose menu is open).
const FOCUS: Rgba = Rgba(255, 255, 255, 44);
const HOVER: Rgba = Rgba(255, 255, 255, 26);
/// The unread badge: a red pill, deep enough for its white count at 7:1, with a dark ring to lift it off the icon.
const BADGE: Rgba = Rgba(176, 22, 26, 255);
const BADGE_RING: Rgba = Rgba(0, 0, 0, 52);
/// A dragged icon's shadow, one layer of its soft edge.
const SHADOW: Rgba = Rgba(0, 0, 0, 22);

/// Every text colour on the plate it is drawn on (R14).
#[cfg(test)]
pub(crate) const PAIRS: &[(Rgba, Rgba)] = &[(TEXT, TIP), (TEXT, BADGE)];

// The layout at 100 %.
const PAD: f32 = 8.0;
const GAP: f32 = 8.0;
const SEPARATOR: f32 = 8.0;
/// Under the plate, inside the surface (part of the exclusive zone).
const MARGIN: f32 = 6.0;
const RADIUS: f32 = 18.0;
const TIP_H: f32 = 26.0;
const TIP_GAP: f32 = 6.0;
const TIP_PX: f32 = 12.5;
/// The surface is at least this wide, so a tooltip over a short dock is not cut.
const TIP_MAX: f32 = 220.0;
/// A dragged icon: how far it lifts off its resting place, and how much it grows.
const DRAG_LIFT: f32 = 10.0;
const DRAG_GROW: f32 = 1.12;
/// The badge's height as a share of its icon's side.
const BADGE_H: f32 = 0.4;

/// The dock surface's geometry in physical px for a number of items.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DockSize {
    /// The surface (and buffer) size: the plate at rest with room on both sides for it to widen, the bottom margin
    /// under it, and above it the room for the magnified icons and the tooltip.
    pub w: u32,
    pub h: u32,
    /// The plate at rest inside the surface: the input region while the dock is not magnified.
    pub plate: Rect,
    /// The exclusive zone: from the surface's bottom edge to the plate's top (plate height + bottom margin).
    pub zone: u32,
}

/// An icon being dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockDrag {
    /// The dragged item: drawn lifted under the pointer instead of in its slot.
    pub from: usize,
    /// The pointer's x on the surface (px).
    pub x: f32,
}

/// How the dock is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockLayout<'a> {
    /// The icons' size in px at 100 % (`[dock] icon_px`).
    pub icon_px: f32,
    /// 1.0 at 100 % display scale (the island's R3 draw scale).
    pub scale: f32,
    /// The hovered tile: its tooltip.
    pub hover: Option<DockHit>,
    /// The pointer's x on the surface (px) the magnification centres on: while hovered, and while it settles after.
    pub cursor: Option<f32>,
    /// How far the magnification is in: 0 at rest, 1 fully up (eased by the caller).
    pub magnify: f32,
    /// Each item's sideways shift in icon pitches (the others making room for a dragged icon); missing ones are 0.
    pub shift: &'a [f32],
    pub drag: Option<DockDrag>,
    /// The item whose menu is open: highlighted, without its tooltip.
    pub menu: Option<usize>,
    pub drawer_open: bool,
    pub lang: Lang,
}

impl DockLayout<'_> {
    /// The dock at rest: nothing hovered, magnified, dragged or open.
    #[must_use]
    pub fn rest(icon_px: f32, scale: f32) -> Self {
        Self { icon_px, scale, hover: None, cursor: None, magnify: 0.0, shift: &[], drag: None, menu: None, drawer_open: false, lang: Lang::En }
    }
}

/// App cells are indexed for reorder and menus; the fixed drawer button is not an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockHit {
    App(usize),
    Drawer,
}

/// Where things landed in a dock frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DockDrawn {
    /// Each tile's cell in physical px: from the top of its icon (or the plate's, whichever is higher) to the
    /// plate's bottom; the outer cells reach the plate's ends, with a gap at the separator.
    pub hits: Vec<(Rect, DockHit)>,
    /// The plate and the icons standing above it, as drawn: the input region (the plate when at rest).
    pub input: Rect,
}

impl DockDrawn {
    /// The item at (x, y), if any.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<DockHit> {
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

/// The resting metrics: icon side, pad, gap.
fn metrics(icon_px: f32, s: f32) -> (f32, f32, f32) {
    (icon_side(icon_px, s), px(PAD, s), px(GAP, s))
}

/// The surface geometry for `n_items` icons of `icon_px` (at 100 %) at `scale`. Pure: the surface resizes when this
/// changes.
#[must_use]
pub fn dock_size(n_items: usize, icon_px: f32, scale: f32) -> DockSize {
    let s = scale.max(0.1);
    let (icon, pad, gap) = metrics(icon_px, s);
    let n = (n_items + 1) as f32;
    let plate_w = 2.0 * pad + n * icon + (n - 1.0) * gap + separator(n_items, s);
    let plate_h = 2.0 * pad + icon;
    let margin = px(MARGIN, s);
    // the plate widens by at most this, all on one side when the cursor is at an end
    let grow = ((MAGNIFY - 1.0) * REACH.min(n) * (icon + gap)).ceil();
    // the magnified icons stand on the resting icons' baseline and reach above the plate
    let above = ((MAGNIFY - 1.0) * icon - pad).max(0.0).ceil();
    let tip = px(TIP_H + TIP_GAP, s);
    let w = (plate_w + 2.0 * grow).max(px(TIP_MAX, s));
    let h = tip + above + plate_h + margin;
    DockSize { w: w as u32, h: h as u32, plate: (((w - plate_w) / 2.0).floor(), tip + above, plate_w, plate_h), zone: (plate_h + margin) as u32 }
}

fn separator(n_apps: usize, s: f32) -> f32 {
    if n_apps == 0 { 0.0 } else { px(SEPARATOR, s) }
}

/// The resting icon square of item `i` of `n_items` (physical px): where the dock's menu is anchored.
#[must_use]
pub fn dock_icon(n_items: usize, icon_px: f32, scale: f32, i: usize) -> Rect {
    let s = scale.max(0.1);
    let (icon, pad, gap) = metrics(icon_px, s);
    let (x, y, _, _) = dock_size(n_items, icon_px, s).plate;
    (x + pad + (i + 1) as f32 * (icon + gap) + separator(n_items, s), y + pad, icon, icon)
}

/// The nearest app slot at rest (physical px). The drawer and everything left of the first app map to slot 0.
#[must_use]
pub fn dock_slot(n_items: usize, icon_px: f32, scale: f32, x: f32) -> Option<usize> {
    let last = n_items.checked_sub(1)?;
    let (left, _, icon, _) = dock_icon(n_items, icon_px, scale, 0);
    let pitch = icon + px(GAP, scale.max(0.1));
    let slot = ((x - (left + icon / 2.0)) / pitch).round();
    Some(slot.clamp(0.0, last as f32) as usize)
}

/// One icon as laid out: its centre x and its magnification.
#[derive(Debug, Clone, Copy)]
struct Cell {
    cx: f32,
    k: f32,
}

/// Icon centres and the plate's ends for `layout`. There is a fixed spacer after the first (drawer) cell.
/// Under magnification the cells gain width out from the pointer, without moving it within the cell it is on.
fn cells(n_apps: usize, size: &DockSize, layout: &DockLayout) -> (Vec<Cell>, f32, f32) {
    let s = layout.scale.max(0.1);
    let (icon, pad, gap) = metrics(layout.icon_px, s);
    let pitch = icon + gap;
    let n = n_apps + 1;
    let spacer = separator(n_apps, s);
    let (x, _, w, _) = size.plate;
    let c0 = x + pad + icon / 2.0;
    let shift = |i: usize| {
        if i == 0 { 0.0 } else { layout.shift.get(i - 1).copied().unwrap_or(0.0) * pitch }
    };
    let centres = (0..n).map(|i| c0 + i as f32 * pitch + if i == 0 { 0.0 } else { spacer });
    let a = layout.magnify.clamp(0.0, 1.0);
    let cursor = layout.cursor.filter(|c| c.is_finite() && a > 0.0);
    let Some(cursor) = cursor else {
        return (centres.enumerate().map(|(i, cx)| Cell { cx: cx + shift(i), k: 1.0 }).collect(), x, x + w);
    };
    let lo = c0 - pitch / 2.0;
    let apps_start = lo + pitch + spacer;
    let cur = cursor.clamp(lo, lo + n as f32 * pitch + spacer);
    let centres: Vec<f32> = centres.collect();
    let k: Vec<f32> = magnify(&centres, Some(cur), pitch).into_iter().map(|m| 1.0 + a * (m - 1.0)).collect();
    let at = if n_apps == 0 || cur < apps_start { 0 } else { (1 + ((cur - apps_start) / pitch) as usize).min(n_apps) };
    let cell_start = centres[at] - pitch / 2.0;
    let anchor = cur.clamp(cell_start, cell_start + pitch);
    // the left edges of the cells, out from the one under the cursor
    let mut left = vec![0.0; n];
    left[at] = anchor - (anchor - cell_start) * k[at];
    for i in at + 1..n {
        left[i] = left[i - 1] + pitch * k[i - 1] + if i == 1 { spacer } else { 0.0 };
    }
    for i in (0..at).rev() {
        left[i] = left[i + 1] - pitch * k[i] - if i == 0 { spacer } else { 0.0 };
    }
    let edge = pad - gap / 2.0;
    let (x0, x1) = (left[0] - edge, left[n - 1] + pitch * k[n - 1] + edge);
    let cells = (0..n).map(|i| Cell { cx: left[i] + pitch * k[i] / 2.0 + shift(i), k: k[i] }).collect();
    (cells, x0, x1)
}

/// Draws the dock into `pm` (cleared first; sized by [`dock_size`] for `items.len()`).
pub fn draw_dock(pm: &mut Pixmap, fonts: &mut Fonts, items: &[DockItem], layout: &DockLayout) -> DockDrawn {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let s = layout.scale.max(0.1);
    let size = dock_size(items.len(), layout.icon_px, s);
    let (_, y, _, h) = size.plate;
    let (icon, pad, gap) = metrics(layout.icon_px, s);
    let pitch = icon + gap;
    let (cells, x0, x1) = cells(items.len(), &size, layout);
    let w = x1 - x0;
    let sw = s.round().max(1.0);
    if let Some(p) = rrect(x0, y, w, h, px(RADIUS, s)) {
        fill(pm, &p, PLATE);
    }
    if let Some(p) = rrect(x0 + sw / 2.0, y + sw / 2.0, w - sw, h - sw, px(RADIUS, s) - sw / 2.0) {
        stroke(pm, &p, EDGE, sw);
    }
    // the icons stand on the resting icons' baseline
    let base = y + pad + icon;
    let dragged = layout.drag.map(|d| d.from);
    let mut drawn = DockDrawn { hits: Vec::with_capacity(cells.len()), input: size.plate };
    let (drawer, apps) = cells.split_first().unwrap();
    let side = icon * drawer.k;
    let iy = base - side;
    let drawer_right = drawer.cx + pitch * drawer.k / 2.0;
    let x = if apps.is_empty() { x1 } else { drawer_right.floor() };
    drawn.hits.push(((x0, iy.min(y), x - x0, y + h - iy.min(y)), DockHit::Drawer));
    let mut top = y.min(iy);
    if !apps.is_empty()
        && let Some(p) = rrect(drawer_right + (separator(items.len(), s) - sw) / 2.0, y + pad, sw, icon, sw / 2.0)
    {
        fill(pm, &p, EDGE);
    }
    let hot = layout.hover == Some(DockHit::Drawer);
    if layout.drawer_open || hot {
        let r = px(4.0, s) * drawer.k;
        if let Some(p) = rrect(drawer.cx - side / 2.0 - r, iy - r, side + 2.0 * r, side + 2.0 * r, px(12.0, s) * drawer.k) {
            fill(pm, &p, if layout.drawer_open { FOCUS } else { HOVER });
        }
    }
    for row in -1..=1 {
        for col in -1..=1 {
            if let Some(p) = PathBuilder::from_circle(drawer.cx + col as f32 * side * 0.2, iy + side * (0.5 + row as f32 * 0.2), side * 0.052) {
                fill(pm, &p, TEXT);
            }
        }
    }
    for (i, (item, c)) in items.iter().zip(apps).enumerate() {
        let side = icon * c.k;
        let (ix, iy) = (c.cx - side / 2.0, base - side);
        top = top.min(iy);
        let half = pitch * c.k / 2.0;
        let cx0 = (c.cx - half).floor();
        let edge = if i + 1 == items.len() { pad - gap / 2.0 } else { 0.0 };
        let cx1 = (c.cx + half + edge).floor();
        drawn.hits.push(((cx0, iy.min(y), cx1 - cx0, y + h - iy.min(y)), DockHit::App(i)));
        if dragged == Some(i) {
            continue;
        }
        // the tile behind the focused app (or the one whose menu is open) belongs to the plate: it fades as the icon
        // grows out of it, and the running dot still tells the focused app
        let tile = if item.focused { FOCUS } else { HOVER };
        let fade = 1.0 - ((c.k - 1.0) / (MAGNIFY - 1.0)).clamp(0.0, 1.0);
        if (item.focused || layout.menu == Some(i)) && fade > 0.0 {
            let r = px(4.0, s) * c.k;
            if let Some(p) = rrect(ix - r, iy - r, side + 2.0 * r, side + 2.0 * r, px(12.0, s) * c.k) {
                fill(pm, &p, tile.with_alpha(fade));
            }
        }
        draw_icon(pm, fonts, item, ix, iy, side, 1.0);
        if item.running() {
            let r = (1.75 * s).max(1.0);
            if let Some(p) = PathBuilder::from_circle(c.cx, y + h - pad / 2.0, r) {
                fill(pm, &p, TEXT.with_alpha(if item.focused { 1.0 } else { 0.7 }));
            }
        }
    }
    drawn.input = (x0.floor(), top.floor(), x1.ceil() - x0.floor(), y + h - top.floor());
    for (i, (item, c)) in items.iter().zip(apps).enumerate() {
        if item.badge > 0 && dragged != Some(i) {
            let side = icon * c.k;
            badge(pm, fonts, item.badge, c.cx + side / 2.0, base - side, side);
        }
    }
    if let Some(d) = layout.drag
        && let Some(item) = items.get(d.from)
    {
        let side = (icon * DRAG_GROW).round();
        let c0 = size.plate.0 + pad + pitch + separator(items.len(), s) + icon / 2.0;
        let cx = d.x.clamp(c0, c0 + items.len().saturating_sub(1) as f32 * pitch);
        let (gx, gy) = (cx - side / 2.0, base - side - px(DRAG_LIFT, s));
        lifted_shadow(pm, gx, gy, side, s);
        draw_icon(pm, fonts, item, gx, gy, side, 0.96);
    }
    if layout.drag.is_none() && layout.menu.is_none() {
        match layout.hover {
            Some(DockHit::Drawer) => tooltip(pm, fonts, i18n::t(layout.lang, i18n::Key::Apps), drawer.cx, iy - px(TIP_GAP, s), s),
            Some(DockHit::App(i)) if let (Some(item), Some(c)) = (items.get(i), apps.get(i)) => {
                tooltip(pm, fonts, &item.name, c.cx, base - icon * c.k - px(TIP_GAP, s), s);
            }
            _ => {}
        }
    }
    drawn
}

/// An item's icon, or its letter chip, in the square at (x, y).
fn draw_icon(pm: &mut Pixmap, fonts: &mut Fonts, item: &DockItem, x: f32, y: f32, side: f32, opacity: f32) {
    match &item.icon {
        Some(i) => paint_icon(pm, i, x, y, side, opacity),
        None => chip(pm, fonts, &item.name, x, y, side, letter_color(&item.app_id).with_alpha(opacity)),
    }
}

/// The unread count `n` (99+ above 99) in a red pill over the top right corner of the icon whose top right is
/// (right, top) and whose side is `side`.
fn badge(pm: &mut Pixmap, fonts: &mut Fonts, n: u32, right: f32, top: f32, side: f32) {
    let text = if n > 99 { "99+".to_string() } else { n.to_string() };
    let h = (side * BADGE_H).round().max(8.0);
    let tpx = h * 0.66;
    let tw = fonts.measure(&text, tpx, Weight::Bold);
    let w = (tw + h * 0.62).max(h).round();
    let (x, y) = ((right + h * 0.3 - w).round(), (top - h * 0.3).round());
    let ring = (h / 14.0).max(1.0);
    if let Some(p) = rrect(x - ring, y - ring, w + 2.0 * ring, h + 2.0 * ring, h / 2.0 + ring) {
        fill(pm, &p, BADGE_RING);
    }
    if let Some(p) = rrect(x, y, w, h, h / 2.0) {
        fill(pm, &p, BADGE);
    }
    fonts.draw(pm, &text, x + (w - tw) / 2.0, baseline(y + h / 2.0, tpx), tpx, Weight::Bold, TEXT);
}

/// A soft shadow under a lifted icon: a few widening translucent layers, offset down.
fn lifted_shadow(pm: &mut Pixmap, x: f32, y: f32, side: f32, s: f32) {
    let drop = px(4.0, s);
    for k in 1..=4 {
        let e = k as f32 * px(1.5, s);
        if let Some(p) = rrect(x - e, y + drop - e, side + 2.0 * e, side + 2.0 * e, side * 0.24 + e) {
            fill(pm, &p, SHADOW);
        }
    }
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
pub(crate) fn letter_color(app: &str) -> Rgba {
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

    fn hovered(at: f32, hover: Option<usize>) -> DockLayout<'static> {
        DockLayout { hover: hover.map(DockHit::App), cursor: Some(at), magnify: 1.0, ..DockLayout::rest(40.0, 1.25) }
    }

    #[test]
    fn the_surface_holds_the_room_to_magnify_the_tooltip_the_plate_and_the_margin() {
        let d = dock_size(4, 40.0, 1.25);
        // Five icons of 50 px (including the drawer), 10 px pads and gaps, and another 10 px for the separator.
        assert_eq!(d.plate.2, 20.0 + 5.0 * 50.0 + 4.0 * 10.0 + 10.0);
        assert_eq!(d.plate.3, 70.0);
        assert_eq!(d.zone, 70 + 8, "plate + margin (6 × 1.25 rounded)");
        assert_eq!(d.h as f32, d.plate.1 + d.plate.3 + 8.0);
        assert_eq!(d.plate.1, 40.0 + 15.0, "the tooltip room, (26 + 6) × 1.25, over a 1.5× icon's rise above the pad");
        assert_eq!(d.w, 320 + 2 * 90, "room on both sides for the plate to widen by 1.5 pitches");
        assert_eq!(d.plate.0, 90.0);
        assert_eq!(dock_size(1, 40.0, 1.0).w, 220, "at least the widest tooltip");
        assert_eq!(dock_size(1, 40.0, 1.2).plate.3, 48.0 + 2.0 * 10.0, "40 × 1.2 is 48, not 49");
        let none = dock_size(0, 40.0, 1.0);
        assert!(none.plate.2 > 0.0 && none.zone > 0);
        assert_eq!(dock_icon(4, 40.0, 1.25, 2), (90.0 + 10.0 + 180.0 + 10.0, 55.0 + 10.0, 50.0, 50.0));
        let c = |i: f32| 90.0 + 10.0 + 25.0 + 70.0 + i * 60.0;
        assert_eq!((dock_slot(4, 40.0, 1.25, c(1.0) + 29.0), dock_slot(4, 40.0, 1.25, c(1.0) + 31.0)), (Some(1), Some(2)));
        assert_eq!((dock_slot(4, 40.0, 1.25, -500.0), dock_slot(4, 40.0, 1.25, 1e6)), (Some(0), Some(3)));
    }

    #[test]
    fn cells_cover_the_plate_and_find_their_items() {
        let items = [item("kitty", &[1], true, None), item("firefox", &[], false, None), item("thunar", &[3], false, None)];
        let size = dock_size(3, 40.0, 1.25);
        let mut pm = Pixmap::new(size.w, size.h).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let d = draw_dock(&mut pm, &mut fonts, &items, &DockLayout { hover: Some(DockHit::App(1)), ..DockLayout::rest(40.0, 1.25) });
        assert_eq!(d.hits.len(), 4);
        assert_eq!(d.input, size.plate, "at rest the plate takes the input");
        let (px, py, pw, ph) = size.plate;
        assert_eq!(d.hits[0].0.0, px);
        let last = d.hits[3].0;
        assert_eq!(last.0 + last.2, px + pw);
        for pair in d.hits[1..].windows(2) {
            assert_eq!(pair[0].0.0 + pair[0].0.2, pair[1].0.0, "app cells meet");
        }
        let mid_y = py + ph / 2.0;
        let drawer = d.hits[0].0;
        let drawer_cx = px + 10.0 + 25.0;
        assert_eq!(d.at(drawer_cx, mid_y), Some(DockHit::Drawer));
        assert_eq!(dock_slot(items.len(), 40.0, 1.25, drawer_cx), Some(0));
        assert_eq!(dock_slot(items.len(), 40.0, 1.25, px - 1.0), Some(0));
        assert_eq!(d.at(drawer.0 + drawer.2 + 5.0, mid_y), None, "separator is not a tile");
        let icon_cx = |i| {
            let icon = dock_icon(items.len(), 40.0, 1.25, i);
            icon.0 + icon.2 / 2.0
        };
        for i in 0..items.len() {
            assert!(d.hits[i + 1].0.0 > drawer.0 + drawer.2);
            assert_eq!(d.at(icon_cx(i), mid_y), Some(DockHit::App(i)));
        }
        assert_eq!(d.at(px + pw / 2.0, py - 5.0), None, "the room above is not a cell");
        // the running dot under kitty, none under firefox
        let dot_y = (py + ph - 5.0) as u32;
        assert!(pm.pixel(icon_cx(0) as u32, dot_y).unwrap().alpha() > 230);
        let under_firefox = pm.pixel(icon_cx(1) as u32, dot_y).unwrap();
        assert!(under_firefox.alpha() < 230, "only the plate under a pinned app that is not running");
        // the hovered item's tooltip sits above the plate
        assert!((0..py as u32).any(|y| pm.pixel(icon_cx(1) as u32, y).unwrap().alpha() == 255), "the tooltip plate");
    }

    #[test]
    fn the_empty_dock_still_paints_and_hits_the_drawer_but_has_no_app_target() {
        let size = dock_size(0, 40.0, 1.0);
        let (x, y, w, h) = size.plate;
        let mut pm = Pixmap::new(size.w, size.h).unwrap();
        let cx = x + w / 2.0;
        let layout = DockLayout { hover: Some(DockHit::Drawer), cursor: Some(cx), magnify: 1.0, ..DockLayout::rest(40.0, 1.0) };
        let d = draw_dock(&mut pm, &mut Fonts::new(&[], &[]), &[], &layout);
        assert_eq!(d.at(cx, y + h / 2.0), Some(DockHit::Drawer));
        assert_eq!(d.at(cx, y - 5.0), Some(DockHit::Drawer), "the button magnifies even when alone");
        assert_eq!(d.hits.len(), 1);
        assert_eq!(dock_slot(0, 40.0, 1.0, cx), None);
        let glyph_y = (y + 48.0 - 30.0) as u32;
        assert_eq!(pm.pixel(cx as u32, glyph_y).unwrap().alpha(), 255);
    }

    #[test]
    fn icons_draw_one_to_one_at_their_size() {
        let icon = testkit::sample_icon(50);
        let items = [item("kitty", &[1], false, Some(icon))];
        let size = dock_size(1, 40.0, 1.25);
        let mut pm = Pixmap::new(size.w, size.h).unwrap();
        draw_dock(&mut pm, &mut Fonts::new(&[], &[]), &items, &DockLayout::rest(40.0, 1.25));
        let (ix, iy, _, _) = dock_icon(1, 40.0, 1.25, 0);
        // the sample's top-left pixel lands exactly on the icon's corner
        assert_eq!(pm.pixel(ix as u32, iy as u32 + 25).unwrap(), testkit::sample_icon_pixel(0, 25));
    }

    #[test]
    fn magnified_icons_grow_from_the_baseline_and_spread_from_the_cursor() {
        let items: Vec<DockItem> = (0..7).map(|i| item(&format!("app{i}"), &[i], false, None)).collect();
        let size = dock_size(7, 40.0, 1.25);
        let mut pm = Pixmap::new(size.w, size.h).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let (px, py, pw, ph) = size.plate;
        let rest = draw_dock(&mut pm, &mut fonts, &items, &DockLayout::rest(40.0, 1.25));
        let (ix, _, side, _) = dock_icon(items.len(), 40.0, 1.25, 3);
        let centre = ix + side / 2.0;
        let d = draw_dock(&mut pm, &mut fonts, &items, &hovered(centre, Some(3)));
        let cell = |d: &DockDrawn, i: usize| d.hits[i + 1].0;
        // the hovered icon is 1.5× (75 px) tall, its bottom on the resting icons' baseline
        assert_eq!(cell(&d, 3).1, py + 10.0 + 50.0 - 75.0);
        assert!((cell(&d, 3).2 - 90.0).abs() <= 1.0, "its cell is 1.5 pitches wide: {:?}", cell(&d, 3));
        let mid = |r: Rect| r.0 + r.2 / 2.0;
        assert!((mid(cell(&d, 3)) - centre).abs() <= 1.0, "the cursor's icon stays under it");
        assert!(mid(cell(&d, 4)) - mid(cell(&d, 3)) > 60.0 && mid(cell(&d, 3)) - mid(cell(&d, 2)) > 60.0, "neighbours move out");
        assert_eq!(cell(&d, 0).2, cell(&rest, 0).2, "three away: unchanged size");
        // the plate widens by 1.5 pitches, evenly at the middle, and stays in the surface
        assert!((d.input.2 - (pw + 90.0)).abs() <= 2.0, "{:?}", d.input);
        assert!((px - d.input.0 - 45.0).abs() <= 1.0);
        assert!((d.input.0 + d.input.2 - (px + pw) - 45.0).abs() <= 1.0);
        assert_eq!(d.input.1 + d.input.3, py + ph, "down to the plate's bottom");
        assert_eq!(d.input.1, cell(&d, 3).1, "up to the tallest icon");
        assert_eq!(d.at(centre, py + 1.0), Some(DockHit::App(3)));
        assert_eq!(d.at(centre, py - 10.0), Some(DockHit::App(3)), "the magnified icon above the plate takes the pointer");
        // at the dock's end the plate widens on the other side only, inside the surface
        let end = draw_dock(&mut pm, &mut fonts, &items, &hovered(px + pw - 1.0, Some(6)));
        assert!((end.input.0 + end.input.2 - (px + pw)).abs() <= 1.0, "the right end stays");
        assert!(end.input.0 >= 0.0 && end.input.0 + end.input.2 <= size.w as f32);
        assert!(end.input.1 >= 0.0);
        // halfway in, everything is between rest and full
        let half = draw_dock(&mut pm, &mut fonts, &items, &DockLayout { magnify: 0.5, ..hovered(centre, Some(3)) });
        assert!(cell(&half, 3).1 < cell(&rest, 3).1.min(py) && cell(&half, 3).1 > cell(&d, 3).1);
    }

    #[test]
    fn badges_sit_on_the_icons_corner_and_a_dragged_icon_leaves_its_slot() {
        let mut items: Vec<DockItem> = (0..3).map(|i| item(&format!("app{i}"), &[i], false, None)).collect();
        items[1].badge = 3;
        let size = dock_size(3, 40.0, 1.25);
        let mut pm = Pixmap::new(size.w, size.h).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let rest = draw_dock(&mut pm, &mut fonts, &items, &DockLayout::rest(40.0, 1.25));
        let icon = dock_icon(3, 40.0, 1.25, 1);
        let red = |pm: &Pixmap, x: f32, y: f32| {
            let p = pm.pixel(x as u32, y as u32).unwrap();
            p.red() > 150 && p.green() < 60 && p.alpha() == 255
        };
        assert!(red(&pm, icon.0 + icon.2 - 4.0, icon.1 + 4.0), "the pill over the top right corner");
        assert!(!red(&pm, icon.0 + 4.0, icon.1 + icon.3 - 4.0));
        // dragging app1 to the end: its slot is empty, the ghost is lifted under the pointer
        let shift = [0.0, 0.0, -1.0];
        let x = dock_icon(3, 40.0, 1.25, 2).0 + 25.0;
        let layout = DockLayout { shift: &shift, drag: Some(DockDrag { from: 1, x }), ..DockLayout::rest(40.0, 1.25) };
        let d = draw_dock(&mut pm, &mut fonts, &items, &layout);
        assert_eq!(d.hits.len(), 4);
        let ghost_bottom = icon.1 + icon.3 - 10.0 * 1.25 - 2.0;
        assert!(pm.pixel(x as u32, ghost_bottom as u32).unwrap().alpha() > 200, "the ghost");
        assert!(pm.pixel((icon.0 + 25.0) as u32, (icon.1 + 25.0) as u32).unwrap().alpha() > 200, "app2 slid into app1's place");
        let three = dock_icon(3, 40.0, 1.25, 2);
        let under = pm.pixel((three.0 + 25.0) as u32, (three.1 + three.3 - 2.0) as u32).unwrap();
        assert!(under.alpha() < 240, "the drop slot is open: only the plate there");

        // Drag app1 to the drawer: app0 slides right, the drawer and separator stay put, and the ghost clamps to app0.
        let shift = [1.0, 0.0, 0.0];
        let drawer_x = size.plate.0 + 35.0;
        let layout = DockLayout { shift: &shift, drag: Some(DockDrag { from: 1, x: drawer_x }), ..DockLayout::rest(40.0, 1.25) };
        let left = draw_dock(&mut pm, &mut fonts, &items, &layout);
        assert_eq!(left.hits[0], rest.hits[0]);
        assert_eq!(left.hits[1], (rest.hits[2].0, DockHit::App(0)));
        let first = dock_icon(3, 40.0, 1.25, 0);
        assert!(pm.pixel((first.0 + 25.0) as u32, ghost_bottom as u32).unwrap().alpha() > 240, "the ghost clamps to the first app");
        assert_eq!(pm.pixel(drawer_x as u32, size.plate.1 as u32 + 35).unwrap().alpha(), 255, "the drawer glyph remains visible");
    }

    fn preview_items() -> Vec<DockItem> {
        vec![
            DockItem { badge: 2, ..item("kitty", &[4, 2], true, Some(testkit::sample_icon(50))) },
            item("firefox", &[], false, None),
            DockItem { badge: 128, ..item("org.telegram.desktop", &[7], false, None) },
            item("org.xfce.thunar", &[7], false, None),
            item("code", &[8], false, None),
            DockItem { badge: 7, ..item("thunderbird", &[], false, None) },
            DockItem { pinned: false, name: "mpv Media Player".into(), ..item("mpv", &[9], false, None) },
        ]
    }

    #[test]
    fn preview() {
        let Some(mut fonts) = testkit::system_fonts() else { return };
        let items = preview_items();
        for (s, name) in [(1.25, "dock-1.25.png"), (1.0, "dock-1.0.png")] {
            let size = dock_size(items.len(), 40.0, s);
            let mut pm = Pixmap::new(size.w, size.h).unwrap();
            draw_dock(&mut pm, &mut fonts, &items, &DockLayout { hover: Some(DockHit::App(1)), ..DockLayout::rest(40.0, s) });
            testkit::shot(name, &pm);
        }
        let s = 1.25;
        let size = dock_size(items.len(), 40.0, s);
        let mut pm = Pixmap::new(size.w, size.h).unwrap();
        let mid = dock_icon(items.len(), 40.0, s, 3);
        draw_dock(
            &mut pm,
            &mut fonts,
            &items,
            &DockLayout { hover: Some(DockHit::App(3)), cursor: Some(mid.0 + 18.0), magnify: 1.0, ..DockLayout::rest(40.0, s) },
        );
        testkit::shot("dock-magnified-1.25.png", &pm);
        let end = dock_icon(items.len(), 40.0, s, 0);
        draw_dock(
            &mut pm,
            &mut fonts,
            &items,
            &DockLayout { hover: Some(DockHit::App(0)), cursor: Some(end.0 + 5.0), magnify: 1.0, ..DockLayout::rest(40.0, s) },
        );
        testkit::shot("dock-magnified-end-1.25.png", &pm);
        let shift = [0.0, 0.0, -1.0, -1.0, 0.0, 0.0, 0.0];
        let x = dock_icon(items.len(), 40.0, s, 3).0 + 30.0;
        draw_dock(&mut pm, &mut fonts, &items, &DockLayout { shift: &shift, drag: Some(DockDrag { from: 1, x }), ..DockLayout::rest(40.0, s) });
        testkit::shot("dock-drag-1.25.png", &pm);
        // the menu as the dock opens it (Korean) above the plate, at rest
        let menu = island_core::dock::menu(&items[0], island_core::i18n::Lang::Ko);
        let (mw, mh) = crate::menu_size(&fonts, &menu, s);
        let mut m = Pixmap::new(mw, mh).unwrap();
        crate::draw_menu(&mut m, &mut fonts, &menu, &crate::MenuLayout { scale: s, hover: Some(2) });
        draw_dock(&mut pm, &mut fonts, &items, &DockLayout { menu: Some(0), ..DockLayout::rest(40.0, s) });
        let mut both = Pixmap::new(size.w.max(mw), size.h + mh).unwrap();
        let ax = (dock_icon(items.len(), 40.0, s, 0).0 + 25.0 - mw as f32 / 2.0).max(0.0) as i32;
        both.draw_pixmap(ax, 0, m.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        both.draw_pixmap(0, mh as i32 - size.plate.1 as i32 + (6.0 * s) as i32, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        testkit::shot("dock-menu-1.25.png", &both);
    }
}
