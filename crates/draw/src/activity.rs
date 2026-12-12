//! The live activities in the notch (milestone 4, W1 owns this file): the OSD bar and number, the 한/EN flash, the
//! charging and low-battery battery, the 5G compact / expanded sparklines, and the camera and microphone dots beside
//! the notch. Called by `draw_island` (the hooks there are frozen); the pill's size comes from
//! `island_core::activity::size`.
//!
//! The content fades in as the pill's springs reach the activity's size, and the charging battery fills as the pill
//! widens; the only motion of its own is the charging shimmer (the caller asks for frames while
//! `Activities::animating`).

use crate::{
    Drawn, IslandView, Rect, Rgba, SHOULDER, Weight,
    island::{FAINT, GREEN, ORANGE, TEXT, baseline, fill, rrect, stroke},
    text::Fonts,
};
use island_core::{
    activity::{self, Activity, Osd, Ring},
    bar::{CellTech, Ime},
    i18n::{Key, Lang, t},
};
use tiny_skia::{GradientStop, LineCap, LineJoin, LinearGradient, Paint, PathBuilder, Pixmap, Point, SpreadMode, Stroke, Transform};

const DIM: Rgba = Rgba(255, 255, 255, 150);
const TRACK: Rgba = Rgba(255, 255, 255, 46);
const RED: Rgba = Rgba(255, 69, 58, 255);
const YELLOW: Rgba = Rgba(255, 214, 10, 255);
/// The compact notch's width at 100 %, where the charging fill starts growing.
const COMPACT_W: f32 = 190.0;
/// Side padding inside the pill at 100 %.
const PAD: f32 = 14.0;
/// How far (px at 100 %) from its size the pill is when the content starts fading in.
const FADE: f32 = 18.0;
/// The charging shimmer's period.
const SHIMMER_MS: i64 = 1_600;

/// Draws `a` inside the notch body `rect` (the notch's black is drawn already); may add click targets to `drawn`.
pub(crate) fn draw(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, a: &Activity, rect: Rect, _drawn: &mut Drawn) {
    let s = v.scale;
    let (tw, th) = activity::size(a);
    let (tw, th) = (tw * s, th * s);
    let off = (rect.2 - tw).abs().max((rect.3 - th).abs());
    let k = (1.0 - off / (FADE * s)).clamp(0.0, 1.0);
    if k <= 0.0 {
        return;
    }
    match a {
        Activity::Osd(o) => osd(pm, fonts, v, *o, rect, k),
        Activity::LowBattery { pct } => battery_row(pm, fonts, v, *pct, false, rect, k),
        Activity::Charging { pct } => battery_row(pm, fonts, v, *pct, true, rect, k),
        Activity::Ime(ime) => ime_flash(pm, fonts, v, *ime, rect, k),
        Activity::Cell => cell(pm, fonts, v, rect, k),
        Activity::Ue { expanded: false } => ue_compact(pm, fonts, v, rect, k),
        Activity::Ue { expanded: true } => ue_expanded(pm, fonts, v, rect, k),
    }
}

/// Draws the camera (green) and microphone (orange) dots beside the notch body `rect`, from
/// `v.activities.privacy()`. Called on every frame.
pub(crate) fn draw_privacy(pm: &mut Pixmap, v: &IslandView, (x, _, w, _): Rect) {
    let p = v.activities.privacy();
    let dots: Vec<Rgba> = [(p.camera, GREEN), (!p.mic.is_empty(), ORANGE)].into_iter().filter(|d| d.0).map(|d| d.1).collect();
    if dots.is_empty() {
        return;
    }
    let s = v.scale;
    let (r, gap) = (3.5 * s, 4.0 * s);
    let span = dots.len() as f32 * 2.0 * r + (dots.len() - 1) as f32 * gap;
    // beside the notch, past its shoulder, in the strip of the menu bar; inside its top right corner when the pill
    // is too wide for that
    let outside = x + w + SHOULDER * s + 7.0 * s;
    let (left, cy) = if outside + span + 2.0 <= pm.width() as f32 { (outside, v.compact_h / 2.0) } else { (x + w - 16.0 * s - span, 8.0 * s) };
    for (i, c) in dots.into_iter().enumerate() {
        let cx = left + r + i as f32 * (2.0 * r + gap);
        if let Some(ring) = PathBuilder::from_circle(cx, cy, r + 1.0 * s) {
            fill(pm, &ring, Rgba(0, 0, 0, 170));
        }
        if let Some(dot) = PathBuilder::from_circle(cx, cy, r) {
            fill(pm, &dot, c);
        }
    }
}

/// The volume or brightness OSD: the icon on the left, the level's bar, the number on the right.
fn osd(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, o: Osd, (x, y, w, h): Rect, k: f32) {
    let s = v.scale;
    let cy = y + h / 2.0;
    let left = x + PAD * s;
    let (pct, dim) = match o {
        Osd::Volume { pct, muted } => {
            speaker(pm, left, cy, s, muted, pct, k);
            (pct, muted)
        }
        Osd::Brightness { pct } => {
            sun(pm, left + 9.0 * s, cy, s, pct, k);
            (pct, false)
        }
    };
    let px = 13.0 * s;
    let number = pct.to_string();
    let room = fonts.measure("100", px, Weight::Bold).max(22.0 * s);
    let right = x + w - PAD * s;
    let nw = fonts.measure(&number, px, Weight::Bold);
    fonts.draw(pm, &number, right - nw, baseline(cy, px), px, Weight::Bold, (if dim { DIM } else { TEXT }).with_alpha(k));
    let (bx0, bx1) = (left + 18.0 * s + 12.0 * s, right - room - 12.0 * s);
    let bh = 6.0 * s;
    if bx1 <= bx0 {
        return;
    }
    if let Some(p) = rrect(bx0, cy - bh / 2.0, bx1 - bx0, bh, bh / 2.0) {
        fill(pm, &p, TRACK.with_alpha(k));
    }
    let f = (f32::from(pct.min(100)) / 100.0).clamp(0.0, 1.0);
    // a boosted volume (above 100 %) shows the whole bar in orange
    let c = if dim {
        DIM
    } else if pct > 100 {
        ORANGE
    } else {
        TEXT
    };
    if f > 0.0
        && let Some(p) = rrect(bx0, cy - bh / 2.0, ((bx1 - bx0) * f).max(bh), bh, bh / 2.0)
    {
        fill(pm, &p, c.with_alpha(k));
    }
}

/// The speaker (18 px wide at 100 %) from `x`: a box and a cone, waves by the level; muted: a slash through it.
fn speaker(pm: &mut Pixmap, x: f32, cy: f32, s: f32, muted: bool, pct: u8, k: f32) {
    let mut b = PathBuilder::new();
    b.move_to(x + 1.0 * s, cy - 2.8 * s);
    b.line_to(x + 4.0 * s, cy - 2.8 * s);
    b.line_to(x + 8.5 * s, cy - 6.5 * s);
    b.line_to(x + 8.5 * s, cy + 6.5 * s);
    b.line_to(x + 4.0 * s, cy + 2.8 * s);
    b.line_to(x + 1.0 * s, cy + 2.8 * s);
    b.close();
    let color = if muted { DIM } else { TEXT };
    if let Some(p) = b.finish() {
        fill(pm, &p, color.with_alpha(k));
    }
    let line = Stroke { width: 1.6 * s, line_cap: LineCap::Round, ..Stroke::default() };
    let waves = match (muted, pct) {
        (true, _) | (_, 0) => 0,
        (_, 1..34) => 1,
        (_, 34..67) => 2,
        _ => 3,
    };
    let (a0, a1) = (-50f32.to_radians(), 50f32.to_radians());
    for (i, r) in [3.8f32, 6.6, 9.4].into_iter().enumerate() {
        let mut b = PathBuilder::new();
        arc(&mut b, x + 8.5 * s, cy, r * s, a0, a1);
        if let Some(p) = b.finish() {
            stroke_line(pm, &p, (if i < waves { TEXT } else { FAINT }).with_alpha(k), &line);
        }
    }
    if muted {
        let mut b = PathBuilder::new();
        b.move_to(x, cy - 7.0 * s);
        b.line_to(x + 17.0 * s, cy + 7.0 * s);
        if let Some(p) = b.finish() {
            // knocked out of the speaker by a rim in the notch's black
            stroke_line(pm, &p, Rgba(0, 0, 0, 255), &Stroke { width: 3.6 * s, ..line.clone() });
            stroke_line(pm, &p, TEXT.with_alpha(k), &line);
        }
    }
}

/// The sun at (cx, cy): a disc and eight rays that grow with the level.
fn sun(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, pct: u8, k: f32) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, 3.4 * s) {
        fill(pm, &p, TEXT.with_alpha(k));
    }
    let long = 1.6 + 1.6 * f32::from(pct.min(100)) / 100.0;
    let mut b = PathBuilder::new();
    for i in 0..8 {
        let t = i as f32 * std::f32::consts::FRAC_PI_4;
        let (dx, dy) = (t.cos(), t.sin());
        b.move_to(cx + dx * 5.6 * s, cy + dy * 5.6 * s);
        b.line_to(cx + dx * (5.6 + long) * s, cy + dy * (5.6 + long) * s);
    }
    if let Some(p) = b.finish() {
        stroke_line(pm, &p, TEXT.with_alpha(k), &Stroke { width: 1.6 * s, line_cap: LineCap::Round, ..Stroke::default() });
    }
}

/// Charging (green, filling as the pill widens, a shimmer running through) or low battery (red): the label on the
/// left, the level and a battery on the right.
#[allow(clippy::too_many_arguments)]
fn battery_row(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, pct: u8, charging: bool, (x, y, w, h): Rect, k: f32) {
    let s = v.scale;
    let cy = y + h / 2.0;
    let ko = v.lang == Lang::Ko;
    let label = match (charging, ko) {
        (true, true) => "충전 중",
        (true, false) => "Charging",
        (false, true) => "배터리 부족",
        (false, false) => "Low Battery",
    };
    let color = if charging { GREEN } else { RED };
    let px = 12.5 * s;
    fonts.draw(pm, label, x + PAD * s + 2.0 * s, baseline(cy, px), px, Weight::Bold, (if charging { TEXT } else { RED }).with_alpha(k));
    // the battery on the right, its level left of it
    let (bw, bh) = (27.0 * s, 13.0 * s);
    let bx = x + w - PAD * s - 2.5 * s - bw;
    let number = format!("{}%", pct.min(100));
    let nw = fonts.measure(&number, px, Weight::Bold);
    fonts.draw(pm, &number, bx - 7.0 * s - nw, baseline(cy, px), px, Weight::Bold, color.with_alpha(k));
    let sw = (1.1 * s).max(1.0);
    let by = cy - bh / 2.0;
    if let Some(p) = rrect(bx + sw / 2.0, by + sw / 2.0, bw - sw, bh - sw, 4.0 * s) {
        stroke(pm, &p, TEXT.with_alpha(0.5 * k), sw);
    }
    if let Some(p) = rrect(bx + bw + 1.2 * s, cy - 2.4 * s, 1.8 * s, 4.8 * s, 0.9 * s) {
        fill(pm, &p, TEXT.with_alpha(0.5 * k));
    }
    let inset = sw + 1.4 * s;
    let full = bw - 2.0 * inset;
    // charging: the fill grows with the pill from the compact width to its own
    let grow = if charging {
        let from = COMPACT_W * s;
        let ease = ((w - from) / (activity::size(&Activity::Charging { pct }).0 * s - from)).clamp(0.0, 1.0);
        1.0 - (1.0 - ease).powi(3)
    } else {
        1.0
    };
    let fw = (full * f32::from(pct.min(100)) / 100.0 * grow).max(if pct > 0 { 2.0 * s } else { 0.0 });
    let fill_rect = (bx + inset, by + inset, fw, bh - 2.0 * inset);
    if fw > 0.0
        && let Some(p) = rrect(fill_rect.0, fill_rect.1, fill_rect.2, fill_rect.3, 2.0 * s)
    {
        fill(pm, &p, color.with_alpha(k));
        if charging {
            shimmer(pm, &p, fill_rect, v.now_ms, k);
        }
    }
    if charging {
        bolt(pm, bx + bw / 2.0, cy, bh * 0.66, s, k);
    }
}

/// A soft white band sweeping left to right through the charging fill.
fn shimmer(pm: &mut Pixmap, path: &tiny_skia::Path, (x, _, w, _): Rect, now_ms: i64, k: f32) {
    let t = now_ms.rem_euclid(SHIMMER_MS) as f32 / SHIMMER_MS as f32;
    let band = w.max(8.0) * 0.6;
    let cx = x - band + t * (w + 2.0 * band);
    let white = |a: f32| Rgba(255, 255, 255, 255).with_alpha(a * k).skia();
    let Some(shader) = LinearGradient::new(
        Point::from_xy(cx - band, 0.0),
        Point::from_xy(cx + band, 0.0),
        vec![GradientStop::new(0.0, white(0.0)), GradientStop::new(0.5, white(0.42)), GradientStop::new(1.0, white(0.0))],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint { shader, anti_alias: true, ..Paint::default() };
    pm.fill_path(path, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
}

/// The charging bolt at (cx, cy), `u` tall, cut out of the fill by a black rim.
fn bolt(pm: &mut Pixmap, cx: f32, cy: f32, tall: f32, s: f32, k: f32) {
    let u = tall / 2.0;
    let mut p = PathBuilder::new();
    p.move_to(cx + 0.2 * u, cy - u);
    p.line_to(cx - 0.55 * u, cy + 0.14 * u);
    p.line_to(cx - 0.04 * u, cy + 0.14 * u);
    p.line_to(cx - 0.2 * u, cy + u);
    p.line_to(cx + 0.55 * u, cy - 0.14 * u);
    p.line_to(cx + 0.04 * u, cy - 0.14 * u);
    p.close();
    if let Some(p) = p.finish() {
        stroke_line(pm, &p, Rgba(0, 0, 0, 255).with_alpha(k), &Stroke { width: 1.8 * s, line_join: LineJoin::Round, ..Stroke::default() });
        fill(pm, &p, TEXT.with_alpha(k));
    }
}

/// The input method, large: 한 or EN.
fn ime_flash(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, ime: Ime, (x, y, w, h): Rect, k: f32) {
    let s = v.scale;
    let text = match ime {
        Ime::Hangul => "한",
        Ime::Latin => "EN",
    };
    let px = 30.0 * s;
    let tw = fonts.measure(text, px, Weight::Bold);
    let cy = y + h / 2.0;
    // Hangul sits on the baseline with no descender: centre it by its own height, not the Latin x-height
    let base = if ime == Ime::Hangul { cy + px * 0.36 } else { baseline(cy, px) };
    fonts.draw(pm, text, x + (w - tw) / 2.0, base, px, Weight::Bold, TEXT.with_alpha(k));
}

/// RSRP's colour: good from −90 dBm, fair from −105 dBm, else poor.
fn rsrp_color(dbm: f32) -> Rgba {
    if dbm >= -90.0 {
        GREEN
    } else if dbm >= -105.0 {
        YELLOW
    } else {
        RED
    }
}

/// SINR's colour: good from 13 dB, fair from 0 dB, else poor.
fn sinr_color(db: f32) -> Rgba {
    if db >= 13.0 {
        GREEN
    } else if db >= 0.0 {
        YELLOW
    } else {
        RED
    }
}

/// A signed whole number with a real minus sign.
fn signed(v: f32) -> String {
    let n = v.round() as i32;
    if n < 0 { format!("\u{2212}{}", n.unsigned_abs()) } else { n.to_string() }
}

/// The compact 5G view: "5G" and the RSRP sparkline on the left, the RSRP number on the right.
fn ue_compact(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, (x, y, w, h): Rect, k: f32) {
    let s = v.scale;
    let cy = y + h / 2.0;
    let live = v.activities.ue_live();
    let left = x + PAD * s;
    let px = 12.0 * s;
    let end = fonts.draw(pm, "5G", left, baseline(cy, px), px, Weight::Bold, TEXT.with_alpha(k));
    let last = live.rsrp.last().map(|p| p.1);
    let c = last.map_or(DIM, rsrp_color);
    // the number and its unit on the right
    let right = x + w - PAD * s;
    let upx = 10.0 * s;
    let unit = "dBm";
    let uw = fonts.measure(unit, upx, Weight::Regular);
    fonts.draw(pm, unit, right - uw, baseline(cy, upx), upx, Weight::Regular, DIM.with_alpha(k));
    let number = last.map_or_else(|| "\u{2014}".to_string(), signed);
    let npx = 13.0 * s;
    let nw = fonts.measure(&number, npx, Weight::Bold);
    let nx = right - uw - 3.0 * s - nw;
    fonts.draw(pm, &number, nx, baseline(cy, npx), npx, Weight::Bold, c.with_alpha(k));
    // the sparkline between them
    let (sx0, sx1) = (end + 10.0 * s, nx - 12.0 * s);
    if sx1 - sx0 > 12.0 * s {
        let sh = 13.0 * s;
        spark(pm, &live.rsrp, (sx0, cy - sh / 2.0, sx1 - sx0, sh), 10.0, c, s, k, false);
    }
}

/// The expanded 5G view: a header (5G, the log's red dot, RNDIS and core), then RSRP and SINR, each a number and a
/// sparkline.
fn ue_expanded(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, (x, y, w, _h): Rect, k: f32) {
    let s = v.scale;
    let live = v.activities.ue_live();
    let (left, right) = (x + 18.0 * s, x + w - 18.0 * s);
    // the header in the notch's own strip
    let cy = y + v.compact_h / 2.0 + 2.0 * s;
    let px = 12.5 * s;
    let end = fonts.draw(pm, "5G", left, baseline(cy, px), px, Weight::Bold, TEXT.with_alpha(k));
    if let Some(p) = PathBuilder::from_circle(end + 7.0 * s, cy - 0.5 * s, 3.0 * s) {
        fill(pm, &p, RED.with_alpha(k));
    }
    let lpx = 10.5 * s;
    let ko = v.lang == Lang::Ko;
    fonts.draw(pm, if ko { "로그 수집 중" } else { "Logging" }, end + 14.0 * s, baseline(cy, lpx), lpx, Weight::Regular, DIM.with_alpha(k));
    // right: the core's dot and name, then RNDIS
    let core = "Core";
    let cw = fonts.measure(core, lpx, Weight::Regular);
    fonts.draw(pm, core, right - cw, baseline(cy, lpx), lpx, Weight::Regular, DIM.with_alpha(k));
    let dot = match live.core_ok {
        Some(true) => GREEN,
        Some(false) => RED,
        None => FAINT,
    };
    let dx = right - cw - 7.0 * s;
    if let Some(p) = PathBuilder::from_circle(dx, cy - 0.5 * s, 3.0 * s) {
        fill(pm, &p, dot.with_alpha(k));
    }
    let rndis = if live.rndis.is_empty() { "\u{2014}".to_string() } else { live.rndis.clone() };
    let label = format!("RNDIS {rndis}");
    let room = (dx - 16.0 * s) - (end + 90.0 * s);
    if room > 20.0 * s {
        let label = fonts.fit(&label, lpx, Weight::Regular, room);
        let lw = fonts.measure(&label, lpx, Weight::Regular);
        let up = live.rndis.eq_ignore_ascii_case("up");
        fonts.draw(pm, &label, dx - 12.0 * s - lw, baseline(cy, lpx), lpx, Weight::Regular, (if up { TEXT } else { DIM }).with_alpha(k));
    }
    // the two series
    let row_h = 40.0 * s;
    let top = y + 34.0 * s;
    let rsrp = live.rsrp.last().map(|p| p.1);
    let sinr = live.sinr.last().map(|p| p.1);
    let rows = [("RSRP", "dBm", &live.rsrp, rsrp, rsrp.map_or(DIM, rsrp_color), 10.0), ("SINR", "dB", &live.sinr, sinr, sinr.map_or(DIM, sinr_color), 6.0)];
    for (i, (name, unit, ring, last, c, span)) in rows.into_iter().enumerate() {
        let ry = top + i as f32 * (row_h + 6.0 * s);
        if let Some(p) = rrect(left - 6.0 * s, ry, right - left + 12.0 * s, row_h, 10.0 * s) {
            fill(pm, &p, Rgba(255, 255, 255, 14).with_alpha(k));
        }
        let npx = 10.0 * s;
        fonts.draw(pm, name, left + 4.0 * s, ry + 14.0 * s, npx, Weight::Bold, DIM.with_alpha(k));
        let vpx = 18.0 * s;
        let number = last.map_or_else(|| "\u{2014}".to_string(), signed);
        let end = fonts.draw(pm, &number, left + 4.0 * s, ry + row_h - 9.0 * s, vpx, Weight::Bold, c.with_alpha(k));
        fonts.draw(pm, unit, end + 3.0 * s, ry + row_h - 9.0 * s, npx, Weight::Regular, DIM.with_alpha(k));
        let sx = left + 96.0 * s;
        spark(pm, ring, (sx, ry + 7.0 * s, right - 6.0 * s - sx, row_h - 14.0 * s), span, c, s, k, true);
    }
}

/// The modem's compact header, then a row for radio measurements and one for the serving cell.
fn cell(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, (x, y, w, _): Rect, k: f32) {
    let Some(c) = v.activities.cell() else { return };
    let s = v.scale;
    let (left, right) = (x + 16.0 * s, x + w - 16.0 * s);
    let cy = y + 16.0 * s;
    let px = 12.5 * s;
    let end = fonts.draw(pm, c.tech.map_or("—", CellTech::label), left, baseline(cy, px), px, Weight::Bold, TEXT.with_alpha(k));
    let small = 10.5 * s;
    let registration = t(v.lang, Key::CellRegistration(c.state));
    let reg_x = right - fonts.measure(registration, small, Weight::Regular);
    fonts.draw(pm, registration, reg_x, baseline(cy, small), small, Weight::Regular, DIM.with_alpha(k));
    let op_x = end + 6.0 * s;
    let operator = if c.operator.is_empty() { "—" } else { &c.operator };
    let room = reg_x - op_x - 8.0 * s;
    if room >= fonts.measure("…", px, Weight::Regular) {
        let cut;
        let operator = if fonts.measure(operator, px, Weight::Regular) > room {
            cut = fonts.fit(operator, px, Weight::Regular, room);
            &cut
        } else {
            operator
        };
        fonts.draw(pm, operator, op_x, baseline(cy, px), px, Weight::Regular, TEXT.with_alpha(k));
    }

    let measure = |value: Option<f32>, unit, color| (value.map(signed), unit, value.map_or(DIM, color));
    let id = |value: Option<u32>| (value.map(|n| n.to_string()), "", if value.is_some() { TEXT } else { DIM });
    let rows = [
        [
            ("RSRP", measure(c.rsrp, "dBm", rsrp_color as fn(f32) -> Rgba)),
            ("SINR", measure(c.sinr, "dB", sinr_color)),
            ("RSRQ", measure(c.rsrq, "dB", |_| TEXT)),
        ],
        [("PCI", id(c.pci)), ("ARFCN", id(c.arfcn)), ("TAC", id(c.tac))],
    ];
    let gap = 5.0 * s;
    let col = (right - left - 2.0 * gap) / 3.0;
    for (row, cells) in rows.into_iter().enumerate() {
        let ry = y + (34.0 + 46.0 * row as f32) * s;
        for (i, (name, (value, unit, color))) in cells.into_iter().enumerate() {
            let cx = left + (col + gap) * i as f32;
            if let Some(p) = rrect(cx, ry, col, 40.0 * s, 9.0 * s) {
                fill(pm, &p, Rgba(255, 255, 255, 14).with_alpha(k));
            }
            let tx = cx + 8.0 * s;
            fonts.draw(pm, name, tx, ry + 14.0 * s, small, Weight::Bold, DIM.with_alpha(k));
            let bx = ry + 31.0 * s;
            let vx = fonts.draw(pm, value.as_deref().unwrap_or("—"), tx, bx, 15.0 * s, Weight::Bold, color.with_alpha(k));
            if value.is_some() && !unit.is_empty() {
                fonts.draw(pm, unit, vx + 3.0 * s, bx, small, Weight::Regular, DIM.with_alpha(k));
            }
        }
    }
}

/// A sparkline of `ring` in `r`: its last minute, newest at the right edge, a gap where seconds are missing; the
/// scale spans at least `min_span`. `area`: a soft fill under the line.
#[allow(clippy::too_many_arguments)]
fn spark(pm: &mut Pixmap, ring: &Ring, (rx, ry, rw, rh): Rect, min_span: f32, c: Rgba, s: f32, k: f32, area: bool) {
    let Some((newest, _)) = ring.last() else {
        // nothing yet: a faint dotted midline
        let mut b = PathBuilder::new();
        let mut px = rx;
        while px < rx + rw {
            b.move_to(px, ry + rh / 2.0);
            b.line_to((px + 2.0 * s).min(rx + rw), ry + rh / 2.0);
            px += 5.0 * s;
        }
        if let Some(p) = b.finish() {
            stroke_line(pm, &p, FAINT.with_alpha(k), &Stroke { width: 1.2 * s, ..Stroke::default() });
        }
        return;
    };
    let (mut lo, mut hi) = ring.points().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)));
    if hi - lo < min_span {
        let mid = (hi + lo) / 2.0;
        (lo, hi) = (mid - min_span / 2.0, mid + min_span / 2.0);
    }
    let pad = 1.5 * s;
    let span = (activity::WINDOW_S - 1) as f32;
    let first = newest.saturating_sub(activity::WINDOW_S - 1);
    let at = |t: u64, v: f32| (rx + (t - first) as f32 / span * rw, ry + pad + (1.0 - (v - lo) / (hi - lo)) * (rh - 2.0 * pad));
    // runs of consecutive seconds
    let mut runs: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut prev: Option<u64> = None;
    for (t, v) in ring.points() {
        if prev.is_none_or(|p| t != p + 1) {
            runs.push(Vec::new());
        }
        if let Some(run) = runs.last_mut() {
            run.push(at(t, v));
        }
        prev = Some(t);
    }
    let line = Stroke { width: 1.6 * s, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
    for run in &runs {
        if run.len() == 1 {
            if let Some(p) = PathBuilder::from_circle(run[0].0, run[0].1, 1.3 * s) {
                fill(pm, &p, c.with_alpha(k));
            }
            continue;
        }
        if area {
            let mut b = PathBuilder::new();
            b.move_to(run[0].0, ry + rh);
            for &(px, py) in run {
                b.line_to(px, py);
            }
            b.line_to(run[run.len() - 1].0, ry + rh);
            b.close();
            if let (Some(p), Some(shader)) = (
                b.finish(),
                LinearGradient::new(
                    Point::from_xy(0.0, ry),
                    Point::from_xy(0.0, ry + rh),
                    vec![GradientStop::new(0.0, c.with_alpha(0.32 * k).skia()), GradientStop::new(1.0, c.with_alpha(0.0).skia())],
                    SpreadMode::Pad,
                    Transform::identity(),
                ),
            ) {
                let paint = Paint { shader, anti_alias: true, ..Paint::default() };
                pm.fill_path(&p, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
            }
        }
        let mut b = PathBuilder::new();
        b.move_to(run[0].0, run[0].1);
        for &(px, py) in &run[1..] {
            b.line_to(px, py);
        }
        if let Some(p) = b.finish() {
            stroke_line(pm, &p, c.with_alpha(k), &line);
        }
    }
    // the newest sample stands out
    if let Some(&(px, py)) = runs.last().and_then(|r| r.last())
        && let Some(p) = PathBuilder::from_circle(px, py, 2.2 * s)
    {
        fill(pm, &p, c.with_alpha(k));
    }
}

fn stroke_line(pm: &mut Pixmap, p: &tiny_skia::Path, c: Rgba, st: &Stroke) {
    let mut paint = Paint::default();
    paint.set_color(c.skia());
    paint.anti_alias = true;
    pm.stroke_path(p, &paint, st, Transform::identity(), None);
}

/// A circular arc around (cx, cy) from angle `a0` to `a1` (radians, clockwise on screen), as cubic pieces.
fn arc(b: &mut PathBuilder, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
    let n = ((a1 - a0).abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = (a1 - a0) / n as f32;
    let kappa = 4.0 / 3.0 * (step / 4.0).tan();
    b.move_to(cx + r * a0.cos(), cy + r * a0.sin());
    for i in 0..n {
        let (t0, t1) = (a0 + step * i as f32, a0 + step * (i + 1) as f32);
        let (c0, s0, c1, s1) = (t0.cos(), t0.sin(), t1.cos(), t1.sin());
        b.cubic_to(cx + r * (c0 - kappa * s0), cy + r * (s0 + kappa * c0), cx + r * (c1 + kappa * s1), cy + r * (s1 - kappa * c1), cx + r * c1, cy + r * s1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{draw_island, testkit};
    use island_core::{
        Note,
        activity::{Activities, Privacy, UeEvent, UeUpdate},
        bar::{Cell, CellState},
        island::AppState,
    };

    /// A settled frame of `acts` over the island state `st` at `scale`, on the bar's graphite strip.
    fn frame(fonts: &mut Fonts, acts: &Activities, st: &AppState, scale: f32, lang: Lang) -> (Pixmap, Drawn) {
        let shown = acts.shown(st);
        let (w, h) = shown.as_ref().map_or((190.0, 28.0), activity::size);
        let mut pm = Pixmap::new(((460.0 + 2.0 * SHOULDER) * scale).ceil() as u32 + 4, ((h.max(88.0)) * scale).ceil() as u32 + 4).unwrap();
        let v = IslandView {
            state: st,
            lang,
            w: w * scale,
            h: h * scale,
            compact_h: 28.0 * scale,
            open_h: 88.0 * scale,
            scale,
            font_px: 13.0,
            now: 0,
            now_ms: 1_000_400,
            pointer: None,
            activities: acts,
        };
        let d = draw_island(&mut pm, fonts, &v);
        (pm, d)
    }

    /// `pm` over the bar's strip, as it sits on the screen.
    fn on_bar(pm: &Pixmap, scale: f32) -> Pixmap {
        let mut bg = Pixmap::new(pm.width(), pm.height()).unwrap();
        let strip = tiny_skia::Rect::from_xywh(0.0, 0.0, pm.width() as f32, (28.0 * scale).round()).unwrap();
        let mut paint = Paint::default();
        paint.set_color(crate::bar::BAR.skia());
        bg.fill_rect(strip, &paint, Transform::identity(), None);
        bg.draw_pixmap(0, 0, pm.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
        bg
    }

    fn live() -> Activities {
        let mut a = Activities::new(true, 10.0);
        let t0 = 1_764_000_000;
        let rsrp: Vec<(u64, f32)> =
            (0..60).filter(|i| !(31..34).contains(i)).map(|i| (t0 + i, -96.0 + 6.0 * ((i as f32) / 7.0).sin() + (i % 5) as f32 * 0.6)).collect();
        let sinr: Vec<(u64, f32)> = (0..60).map(|i| (t0 + i, 14.0 + 5.0 * ((i as f32) / 9.0).cos())).collect();
        let u = UeUpdate { running: true, baseline: true, rndis: "up".into(), core_ok: Some(true), rsrp, sinr, bler: vec![], events: vec![UeEvent::default()] };
        a.ue(u, 0);
        a
    }

    #[test]
    fn every_activity_draws_inside_its_pill_without_fonts_and_with_them() {
        let mut empty = Fonts::new(&[], &[]);
        let mut real = testkit::system_fonts();
        let st = AppState::default();
        for scale in [1.0, 1.25, 2.0] {
            let mut cases: Vec<Activities> = Vec::new();
            for act in [
                Activity::Osd(Osd::Volume { pct: 150, muted: false }),
                Activity::Osd(Osd::Volume { pct: 0, muted: true }),
                Activity::Osd(Osd::Brightness { pct: 0 }),
                Activity::LowBattery { pct: 0 },
                Activity::Charging { pct: 100 },
                Activity::Ime(Ime::Hangul),
            ] {
                let mut a = Activities::new(true, 10.0);
                a.push(act, 0);
                cases.push(a);
            }
            cases.push(live());
            let mut modem = Activities::new(true, 10.0);
            modem.set_cell(Some(Cell { state: CellState::Idle, ..Cell::default() }));
            modem.toggle_cell(0);
            cases.push(modem);
            cases.push(Activities::new(true, 10.0));
            for a in &cases {
                for fonts in [Some(&mut empty), real.as_mut()].into_iter().flatten() {
                    let (pm, d) = frame(fonts, a, &st, scale, Lang::Ko);
                    let (x, _, w, h) = d.rect;
                    // nothing outside the pill and its shoulders
                    let lit_outside = (0..pm.height()).any(|py| {
                        (0..pm.width()).any(|px| {
                            let (fx, fy) = (px as f32, py as f32);
                            let inside = fx >= x - SHOULDER * scale - 1.0 && fx <= x + w + SHOULDER * scale + 1.0 && fy <= h + 1.0;
                            !inside && pm.pixel(px, py).unwrap().alpha() > 0
                        })
                    });
                    assert!(!lit_outside, "{:?} at {scale}", a.shown(&st));
                }
            }
        }
    }

    #[test]
    fn privacy_dots_sit_beside_the_notch_or_inside_a_wide_pill() {
        let mut fonts = Fonts::new(&[], &[]);
        let mut a = Activities::new(true, 10.0);
        a.set_privacy(Privacy { camera: true, mic: vec!["obs".into()] });
        let st = AppState::default();
        let (pm, d) = frame(&mut fonts, &a, &st, 1.25, Lang::En);
        let (x, _, w, _) = d.rect;
        let cy = (14.0 * 1.25) as u32;
        let right_of = |from: f32| (from as u32..pm.width()).map(|px| pm.pixel(px, cy).unwrap()).collect::<Vec<_>>();
        let beside = right_of(x + w + SHOULDER * 1.25);
        assert!(beside.iter().any(|p| p.green() > 150 && p.red() < 100), "a green dot right of the notch");
        assert!(beside.iter().any(|p| p.red() > 200 && p.green() > 100 && p.blue() < 60), "and an orange one");
        // a wide open pill: inside its top right corner
        let open = AppState { hovered: true, notes: vec![Note { id: 1, app: "a".into(), ..Note::default() }], ..AppState::default() };
        let mut pm = Pixmap::new(((460.0 + 2.0 * SHOULDER) * 1.25).ceil() as u32 + 4, 200).unwrap();
        let v = IslandView {
            state: &open,
            lang: Lang::En,
            w: 460.0 * 1.25,
            h: 150.0,
            compact_h: 35.0,
            open_h: 110.0,
            scale: 1.25,
            font_px: 13.0,
            now: 0,
            now_ms: 0,
            pointer: None,
            activities: &a,
        };
        let d = draw_island(&mut pm, &mut fonts, &v);
        let (x, _, w, _) = d.rect;
        let row: Vec<_> = ((x + w - 40.0) as u32..(x + w) as u32).map(|px| pm.pixel(px, 10).unwrap()).collect();
        assert!(row.iter().any(|p| p.green() > 150 && p.red() < 100), "the dots moved inside");
    }

    #[test]
    fn preview() {
        let Some(mut fonts) = testkit::system_fonts() else { return };
        let s = 1.25;
        let st = AppState::default();
        let mut shots: Vec<(&str, Activities, AppState, Lang)> = Vec::new();
        for (name, act, lang) in [
            ("osd-volume", Activity::Osd(Osd::Volume { pct: 62, muted: false }), Lang::Ko),
            ("osd-volume-muted", Activity::Osd(Osd::Volume { pct: 40, muted: true }), Lang::Ko),
            ("osd-brightness", Activity::Osd(Osd::Brightness { pct: 35 }), Lang::Ko),
            ("ime-hangul", Activity::Ime(Ime::Hangul), Lang::Ko),
            ("ime-en", Activity::Ime(Ime::Latin), Lang::Ko),
            ("charging", Activity::Charging { pct: 64 }, Lang::Ko),
            ("charging-en", Activity::Charging { pct: 100 }, Lang::En),
            ("low-battery", Activity::LowBattery { pct: 19 }, Lang::Ko),
        ] {
            let mut a = Activities::new(true, 10.0);
            a.push(act, 0);
            a.set_privacy(Privacy { camera: false, mic: if name == "osd-volume" { vec!["obs".into()] } else { vec![] } });
            shots.push((name, a, st.clone(), lang));
        }
        let mut ue = live();
        ue.set_privacy(Privacy { camera: true, mic: vec!["zoom".into()] });
        shots.push(("5g-compact", ue.clone(), st.clone(), Lang::Ko));
        shots.push(("5g-expanded", ue.clone(), AppState { hovered: true, ..AppState::default() }, Lang::Ko));
        shots.push(("5g-expanded-en", ue, AppState { hovered: true, ..AppState::default() }, Lang::En));
        let mut empty = Activities::new(true, 10.0);
        empty.ue(UeUpdate { running: true, baseline: true, ..UeUpdate::default() }, 0);
        shots.push(("5g-waiting", empty.clone(), st.clone(), Lang::Ko));
        shots.push(("5g-waiting-expanded", empty, AppState { hovered: true, ..AppState::default() }, Lang::Ko));
        let mut modem = Activities::new(true, 10.0);
        modem.set_cell(Some(Cell { state: CellState::Idle, quality: Some(0), ..Cell::default() }));
        modem.toggle_cell(0);
        shots.push(("cell-idle", modem.clone(), st.clone(), Lang::Ko));
        modem.set_cell(Some(Cell {
            state: CellState::Roaming,
            tech: Some(CellTech::Nr5g),
            operator: "Lab Mobile".into(),
            quality: Some(74),
            rsrp: Some(-96.0),
            sinr: Some(14.0),
            rsrq: Some(-9.0),
            pci: Some(16),
            arfcn: Some(641_280),
            tac: Some(2048),
        }));
        shots.push(("cell-registered", modem, st.clone(), Lang::En));
        for (name, a, st, lang) in shots {
            let (pm, _) = frame(&mut fonts, &a, &st, s, lang);
            testkit::shot(&format!("activity-{name}-1.25.png"), &on_bar(&pm, s));
        }
    }
}
