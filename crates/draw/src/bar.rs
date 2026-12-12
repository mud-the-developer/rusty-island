//! The top bar (Linux): a graphite strip across the output. Left: workspace buttons and the focused app's name.
//! Centre: empty, for the notch. Right: tray, UE status, 한/EN, volume, cellular, Wi-Fi, battery, clock. Status icons are vector
//! paths, not font glyphs.

use crate::{
    Fonts, Rect, Rgba, Weight,
    dock::{chip, paint_icon},
    inside,
    island::{FAINT, GREEN, ORANGE, TEXT, baseline, fill, rrect, stroke},
};
use island_core::{
    bar::{BarHit, BarState, Battery, CellBar, Ime, Net, TrayItem, Ue, Volume, clock_text},
    i18n::Lang,
};
use tiny_skia::{FillRule, LineCap, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

/// The strip: graphite, a shade above the notch's black so the notch still reads as cut into it.
pub(crate) const BAR: Rgba = Rgba(18, 18, 20, 255);
/// Secondary text (percentages, the signal): bright enough for 7:1 on the strip, where the island's `DIM` is not.
pub(crate) const SUB: Rgba = Rgba(200, 200, 206, 255);
/// A workspace button, and the letter chip of a tray item without an icon.
const PILL: Rgba = Rgba(46, 46, 50, 255);
/// The active workspace: a light pill with dark text.
const PILL_ON: Rgba = Rgba(236, 236, 240, 255);
const PILL_ON_TEXT: Rgba = BAR;
/// A battery about to run out.
const RED: Rgba = Rgba(255, 69, 58, 255);

/// Every text colour on the plate it is drawn on (R14: each pair is at least 7:1).
#[cfg(test)]
pub(crate) const PAIRS: &[(Rgba, Rgba)] = &[(TEXT, BAR), (SUB, BAR), (PILL_ON_TEXT, PILL_ON), (SUB, PILL), (TEXT, PILL)];

// The layout at 100 %.
const EDGE_PAD: f32 = 8.0;
const TEXT_PX: f32 = 12.5;
const PILL_PX: f32 = 11.0;
const PILL_H: f32 = 18.0;
const PILL_MIN: f32 = 22.0;
/// Room on each side of a workspace pill (its cell abuts the next one's).
const PILL_PAD: f32 = 2.0;
/// Room on each side of a status item: 12 px between two of them.
const ITEM_PAD: f32 = 6.0;
const TRAY_PAD: f32 = 4.0;
const TRAY_ICON: f32 = 16.0;
const ICON_W: f32 = 18.0;
/// Between an icon and its text.
const ICON_GAP: f32 = 4.0;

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
    pm.fill(BAR.skia());
    let w = pm.width() as f32;
    let s = layout.scale.max(0.1);
    let gap = layout.center_gap_px.clamp(0.0, w);
    let gap_l = ((w - gap) / 2.0).floor();
    let gap_r = ((w + gap) / 2.0).ceil();
    let mut drawn = BarDrawn::default();
    left(pm, fonts, state, s, gap_l, &mut drawn);
    right(pm, fonts, state, layout.lang, s, gap_r, &mut drawn);
    drawn
}

/// `v` logical px at scale `s`, on whole physical pixels (R3: edges stay crisp at 125 %).
fn px(v: f32, s: f32) -> f32 {
    (v * s).round()
}

/// The workspace pills from the left edge, then the focused app's name, all before `end`.
fn left(pm: &mut Pixmap, fonts: &mut Fonts, st: &BarState, s: f32, end: f32, drawn: &mut BarDrawn) {
    let h = pm.height() as f32;
    let (pill_h, pad, tpx) = (px(PILL_H, s), px(PILL_PAD, s), PILL_PX * s);
    let pill_y = ((h - pill_h) / 2.0).round();
    let mut x = px(EDGE_PAD, s) - pad;
    for ws in &st.workspaces {
        let label = fonts.fit(&ws.label, tpx, Weight::Bold, 96.0 * s);
        let tw = fonts.measure(&label, tpx, Weight::Bold);
        let pw = (tw + 12.0 * s).max(PILL_MIN * s).round();
        let cell = pw + 2.0 * pad;
        if x + cell > end {
            break;
        }
        let (bg, fg) = if ws.active { (PILL_ON, PILL_ON_TEXT) } else { (PILL, SUB) };
        if let Some(p) = rrect(x + pad, pill_y, pw, pill_h, pill_h / 2.0) {
            fill(pm, &p, bg);
        }
        fonts.draw(pm, &label, (x + pad + (pw - tw) / 2.0).round(), baseline(h / 2.0, tpx), tpx, Weight::Bold, fg);
        drawn.hits.push(((x, 0.0, cell, h), BarHit::Workspace(ws.id)));
        x += cell;
    }
    let tpx = TEXT_PX * s;
    let x = x + pad + if st.workspaces.is_empty() { 0.0 } else { px(8.0, s) };
    let room = end - px(8.0, s) - x;
    if st.app.trim().is_empty() || room < 2.0 * tpx {
        return;
    }
    let app = island_core::text::one_line(&[&st.app]);
    let text = fonts.fit(&app, tpx, Weight::Bold, room);
    if fonts.measure(&text, tpx, Weight::Bold) <= room {
        fonts.draw(pm, &text, x, baseline(h / 2.0, tpx), tpx, Weight::Bold, TEXT);
    }
}

/// One item of the right group.
enum Item<'a> {
    Clock(String),
    Battery(Battery, String),
    Net(&'a Net),
    Cell(CellBar),
    Volume(Volume, String),
    Ime(&'static str),
    Ue(&'a Ue, Option<String>),
    Tray(&'a TrayItem),
    /// W2: the control-center glyph (`open`: the panel is open).
    Control(bool),
    /// W2: the do-not-disturb bell.
    Dnd,
}

impl Item<'_> {
    fn hit(&self) -> Option<BarHit> {
        match self {
            Item::Volume(..) => Some(BarHit::Volume),
            Item::Ime(_) => Some(BarHit::Ime),
            Item::Cell(_) => Some(BarHit::Cell),
            Item::Ue(..) => Some(BarHit::Ue),
            Item::Tray(t) => Some(BarHit::Tray(t.key.clone())),
            Item::Control(_) => Some(BarHit::ControlCenter),
            Item::Dnd => Some(BarHit::Dnd),
            Item::Clock(_) | Item::Battery(..) | Item::Net(_) => Some(BarHit::Status),
        }
    }

    fn pad(&self, s: f32) -> f32 {
        px(if matches!(self, Item::Tray(_)) { TRAY_PAD } else { ITEM_PAD }, s)
    }

    /// The content's width (without the cell's padding).
    fn width(&self, fonts: &Fonts, s: f32) -> f32 {
        let text = |t: &str| fonts.measure(t, TEXT_PX * s, Weight::Regular);
        let w = match self {
            Item::Clock(t) => text(t),
            Item::Battery(_, t) => text(t) + px(ICON_GAP + 1.0, s) + px(BATTERY_W, s) + px(2.5, s),
            Item::Net(_) => px(ICON_W, s),
            Item::Cell(c) => px(ICON_W, s) + px(ICON_GAP, s) + text(c.label),
            Item::Volume(_, t) => px(ICON_W, s) + px(ICON_GAP, s) + text(t),
            Item::Ime(t) => ime_box(fonts, t, s),
            Item::Ue(_, t) => px(16.0, s) + t.as_deref().map_or(0.0, |t| px(ICON_GAP, s) + text(t)),
            Item::Tray(_) => px(TRAY_ICON, s),
            Item::Control(_) => crate::control::bar_glyph_width(s),
            Item::Dnd => crate::control::bell_width(s),
        };
        w.ceil()
    }

    fn draw(&self, pm: &mut Pixmap, fonts: &mut Fonts, x: f32, s: f32) {
        let h = pm.height() as f32;
        let cy = h / 2.0;
        let tpx = TEXT_PX * s;
        let mut text = |pm: &mut Pixmap, t: &str, x: f32, c: Rgba| fonts.draw(pm, t, x, baseline(cy, tpx), tpx, Weight::Regular, c);
        match self {
            Item::Clock(t) => {
                text(pm, t, x, TEXT);
            }
            Item::Battery(b, t) => {
                let tx = text(pm, t, x, SUB);
                battery(pm, b, (tx + px(ICON_GAP + 1.0, s)).round(), s);
            }
            Item::Net(n) => wifi(pm, n, x, cy, s),
            Item::Cell(c) => {
                cell_bars(pm, c, x, cy, s);
                text(pm, c.label, x + px(ICON_W, s) + px(ICON_GAP, s), SUB);
            }
            Item::Volume(v, t) => {
                speaker(pm, v, x, cy, s);
                text(pm, t, x + px(ICON_GAP + ICON_W, s), SUB);
            }
            Item::Ime(t) => {
                let bw = ime_box(fonts, t, s);
                let bh = px(17.0, s);
                let by = ((h - bh) / 2.0).round();
                let sw = s.round().max(1.0);
                if let Some(p) = rrect(x + sw / 2.0, by + sw / 2.0, bw - sw, bh - sw, px(4.0, s)) {
                    stroke(pm, &p, TEXT.with_alpha(0.7), sw);
                }
                let ipx = PILL_PX * s;
                let tw = fonts.measure(t, ipx, Weight::Bold);
                fonts.draw(pm, t, (x + (bw - tw) / 2.0).round(), baseline(cy, ipx), ipx, Weight::Bold, TEXT);
            }
            Item::Ue(ue, t) => {
                let c = match ue.core_ok {
                    Some(true) => GREEN,
                    Some(false) => ORANGE,
                    None => TEXT,
                };
                antenna(pm, x + px(8.0, s), cy, s, c);
                if let Some(t) = t {
                    text(pm, t, x + px(16.0 + ICON_GAP, s), SUB);
                }
            }
            Item::Tray(t) => {
                let side = px(TRAY_ICON, s);
                let y = ((h - side) / 2.0).round();
                match &t.icon {
                    Some(i) => paint_icon(pm, i, x, y, side, 1.0),
                    None => chip(pm, fonts, &t.title, x, y, side, PILL),
                }
            }
            Item::Control(open) => crate::control::draw_bar_glyph(pm, x, cy, s, *open),
            Item::Dnd => crate::control::draw_bell(pm, x, cy, s),
        }
    }
}

/// The 한/EN box's width.
fn ime_box(fonts: &Fonts, t: &str, s: f32) -> f32 {
    (fonts.measure(t, PILL_PX * s, Weight::Bold) + 10.0 * s).max(24.0 * s).round()
}

/// The right group, laid out from the right edge leftwards; items that would reach into the gap (ending at `start`)
/// are left out, the tray's first.
fn right(pm: &mut Pixmap, fonts: &mut Fonts, st: &BarState, lang: Lang, s: f32, start: f32, drawn: &mut BarDrawn) {
    let h = pm.height() as f32;
    let mut items: Vec<Item> = Vec::with_capacity(10 + st.tray.len());
    // the control-center glyph at the right end, after the clock; the bell before the clock while do not disturb is on
    items.push(Item::Control(st.center_open));
    if let Some(t) = &st.clock {
        items.push(Item::Clock(clock_text(t, lang)));
    }
    if st.dnd {
        items.push(Item::Dnd);
    }
    if let Some(b) = st.battery {
        items.push(Item::Battery(b, format!("{}%", b.pct.min(100))));
    }
    if let Some(n) = &st.net {
        items.push(Item::Net(n));
    }
    if let Some(c) = st.cell {
        items.push(Item::Cell(c));
    }
    if let Some(v) = st.volume {
        items.push(Item::Volume(v, format!("{}%", v.pct)));
    }
    if let Some(i) = st.ime {
        items.push(Item::Ime(if i == Ime::Hangul { "한" } else { "EN" }));
    }
    if let Some(u) = &st.ue {
        // a typographic minus: "−95 dBm"
        items.push(Item::Ue(u, u.rsrp_dbm.map(|r| format!("{} dBm", r.to_string().replace('-', "\u{2212}")))));
    }
    items.extend(st.tray.iter().rev().map(Item::Tray));
    let mut x = w_edge(pm, s);
    for item in &items {
        let pad = item.pad(s);
        let content = item.width(fonts, s);
        // an item with nothing to show (a hook drawing nothing) takes no room
        if content <= 0.0 {
            continue;
        }
        let cell = content + 2.0 * pad;
        let x0 = (x - cell).floor();
        if x0 < start {
            break;
        }
        item.draw(pm, fonts, x0 + pad, s);
        if let Some(hit) = item.hit() {
            drawn.hits.push(((x0, 0.0, x - x0, h), hit));
        }
        x = x0;
    }
}

/// Where the right group ends: the edge padding less the last item's own.
fn w_edge(pm: &Pixmap, s: f32) -> f32 {
    pm.width() as f32 - px(EDGE_PAD - ITEM_PAD, s)
}

fn line_stroke(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, ..Stroke::default() }
}

fn stroke_with(pm: &mut Pixmap, p: &Path, c: Rgba, st: &Stroke) {
    let mut paint = Paint::default();
    paint.set_color(c.skia());
    paint.anti_alias = true;
    pm.stroke_path(p, &paint, st, Transform::identity(), None);
}

/// An arc of a circle around (cx, cy) from angle `a0` to `a1` (radians, y down), in cubic quarters at most.
fn arc(b: &mut PathBuilder, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
    let parts = ((a1 - a0).abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = (a1 - a0) / parts as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    b.move_to(cx + r * a0.cos(), cy + r * a0.sin());
    for i in 0..parts {
        let (t0, t1) = (a0 + step * i as f32, a0 + step * (i + 1) as f32);
        let (x0, y0) = (cx + r * t0.cos(), cy + r * t0.sin());
        let (x1, y1) = (cx + r * t1.cos(), cy + r * t1.sin());
        b.cubic_to(x0 - k * r * t0.sin(), y0 + k * r * t0.cos(), x1 + k * r * t1.sin(), y1 - k * r * t1.cos(), x1, y1);
    }
}

const BATTERY_W: f32 = 23.0;
const BATTERY_H: f32 = 11.5;

/// The battery: an outline, the charge as a fill, a nub, and a bolt over it while charging.
fn battery(pm: &mut Pixmap, b: &Battery, x: f32, s: f32) {
    let h = pm.height() as f32;
    let (bw, bh) = (px(BATTERY_W, s), px(BATTERY_H, s));
    let by = ((h - bh) / 2.0).round();
    let sw = s.round().max(1.0);
    if let Some(p) = rrect(x + sw / 2.0, by + sw / 2.0, bw - sw, bh - sw, 3.5 * s) {
        stroke(pm, &p, TEXT.with_alpha(0.55), sw);
    }
    if let Some(p) = rrect(x + bw + px(1.0, s), h / 2.0 - 2.0 * s, 1.5 * s, 4.0 * s, 0.75 * s) {
        fill(pm, &p, TEXT.with_alpha(0.55));
    }
    let inset = sw + px(1.0, s);
    let full_w = bw - 2.0 * inset;
    let pct = f32::from(b.pct.min(100)) / 100.0;
    let color = if b.charging || b.full {
        GREEN
    } else if b.pct <= 20 {
        RED
    } else {
        TEXT
    };
    if pct > 0.0
        && let Some(p) = rrect(x + inset, by + inset, (full_w * pct).max(1.5 * s), bh - 2.0 * inset, 1.5 * s)
    {
        fill(pm, &p, color);
    }
    if b.charging {
        let (cx, cy, u) = (x + bw / 2.0, h / 2.0, bh * 0.62);
        let mut p = PathBuilder::new();
        p.move_to(cx + 0.18 * u, cy - u);
        p.line_to(cx - 0.5 * u, cy + 0.12 * u);
        p.line_to(cx - 0.04 * u, cy + 0.12 * u);
        p.line_to(cx - 0.18 * u, cy + u);
        p.line_to(cx + 0.5 * u, cy - 0.12 * u);
        p.line_to(cx + 0.04 * u, cy - 0.12 * u);
        p.close();
        if let Some(p) = p.finish() {
            // knocked out of the fill by a rim in the strip's colour
            stroke_with(pm, &p, BAR, &Stroke { width: 1.6 * s, line_join: tiny_skia::LineJoin::Round, ..Stroke::default() });
            fill(pm, &p, TEXT);
        }
    }
}

/// Four ascending bars, with only recent measurements lit. Limited service keeps even lit bars subdued.
fn cell_bars(pm: &mut Pixmap, c: &CellBar, x: f32, cy: f32, s: f32) {
    let bottom = (cy + 6.0 * s).round();
    let bright = if c.dim { SUB.with_alpha(0.55) } else { TEXT };
    for i in 0..4 {
        let h = px(3.0 + 3.0 * f32::from(i), s).max(1.0);
        let w = px(2.5, s).max(1.0);
        if let Some(p) = rrect(x + px(1.0 + 4.0 * f32::from(i), s), bottom - h, w, h, 0.75 * s) {
            fill(pm, &p, if i < c.bars.unwrap_or(0) { bright } else { FAINT });
        }
    }
}

/// Wi-Fi: a dot and three arcs, lit up to the signal's bars; offline: all faint, struck through.
fn wifi(pm: &mut Pixmap, n: &Net, x: f32, cy: f32, s: f32) {
    let bars = match n {
        Net::Wifi { bars, .. } => *bars,
        Net::Offline => 0,
    };
    let (cx, by) = (x + ICON_W * s / 2.0, cy + 5.5 * s);
    let (a0, a1) = (-135f32.to_radians(), -45f32.to_radians());
    let lit = |level: u8| if bars >= level { TEXT } else { FAINT };
    if let Some(p) = PathBuilder::from_circle(cx, by - 0.5 * s, 1.6 * s) {
        fill(pm, &p, lit(1));
    }
    for (i, r) in [4.5f32, 8.0, 11.5].into_iter().enumerate() {
        let mut b = PathBuilder::new();
        arc(&mut b, cx, by, r * s, a0, a1);
        if let Some(p) = b.finish() {
            stroke_with(pm, &p, lit(i as u8 + 2), &line_stroke(1.8 * s));
        }
    }
    if matches!(n, Net::Offline) {
        let mut b = PathBuilder::new();
        b.move_to(cx - 6.5 * s, cy - 6.5 * s);
        b.line_to(cx + 6.5 * s, cy + 6.5 * s);
        if let Some(p) = b.finish() {
            stroke_with(pm, &p, TEXT, &line_stroke(1.6 * s));
        }
    }
}

/// The speaker: a box and a cone, with one or two waves by the volume; muted: a cross instead of waves.
fn speaker(pm: &mut Pixmap, v: &Volume, x: f32, cy: f32, s: f32) {
    let mut b = PathBuilder::new();
    b.move_to(x + 1.0 * s, cy - 2.8 * s);
    b.line_to(x + 4.0 * s, cy - 2.8 * s);
    b.line_to(x + 8.5 * s, cy - 6.5 * s);
    b.line_to(x + 8.5 * s, cy + 6.5 * s);
    b.line_to(x + 4.0 * s, cy + 2.8 * s);
    b.line_to(x + 1.0 * s, cy + 2.8 * s);
    b.close();
    if let Some(p) = b.finish() {
        let mut paint = Paint::default();
        paint.set_color(TEXT.skia());
        paint.anti_alias = true;
        pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
    }
    let st = line_stroke(1.6 * s);
    if v.muted {
        let (cx, r) = (x + 13.5 * s, 3.0 * s);
        let mut b = PathBuilder::new();
        b.move_to(cx - r, cy - r);
        b.line_to(cx + r, cy + r);
        b.move_to(cx + r, cy - r);
        b.line_to(cx - r, cy + r);
        if let Some(p) = b.finish() {
            stroke_with(pm, &p, TEXT, &st);
        }
        return;
    }
    let waves = match v.pct {
        0 => 0,
        1..50 => 1,
        _ => 2,
    };
    let (a0, a1) = (-50f32.to_radians(), 50f32.to_radians());
    for (i, r) in [4.5f32, 8.5].into_iter().enumerate() {
        let mut b = PathBuilder::new();
        arc(&mut b, x + 8.5 * s, cy, r * s, a0, a1);
        if let Some(p) = b.finish() {
            stroke_with(pm, &p, if i < waves { TEXT } else { FAINT }, &st);
        }
    }
}

/// The UE antenna: a mast with waves on both sides, in the core link's colour.
fn antenna(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba) {
    let top = cy - 3.0 * s;
    let st = line_stroke(1.6 * s);
    let mut b = PathBuilder::new();
    b.move_to(cx, top);
    b.line_to(cx - 3.0 * s, cy + 7.0 * s);
    b.move_to(cx, top);
    b.line_to(cx + 3.0 * s, cy + 7.0 * s);
    b.move_to(cx - 1.8 * s, cy + 3.0 * s);
    b.line_to(cx + 1.8 * s, cy + 3.0 * s);
    if let Some(p) = b.finish() {
        stroke_with(pm, &p, c, &st);
    }
    if let Some(p) = PathBuilder::from_circle(cx, top, 1.7 * s) {
        fill(pm, &p, c);
    }
    let (r0, r1) = (40f32.to_radians(), 140f32.to_radians());
    for r in [4.5f32, 7.5] {
        let mut b = PathBuilder::new();
        arc(&mut b, cx, top, r * s, -r0, r0);
        arc(&mut b, cx, top, r * s, r1, std::f32::consts::PI * 2.0 - r1);
        if let Some(p) = b.finish() {
            stroke_with(pm, &p, c, &st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use island_core::bar::{LocalTime, TrayKey, Workspace};

    fn full_state(app: &str) -> BarState {
        let tray = |n: &str| TrayItem {
            key: TrayKey { service: format!(":1.{n}"), path: "/StatusNotifierItem".into() },
            title: n.into(),
            icon: None,
            item_is_menu: false,
        };
        BarState {
            workspaces: (1..=4).map(|i| Workspace { id: 10 + i, label: i.to_string(), active: i == 2 }).collect(),
            app: app.into(),
            clock: Some(LocalTime { year: 2026, month: 12, day: 12, weekday: 5, hour: 3, minute: 40 }),
            battery: Some(Battery { pct: 76, charging: true, full: false, plugged: true }),
            net: Some(Net::Wifi { ssid: "lab".into(), bars: 3 }),
            cell: Some(CellBar { label: "LTE", bars: Some(3), dim: false }),
            volume: Some(Volume { pct: 40, muted: false }),
            ime: Some(Ime::Hangul),
            tray: vec![tray("Fcitx"), tray("nm")],
            ue: Some(Ue { rndis: "up".into(), core_ok: Some(true), rsrp_dbm: Some(-95), sinr_db: Some(12) }),
            dnd: true,
            center_open: false,
        }
    }

    fn layout(s: f32) -> BarLayout {
        BarLayout { scale: s, center_gap_px: (190.0 + 18.0) * s + 24.0 * s, lang: Lang::Ko }
    }

    /// The gap as `draw_bar` places it.
    fn gap_of(pm: &Pixmap, l: &BarLayout) -> (f32, f32) {
        let w = pm.width() as f32;
        let gap = l.center_gap_px.clamp(0.0, w);
        (((w - gap) / 2.0).floor(), ((w + gap) / 2.0).ceil())
    }

    fn assert_sane(d: &BarDrawn, pm: &Pixmap, l: &BarLayout) {
        let (gl, gr) = gap_of(pm, l);
        for (i, (a, _)) in d.hits.iter().enumerate() {
            assert!(a.0 >= 0.0 && a.0 + a.2 <= pm.width() as f32 && a.2 > 0.0, "inside the bar: {a:?}");
            assert!(a.0 + a.2 <= gl || a.0 >= gr, "out of the centre gap {gl}..{gr}: {a:?}");
            for (b, _) in &d.hits[i + 1..] {
                assert!(a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0, "no overlap: {a:?} {b:?}");
            }
        }
    }

    /// Every pixel of the gap is the plain strip.
    fn gap_is_empty(pm: &Pixmap, l: &BarLayout) -> bool {
        let (gl, gr) = gap_of(pm, l);
        let strip = Some(BAR.skia().premultiply().to_color_u8());
        (0..pm.height()).all(|y| (gl as u32..gr as u32).all(|x| pm.pixel(x, y) == strip))
    }

    #[test]
    fn every_item_has_its_place_and_the_clickable_ones_report_it() {
        let mut fonts = Fonts::new(&[], &[]);
        let l = layout(1.25);
        let mut pm = Pixmap::new(1800, 35).unwrap();
        let d = draw_bar(&mut pm, &mut fonts, &full_state("Firefox"), &l);
        assert_sane(&d, &pm, &l);
        for hit in [BarHit::Workspace(11), BarHit::Workspace(14), BarHit::Volume, BarHit::Ime, BarHit::Ue, BarHit::Cell] {
            assert!(d.rect_of(&hit).is_some(), "{hit:?}");
        }
        let fcitx = BarHit::Tray(TrayKey { service: ":1.Fcitx".into(), path: "/StatusNotifierItem".into() });
        let (fx, _, _, _) = d.rect_of(&fcitx).unwrap();
        let (ux, _, _, _) = d.rect_of(&BarHit::Ue).unwrap();
        let (vx, _, _, _) = d.rect_of(&BarHit::Volume).unwrap();
        assert!(fx < ux && ux < vx, "tray, UE, then volume from left to right");
        assert_eq!(d.at(vx + 1.0, 34.0), Some(&BarHit::Volume), "cells span the bar's height");
        let (cx, _, cw, _) = d.rect_of(&BarHit::Cell).unwrap();
        assert!(vx < cx);
        assert_eq!(d.at(cx + cw / 2.0, 17.0), Some(&BarHit::Cell));
        assert_eq!(d.at(cx + cw + 1.0, 17.0), Some(&BarHit::Status), "Wi-Fi is immediately to the right of cellular");
        assert!(d.rect_of(&BarHit::Workspace(11)).unwrap().0 < 20.0, "workspaces start at the left edge");
        assert!(gap_is_empty(&pm, &l));
    }

    #[test]
    fn empty_state_draws_just_the_strip() {
        let mut fonts = Fonts::new(&[], &[]);
        let l = layout(1.0);
        let mut pm = Pixmap::new(1200, 28).unwrap();
        let d = draw_bar(&mut pm, &mut fonts, &BarState::default(), &l);
        assert!(d.hits.iter().all(|h| h.1 == BarHit::ControlCenter), "nothing but the control-center glyph: {:?}", d.hits);
        assert!(pm.pixels().iter().all(|p| p.alpha() == 255));
    }

    #[test]
    fn crowds_and_long_values_stay_out_of_the_gap_without_panicking() {
        let mut st = full_state(&"Very Long Application Name ".repeat(40));
        st.workspaces = (0..60).map(|i| Workspace { id: i, label: format!("workspace-{i}-with-a-name"), active: i == 59 }).collect();
        let tray = st.tray[0].clone();
        st.tray = (0..32).map(|i| TrayItem { key: TrayKey { service: format!(":1.{i}"), path: "/x".into() }, ..tray.clone() }).collect();
        st.volume = Some(Volume { pct: 150, muted: true });
        st.battery = Some(Battery { pct: 255, charging: false, full: false, plugged: false });
        st.ue = Some(Ue { rsrp_dbm: Some(i32::MIN), ..Ue::default() });
        let mut empty = Fonts::new(&[], &[]);
        let mut real = testkit::system_fonts();
        for (w, s) in [(1440, 1.25), (800, 1.0), (300, 1.25), (1, 2.0)] {
            let l = layout(s);
            let mut pm = Pixmap::new(w, (28.0 * s) as u32).unwrap();
            let d = draw_bar(&mut pm, &mut empty, &st, &l);
            assert_sane(&d, &pm, &l);
            if let Some(fonts) = real.as_mut() {
                let d = draw_bar(&mut pm, fonts, &st, &l);
                assert_sane(&d, &pm, &l);
                assert!(gap_is_empty(&pm, &l), "nothing drawn into the gap at {w} px");
            }
        }
        // the elided app name: something of it shows, ending before the gap
        if let Some(fonts) = real.as_mut() {
            st.workspaces.truncate(2);
            let l = layout(1.25);
            let mut pm = Pixmap::new(1440, 35).unwrap();
            draw_bar(&mut pm, fonts, &st, &l);
            let (gl, _) = gap_of(&pm, &l);
            let lit = |x0: u32, x1: u32| (x0..x1).any(|x| (0..35).any(|y| pm.pixel(x, y).unwrap().red() > 120));
            assert!(lit(gl as u32 - 60, gl as u32 - 8), "the name runs up to the gap");
        }
    }

    #[test]
    fn a_narrow_bar_drops_the_tray_before_the_clock() {
        let mut fonts = Fonts::new(&[], &[]);
        let st = full_state("x");
        // Without fonts a 332 px gap leaves room for the clock through the volume, including the cellular glyph.
        let mut pm = Pixmap::new(740, 28).unwrap();
        let l = BarLayout { scale: 1.0, center_gap_px: 332.0, lang: Lang::En };
        let d = draw_bar(&mut pm, &mut fonts, &st, &l);
        assert_sane(&d, &pm, &l);
        assert!(d.rect_of(&BarHit::Tray(st.tray[0].key.clone())).is_none(), "the tray goes first");
        assert!(d.hits.iter().any(|h| h.1 == BarHit::Volume), "volume stays");
    }

    #[test]
    fn preview() {
        let Some(mut fonts) = testkit::system_fonts() else { return };
        let mut st = full_state("Firefox");
        st.tray[0].icon = Some(testkit::sample_icon(20));
        for (s, name, lang) in [(1.25, "bar-1.25.png", Lang::Ko), (1.0, "bar-1.0.png", Lang::En)] {
            let w = (1100.0 * s) as u32;
            let l = BarLayout { scale: s, center_gap_px: (190.0 + 18.0) * s + 24.0 * s, lang };
            let mut pm = Pixmap::new(w, (28.0 * s).round() as u32).unwrap();
            draw_bar(&mut pm, &mut fonts, &st, &l);
            testkit::with_notch(&mut pm, &mut fonts, s);
            testkit::shot(name, &pm);
        }
        // the other looks of the status items
        st.battery = Some(Battery { pct: 12, charging: false, full: false, plugged: false });
        st.cell = Some(CellBar { label: "Search", bars: Some(0), dim: true });
        st.net = Some(Net::Offline);
        st.volume = Some(Volume { pct: 0, muted: true });
        st.ime = Some(Ime::Latin);
        st.ue = Some(Ue { rndis: "down".into(), core_ok: Some(false), rsrp_dbm: None, sinr_db: None });
        let l = BarLayout { scale: 1.25, center_gap_px: (190.0 + 18.0) * 1.25 + 30.0, lang: Lang::En };
        let mut pm = Pixmap::new(1375, 35).unwrap();
        draw_bar(&mut pm, &mut fonts, &st, &l);
        testkit::with_notch(&mut pm, &mut fonts, 1.25);
        testkit::shot("bar-alt-1.25.png", &pm);
    }
}
