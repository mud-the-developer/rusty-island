//! The launcher's and the Wi-Fi password prompt's pixels (milestone 4, W4 owns this file). Everything pub here is
//! exported from the crate root; only `linux/launcher.rs` and `linux/prompt.rs` call it.
//!
//! The launcher is a Raycast-like panel: a search field (caret, the input method's preedit underlined), a list of
//! rows grouped under section headers (app icons, colour emoji, command glyphs, a calculator card, kind badges, the
//! selected row lit), and a footer naming what Enter does. The panel floats on a soft shadow inside a transparent
//! margin, which is outside the input region. The prompt is an alert-style card with a masked field.

use crate::{
    Fonts, Rect, Rgba, Weight,
    dock::{chip, paint_icon},
    emoji,
    island::{EDGE, ORANGE, TEXT, baseline, fill, rrect, stroke},
};
use island_core::{
    i18n::Lang,
    launcher::{Action, Command, Entry, Kind},
};
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// The panel: graphite, solid (it sits over windows; its text keeps 7:1).
const PANEL: Rgba = Rgba(30, 30, 33, 255);
/// The selected row.
const SEL: Rgba = Rgba(54, 54, 59, 255);
/// Secondary text on the panel and on the selected row.
const SUB: Rgba = Rgba(170, 170, 178, 255);
const SUB_SEL: Rgba = Rgba(204, 204, 210, 255);
/// The placeholder: hint text, not content.
const HINT: Rgba = Rgba(122, 122, 130, 255);
/// Hairlines between the field, the list and the footer.
const LINE: Rgba = Rgba(255, 255, 255, 20);
/// Keycaps in the footer.
const CAP: Rgba = Rgba(255, 255, 255, 26);
const BLUE: Rgba = Rgba(10, 132, 255, 255);
const RED: Rgba = Rgba(255, 69, 58, 255);
const GREEN: Rgba = Rgba(48, 209, 88, 255);

/// Every text colour on the plate it is drawn on (R14).
#[cfg(test)]
pub(crate) const PAIRS: &[(Rgba, Rgba)] = &[(TEXT, PANEL), (TEXT, SEL), (SUB, PANEL), (SUB_SEL, SEL), (TEXT, FIELD)];

// The launcher's layout at 100 %.
/// The transparent margin the shadow falls into.
const MARGIN: f32 = 18.0;
const W: f32 = 640.0;
const SEARCH_H: f32 = 56.0;
const LIST_H: f32 = 356.0;
const FOOT_H: f32 = 36.0;
const RADIUS: f32 = 16.0;
const ROW_H: f32 = 40.0;
const CALC_H: f32 = 76.0;
const HEAD_H: f32 = 28.0;
/// Rows' inset from the panel's sides, and their text's from the row's.
const INSET: f32 = 8.0;
const ROW_PAD: f32 = 10.0;
const ICON: f32 = 24.0;
const QUERY_PX: f32 = 17.0;
const TITLE_PX: f32 = 14.0;
const SMALL_PX: f32 = 12.5;
const HEAD_PX: f32 = 11.5;

fn px(v: f32, s: f32) -> f32 {
    (v * s).round()
}

/// One launcher frame.
#[derive(Debug, Clone, Copy)]
pub struct LauncherView<'a> {
    pub query: &'a str,
    /// The input method's preedit (Hangul being composed), drawn after the query.
    pub preedit: &'a str,
    pub entries: &'a [Entry],
    pub selected: usize,
    /// The first list item shown (a header or a row, as the last frame returned it in [`LauncherDrawn::top`]).
    pub top: usize,
    pub scale: f32,
    pub lang: Lang,
}

/// Where things landed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LauncherDrawn {
    /// The rows shown, in physical px, with their index into `entries`.
    pub hits: Vec<(Rect, usize)>,
    /// The first list item shown: pass it back as [`LauncherView::top`] so the list scrolls only as needed.
    pub top: usize,
    /// The caret (after the preedit), for the input method's candidate window.
    pub caret: Rect,
    /// The panel: the input region.
    pub panel: Rect,
}

impl LauncherDrawn {
    /// The entry at (x, y), if any.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        self.hits.iter().find(|(r, _)| crate::inside(*r, x, y)).map(|h| h.1)
    }
}

/// The launcher's buffer size in physical px.
#[must_use]
pub fn launcher_size(scale: f32) -> (u32, u32) {
    let s = scale.max(0.1);
    let m = px(MARGIN, s);
    ((px(W, s) + 2.0 * m) as u32, (px(SEARCH_H, s) + px(LIST_H, s) + px(FOOT_H, s) + 2.0 * m) as u32)
}

/// The list's items: a header before each run of one kind, then its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Head(Kind),
    Row(usize),
}

fn items(entries: &[Entry]) -> Vec<Item> {
    let mut out = Vec::with_capacity(entries.len() + 6);
    for (i, e) in entries.iter().enumerate() {
        if i == 0 || entries[i - 1].kind != e.kind {
            out.push(Item::Head(e.kind));
        }
        out.push(Item::Row(i));
    }
    out
}

fn item_h(it: Item, entries: &[Entry], s: f32) -> f32 {
    match it {
        Item::Head(_) => px(HEAD_H, s),
        Item::Row(i) if entries[i].kind == Kind::Calc => px(CALC_H, s),
        Item::Row(_) => px(ROW_H, s),
    }
}

/// The first item to show so that the selected row is in view, moving as little as possible from `top`. A row's
/// header comes along when it fits.
fn scroll(items: &[Item], entries: &[Entry], selected: usize, top: usize, room: f32, s: f32) -> usize {
    let Some(sel) = items.iter().position(|it| *it == Item::Row(selected)) else { return 0 };
    let mut top = top.min(sel);
    if top == sel && sel > 0 && matches!(items[sel - 1], Item::Head(_)) {
        top = sel - 1;
    }
    let height = |a: usize, b: usize| items[a..=b].iter().map(|it| item_h(*it, entries, s)).sum::<f32>();
    while top < sel && height(top, sel) > room {
        top += 1;
    }
    top
}

/// Draws the launcher into `pm` (cleared first; sized by [`launcher_size`]).
pub fn draw_launcher(pm: &mut Pixmap, fonts: &mut Fonts, v: &LauncherView) -> LauncherDrawn {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let s = v.scale.max(0.1);
    let m = px(MARGIN, s);
    let (pw, ph) = (pm.width() as f32 - 2.0 * m, pm.height() as f32 - 2.0 * m);
    let panel = (m, m, pw, ph);
    let r = px(RADIUS, s);
    shadow(pm, panel, r, s);
    if let Some(p) = rrect(m, m, pw, ph, r) {
        fill(pm, &p, PANEL);
    }
    let sw = s.round().max(1.0);
    if let Some(p) = rrect(m + sw / 2.0, m + sw / 2.0, pw - sw, ph - sw, r - sw / 2.0) {
        stroke(pm, &p, EDGE, sw);
    }
    let ko = v.lang == Lang::Ko;
    let mut drawn = LauncherDrawn { panel, ..LauncherDrawn::default() };

    // the search field
    let search_h = px(SEARCH_H, s);
    let cy = m + search_h / 2.0;
    magnifier(pm, m + px(24.0, s), cy, s);
    let qpx = QUERY_PX * s;
    let tx = m + px(46.0, s);
    let room = pw - px(46.0 + 20.0, s);
    let base = baseline(cy, qpx);
    let caret_x = if v.query.is_empty() && v.preedit.is_empty() {
        let hint = if ko { "앱, 명령, 계산, 이모지 검색…" } else { "Search apps, commands, emoji, or calculate…" };
        fonts.draw(pm, &fonts.fit(hint, qpx, Weight::Regular, room), tx + px(6.0, s), base, qpx, Weight::Regular, HINT);
        tx
    } else {
        // the end stays in view: a long query loses its start
        let full = format!("{}{}", v.query, v.preedit);
        let shown_from = start_to_fit(fonts, &full, qpx, room);
        let q_len = v.query.len();
        let (q_part, pre_part) = if shown_from <= q_len { (&full[shown_from..q_len], v.preedit) } else { ("", &full[shown_from..]) };
        let x = fonts.draw(pm, q_part, tx, base, qpx, Weight::Regular, TEXT);
        let end = fonts.draw(pm, pre_part, x, base, qpx, Weight::Regular, TEXT);
        if !pre_part.is_empty() {
            fill_rect(pm, x, base + px(3.0, s), end - x, (1.5 * s).max(1.0), BLUE);
        }
        end
    };
    let caret_h = px(22.0, s);
    let caret = (caret_x.round() + px(1.0, s), cy - caret_h / 2.0, (2.0 * s).round().max(1.0), caret_h);
    if let Some(p) = rrect(caret.0, caret.1, caret.2, caret.3, caret.2 / 2.0) {
        fill(pm, &p, BLUE);
    }
    drawn.caret = caret;
    fill_rect(pm, m, m + search_h, pw, sw, LINE);

    // the list
    let list_top = m + search_h + sw;
    let list_h = px(LIST_H, s) - sw;
    let items = items(v.entries);
    if v.entries.is_empty() {
        let (t, sub) = if v.query.trim().is_empty() {
            (if ko { "입력해서 검색하세요" } else { "Type to search" }, "")
        } else if ko {
            ("결과 없음", "다른 이름이나 키워드로 찾아 보세요")
        } else {
            ("No Results", "Try another name or keyword")
        };
        let mid = list_top + list_h / 2.0;
        centered(fonts, pm, t, m + pw / 2.0, mid - px(8.0, s), TITLE_PX * s, Weight::Bold, TEXT);
        centered(fonts, pm, sub, m + pw / 2.0, mid + px(14.0, s), SMALL_PX * s, Weight::Regular, SUB);
    } else {
        let pad = px(6.0, s);
        let selected = v.selected.min(v.entries.len() - 1);
        let top = scroll(&items, v.entries, selected, v.top, list_h - 2.0 * pad, s);
        drawn.top = top;
        let mut y = list_top + pad;
        let bottom = list_top + list_h - pad;
        let (x0, rw) = (m + px(INSET, s), pw - 2.0 * px(INSET, s));
        for it in &items[top..] {
            let h = item_h(*it, v.entries, s);
            if y + h > bottom + 0.5 {
                break;
            }
            match *it {
                Item::Head(kind) => {
                    let hp = HEAD_PX * s;
                    fonts.draw(pm, kind.section(v.lang), x0 + px(ROW_PAD, s), y + h - px(9.0, s), hp, Weight::Bold, SUB);
                }
                Item::Row(i) => {
                    let rect = (x0, y, rw, h);
                    row(pm, fonts, &v.entries[i], rect, i == selected, v.lang, s);
                    drawn.hits.push((rect, i));
                }
            }
            y += h;
        }
    }

    // the footer
    let foot_top = m + ph - px(FOOT_H, s);
    fill_rect(pm, m, foot_top, pw, sw, LINE);
    let fcy = foot_top + px(FOOT_H, s) / 2.0;
    let spx = SMALL_PX * s;
    let left = m + px(16.0, s);
    let count = v.entries.len();
    let summary = match (count, ko) {
        (0, _) => String::new(),
        (n, true) => format!("결과 {n}개"),
        (1, false) => "1 result".into(),
        (n, false) => format!("{n} results"),
    };
    fonts.draw(pm, &summary, left, baseline(fcy, spx), spx, Weight::Regular, SUB);
    let mut right = m + pw - px(12.0, s);
    if let Some(e) = v.entries.get(v.selected.min(count.saturating_sub(1))).filter(|e| e.action != Action::None) {
        right = return_cap(pm, right, fcy, s);
        right = label_left(pm, fonts, e.verb(v.lang), right - px(6.0, s), fcy, spx, TEXT) - px(14.0, s);
    }
    let sections = items.iter().filter(|i| matches!(i, Item::Head(_))).count();
    if sections > 1 {
        if right < m + pw - px(20.0, s) {
            fill_rect(pm, right + px(6.0, s), fcy - px(7.0, s), sw, px(14.0, s), LINE);
        }
        right = keycap(pm, fonts, "Tab", right - px(6.0, s), fcy, s);
        label_left(pm, fonts, if ko { "다음 섹션" } else { "Next Section" }, right - px(6.0, s), fcy, spx, SUB);
    }
    drawn
}

/// One row: the lead (icon, emoji, glyph), the title with its subtitle after it, the kind's badge at the end.
fn row(pm: &mut Pixmap, fonts: &mut Fonts, e: &Entry, (x, y, w, h): Rect, selected: bool, lang: Lang, s: f32) {
    if selected && let Some(p) = rrect(x, y, w, h, px(9.0, s)) {
        fill(pm, &p, SEL);
    }
    if e.kind == Kind::Calc {
        return calc_card(pm, fonts, e, (x, y, w, h), selected, lang, s);
    }
    let cy = y + h / 2.0;
    let icon = px(ICON, s);
    let ix = x + px(ROW_PAD, s);
    lead(pm, fonts, e, ix, cy - icon / 2.0, icon, s);
    let tpx = TITLE_PX * s;
    let spx = SMALL_PX * s;
    let badge = e.kind.badge(lang);
    let bw = fonts.measure(badge, spx, Weight::Regular);
    let right = x + w - px(ROW_PAD + 2.0, s);
    let sub_c = if selected { SUB_SEL } else { SUB };
    fonts.draw(pm, badge, right - bw, baseline(cy, spx), spx, Weight::Regular, sub_c);
    let tx = ix + icon + px(12.0, s);
    let room = (right - bw - px(16.0, s) - tx).max(0.0);
    let title = fonts.fit(&e.title, tpx, Weight::Regular, room);
    let after = fonts.draw(pm, &title, tx, baseline(cy, tpx), tpx, Weight::Regular, TEXT);
    let gap = px(8.0, s);
    let sub_room = tx + room - after - gap;
    if !e.subtitle.is_empty() && sub_room > px(24.0, s) {
        let sub = fonts.fit(&e.subtitle, spx, Weight::Regular, sub_room);
        fonts.draw(pm, &sub, after + gap, baseline(cy, tpx), spx, Weight::Regular, sub_c);
    }
}

/// The calculator's card: the expression, an arrow, the result large; the error in place of the result.
fn calc_card(pm: &mut Pixmap, fonts: &mut Fonts, e: &Entry, (x, y, w, h): Rect, selected: bool, lang: Lang, s: f32) {
    let ko = lang == Lang::Ko;
    let half = w / 2.0;
    let cy = y + h / 2.0 - px(6.0, s);
    let cap_y = y + h - px(15.0, s);
    let room = half - px(48.0, s);
    let sub_c = if selected { SUB_SEL } else { SUB };
    let epx = 18.0 * s;
    let expr = fonts.fit(&e.subtitle, epx, Weight::Regular, room);
    centered(fonts, pm, &expr, x + half / 2.0, cy, epx, Weight::Regular, TEXT);
    centered(fonts, pm, if ko { "식" } else { "Expression" }, x + half / 2.0, cap_y, SMALL_PX * s, Weight::Regular, sub_c);
    arrow(pm, x + half, cy, s, sub_c);
    let ok = e.action != Action::None;
    let rpx = if ok { 24.0 * s } else { 17.0 * s };
    let result = fonts.fit(&e.title, rpx, Weight::Bold, room);
    centered(fonts, pm, &result, x + half + half / 2.0, cy, rpx, Weight::Bold, if ok { TEXT } else { RED });
    let cap = if ok {
        if ko { "결과" } else { "Result" }
    } else if ko {
        "오류"
    } else {
        "Error"
    };
    centered(fonts, pm, cap, x + half + half / 2.0, cap_y, SMALL_PX * s, Weight::Regular, sub_c);
}

/// A row's lead: the app's icon (or its letter chip), the emoji in colour, or the kind's glyph on a coloured square.
fn lead(pm: &mut Pixmap, fonts: &mut Fonts, e: &Entry, x: f32, y: f32, side: f32, s: f32) {
    match (&e.action, e.kind) {
        (Action::Launch(id), _) => match &e.icon {
            Some(i) => paint_icon(pm, i, x, y, side, 1.0),
            None => chip(pm, fonts, &e.title, x, y, side, tint(id)),
        },
        (Action::Copy(ch), Kind::Emoji) => {
            let epx = side * 0.86;
            let c = ch.chars().next().unwrap_or(' ');
            let w = emoji::color_advance(c, epx).unwrap_or(side);
            let cx = x + (side - w) / 2.0;
            if emoji::draw_color(pm, c, cx, y + side / 2.0 + epx * 0.34, epx).is_none() {
                fonts.draw(pm, ch, x, baseline(y + side / 2.0, epx), epx, Weight::Regular, TEXT);
            }
        }
        (Action::Command(c), _) => {
            let color = match c {
                Command::Lock => Rgba(99, 99, 104, 255),
                Command::Overview => BLUE,
                Command::ToggleDnd => Rgba(94, 92, 230, 255),
                Command::UeLogs(true) => GREEN,
                Command::UeLogs(false) => RED,
                Command::UeDashboard => BLUE,
                Command::Profile(p) => match p {
                    island_core::control::Profile::PowerSaver => Rgba(255, 179, 0, 255),
                    island_core::control::Profile::Balanced => Rgba(52, 199, 89, 255),
                    island_core::control::Profile::Performance => ORANGE,
                },
            };
            square(pm, x, y, side, color);
            glyph(pm, *c, x + side / 2.0, y + side / 2.0, side, color);
        }
        (_, Kind::Ssh) => {
            square(pm, x, y, side, Rgba(44, 44, 48, 255));
            if let Some(p) = rrect(x + 0.5, y + 0.5, side - 1.0, side - 1.0, side * 0.27) {
                stroke(pm, &p, EDGE, s.max(1.0));
            }
            let gp = side * 0.5;
            let w = fonts.measure(">_", gp, Weight::Bold);
            fonts.draw(pm, ">_", x + (side - w) / 2.0, baseline(y + side / 2.0, gp), gp, Weight::Bold, GREEN);
        }
        (_, Kind::Clip) => {
            square(pm, x, y, side, Rgba(72, 72, 78, 255));
            clipboard(pm, x + side / 2.0, y + side / 2.0, side, s);
        }
        _ => {
            square(pm, x, y, side, ORANGE);
            let gp = side * 0.62;
            let w = fonts.measure("=", gp, Weight::Bold);
            fonts.draw(pm, "=", x + (side - w) / 2.0, baseline(y + side / 2.0, gp), gp, Weight::Bold, TEXT);
        }
    }
}

/// An app's colour for its letter chip, the same for the same app (the island's palette for app squares).
fn tint(app: &str) -> Rgba {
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

fn square(pm: &mut Pixmap, x: f32, y: f32, side: f32, c: Rgba) {
    if let Some(p) = rrect(x, y, side, side, side * 0.27) {
        fill(pm, &p, c);
    }
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c.skia());
    p.anti_alias = true;
    p
}

fn line_stroke(w: f32) -> Stroke {
    Stroke { width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() }
}

fn fill_rect(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
    // on whole pixels: tiny-skia's anti-aliased rect fill trips over sub-pixel slivers
    if let Some(r) = tiny_skia::Rect::from_xywh(x.round(), y.round(), w.round().max(1.0), h.round().max(1.0)) {
        pm.fill_rect(r, &paint(c), Transform::identity(), None);
    }
}

/// A command's white glyph centred on (cx, cy) in a square of `side` coloured `bg`.
fn glyph(pm: &mut Pixmap, c: Command, cx: f32, cy: f32, side: f32, bg: Rgba) {
    let u = side / 24.0;
    let st = line_stroke(1.8 * u);
    match c {
        Command::Lock => {
            if let Some(p) = rrect(cx - 6.0 * u, cy - 1.5 * u, 12.0 * u, 9.0 * u, 2.0 * u) {
                fill(pm, &p, TEXT);
            }
            let mut b = PathBuilder::new();
            b.move_to(cx - 3.8 * u, cy - 1.5 * u);
            b.line_to(cx - 3.8 * u, cy - 4.0 * u);
            b.cubic_to(cx - 3.8 * u, cy - 9.0 * u, cx + 3.8 * u, cy - 9.0 * u, cx + 3.8 * u, cy - 4.0 * u);
            b.line_to(cx + 3.8 * u, cy - 1.5 * u);
            if let Some(p) = b.finish() {
                pm.stroke_path(&p, &paint(TEXT), &st, Transform::identity(), None);
            }
        }
        Command::Overview => {
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let (x, y) = (cx + dx * 3.6 * u - 3.0 * u, cy + dy * 3.6 * u - 3.0 * u);
                if let Some(p) = rrect(x, y, 6.0 * u, 6.0 * u, 1.6 * u) {
                    fill(pm, &p, TEXT);
                }
            }
        }
        Command::ToggleDnd => {
            if let Some(p) = PathBuilder::from_circle(cx, cy, 7.0 * u) {
                fill(pm, &p, TEXT);
            }
            if let Some(p) = PathBuilder::from_circle(cx + 3.6 * u, cy - 3.0 * u, 6.2 * u) {
                fill(pm, &p, bg);
            }
        }
        Command::UeLogs(_) | Command::UeDashboard => {
            for (i, hh) in [4.0, 7.0, 10.0, 13.0].into_iter().enumerate() {
                let x = cx - 7.0 * u + i as f32 * 4.0 * u;
                if let Some(p) = rrect(x, cy + 6.5 * u - hh * u, 2.6 * u, hh * u, 1.0 * u) {
                    fill(pm, &p, TEXT);
                }
            }
        }
        Command::Profile(_) => {
            let mut b = PathBuilder::new();
            b.move_to(cx + 1.5 * u, cy - 8.5 * u);
            b.line_to(cx - 5.5 * u, cy + 1.5 * u);
            b.line_to(cx - 0.5 * u, cy + 1.5 * u);
            b.line_to(cx - 1.5 * u, cy + 8.5 * u);
            b.line_to(cx + 5.5 * u, cy - 1.5 * u);
            b.line_to(cx + 0.5 * u, cy - 1.5 * u);
            b.close();
            if let Some(p) = b.finish() {
                fill(pm, &p, TEXT);
            }
        }
    }
}

/// A clipboard: a board with its clip.
fn clipboard(pm: &mut Pixmap, cx: f32, cy: f32, side: f32, s: f32) {
    let u = side / 24.0;
    if let Some(p) = rrect(cx - 6.0 * u, cy - 6.5 * u, 12.0 * u, 15.0 * u, 2.2 * u) {
        pm.stroke_path(&p, &paint(TEXT), &line_stroke(1.7 * u), Transform::identity(), None);
    }
    if let Some(p) = rrect(cx - 3.2 * u, cy - 8.5 * u, 6.4 * u, 4.0 * u, 1.4 * u) {
        fill(pm, &p, TEXT);
    }
    for (i, w) in [6.0, 4.0].into_iter().enumerate() {
        fill_rect(pm, cx - 3.0 * u, cy + (0.5 + i as f32 * 3.2) * u, w * u, (1.4 * u).max(s * 0.8), TEXT);
    }
}

/// The search field's magnifier.
fn magnifier(pm: &mut Pixmap, cx: f32, cy: f32, s: f32) {
    let st = line_stroke(2.0 * s);
    if let Some(p) = PathBuilder::from_circle(cx - 1.5 * s, cy - 1.5 * s, 6.5 * s) {
        pm.stroke_path(&p, &paint(SUB), &st, Transform::identity(), None);
    }
    let mut b = PathBuilder::new();
    b.move_to(cx + 3.4 * s, cy + 3.4 * s);
    b.line_to(cx + 8.0 * s, cy + 8.0 * s);
    if let Some(p) = b.finish() {
        pm.stroke_path(&p, &paint(SUB), &st, Transform::identity(), None);
    }
}

/// A right arrow centred on (cx, cy).
fn arrow(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba) {
    let mut b = PathBuilder::new();
    b.move_to(cx - 9.0 * s, cy);
    b.line_to(cx + 9.0 * s, cy);
    b.move_to(cx + 3.5 * s, cy - 5.5 * s);
    b.line_to(cx + 9.0 * s, cy);
    b.line_to(cx + 3.5 * s, cy + 5.5 * s);
    if let Some(p) = b.finish() {
        pm.stroke_path(&p, &paint(c), &line_stroke(1.8 * s), Transform::identity(), None);
    }
}

/// A keycap with `label` ending at `right`; returns its left edge.
fn keycap(pm: &mut Pixmap, fonts: &mut Fonts, label: &str, right: f32, cy: f32, s: f32) -> f32 {
    let kp = 11.0 * s;
    let w = fonts.measure(label, kp, Weight::Bold) + px(12.0, s);
    let h = px(20.0, s);
    let x = right - w;
    if let Some(p) = rrect(x, cy - h / 2.0, w, h, px(5.0, s)) {
        fill(pm, &p, CAP);
    }
    fonts.draw(pm, label, x + px(6.0, s), baseline(cy, kp), kp, Weight::Bold, SUB_SEL);
    x
}

/// The Return keycap (a drawn ↵) ending at `right`; returns its left edge.
fn return_cap(pm: &mut Pixmap, right: f32, cy: f32, s: f32) -> f32 {
    let (w, h) = (px(24.0, s), px(20.0, s));
    let x = right - w;
    if let Some(p) = rrect(x, cy - h / 2.0, w, h, px(5.0, s)) {
        fill(pm, &p, CAP);
    }
    let (ax, ay) = (x + w / 2.0, cy);
    let mut b = PathBuilder::new();
    b.move_to(ax + 4.5 * s, ay - 4.5 * s);
    b.line_to(ax + 4.5 * s, ay + 1.0 * s);
    b.line_to(ax - 4.5 * s, ay + 1.0 * s);
    b.move_to(ax - 1.5 * s, ay - 2.0 * s);
    b.line_to(ax - 4.5 * s, ay + 1.0 * s);
    b.line_to(ax - 1.5 * s, ay + 4.0 * s);
    if let Some(p) = b.finish() {
        pm.stroke_path(&p, &paint(SUB_SEL), &line_stroke(1.5 * s), Transform::identity(), None);
    }
    x
}

/// `text` ending at `right`; returns where it starts.
fn label_left(pm: &mut Pixmap, fonts: &mut Fonts, text: &str, right: f32, cy: f32, tpx: f32, c: Rgba) -> f32 {
    let w = fonts.measure(text, tpx, Weight::Regular);
    fonts.draw(pm, text, right - w, baseline(cy, tpx), tpx, Weight::Regular, c);
    right - w
}

#[allow(clippy::too_many_arguments)]
fn centered(fonts: &mut Fonts, pm: &mut Pixmap, text: &str, cx: f32, cy: f32, tpx: f32, w: Weight, c: Rgba) {
    let tw = fonts.measure(text, tpx, w);
    fonts.draw(pm, text, (cx - tw / 2.0).round(), baseline(cy, tpx), tpx, w, c);
}

/// The byte index from which `text` fits in `room` px (0 when all of it does), on a character boundary.
fn start_to_fit(fonts: &Fonts, text: &str, tpx: f32, room: f32) -> usize {
    let mut start = 0;
    while start < text.len() && fonts.measure(&text[start..], tpx, Weight::Regular) > room {
        start += text[start..].chars().next().map_or(1, char::len_utf8);
    }
    start
}

/// A soft shadow under the panel: rounded rects growing outwards, fainter as they go, a little lower than it.
fn shadow(pm: &mut Pixmap, (x, y, w, h): Rect, r: f32, s: f32) {
    let steps = 10;
    let spread = px(MARGIN, s) * 0.85;
    let drop = px(4.0, s);
    for i in (1..=steps).rev() {
        let t = i as f32 / steps as f32;
        let g = spread * t;
        let a = (1.0 - t).powi(2) * 0.09 + 0.004;
        if let Some(p) = rrect(x - g, y - g + drop * t.sqrt(), w + 2.0 * g, h + 2.0 * g, r + g) {
            fill(pm, &p, Rgba(0, 0, 0, 255).with_alpha(a));
        }
    }
}

// The password prompt's layout at 100 %.
const P_W: f32 = 320.0;
const P_H: f32 = 246.0;
const P_PAD: f32 = 20.0;
const FIELD_H: f32 = 38.0;
const BUTTON_H: f32 = 36.0;
/// The password field.
const FIELD: Rgba = Rgba(20, 20, 22, 255);

/// One prompt frame.
#[derive(Debug, Clone, Copy)]
pub struct PromptView<'a> {
    pub ssid: &'a str,
    /// How many characters are typed (drawn as dots).
    pub chars: usize,
    /// Enter was pressed with too short a password: the hint turns red.
    pub short: bool,
    pub scale: f32,
    pub lang: Lang,
}

/// Where the prompt's buttons landed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PromptDrawn {
    pub cancel: Rect,
    pub join: Rect,
    /// The card: the input region.
    pub panel: Rect,
}

/// The shortest WPA passphrase.
pub const PSK_MIN: usize = 8;

/// The password prompt's buffer size in physical px.
#[must_use]
pub fn prompt_size(scale: f32) -> (u32, u32) {
    let s = scale.max(0.1);
    let m = px(MARGIN, s);
    ((px(P_W, s) + 2.0 * m) as u32, (px(P_H, s) + 2.0 * m) as u32)
}

/// Draws the prompt (cleared first; sized by [`prompt_size`]).
pub fn draw_prompt(pm: &mut Pixmap, fonts: &mut Fonts, v: &PromptView) -> PromptDrawn {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let s = v.scale.max(0.1);
    let ko = v.lang == Lang::Ko;
    let m = px(MARGIN, s);
    let (pw, ph) = (pm.width() as f32 - 2.0 * m, pm.height() as f32 - 2.0 * m);
    let r = px(RADIUS, s);
    shadow(pm, (m, m, pw, ph), r, s);
    if let Some(p) = rrect(m, m, pw, ph, r) {
        fill(pm, &p, PANEL);
    }
    let sw = s.round().max(1.0);
    if let Some(p) = rrect(m + sw / 2.0, m + sw / 2.0, pw - sw, ph - sw, r - sw / 2.0) {
        stroke(pm, &p, EDGE, sw);
    }
    let cx = m + pw / 2.0;
    let pad = px(P_PAD, s);
    let mut y = m + pad;
    // the Wi-Fi glyph on a blue disc
    let disc = px(40.0, s);
    if let Some(p) = PathBuilder::from_circle(cx, y + disc / 2.0, disc / 2.0) {
        fill(pm, &p, BLUE);
    }
    wifi(pm, cx, y + disc / 2.0 + px(6.0, s), s);
    y += disc + px(14.0, s);
    let tpx = 15.5 * s;
    centered(fonts, pm, if ko { "Wi-Fi 암호" } else { "Wi-Fi Password" }, cx, y + px(9.0, s), tpx, Weight::Bold, TEXT);
    y += px(24.0, s);
    let spx = SMALL_PX * s;
    let name = fonts.fit(v.ssid, spx, Weight::Bold, pw - 2.0 * pad - px(120.0, s));
    let body = if ko { format!("“{name}”의 암호를 입력하세요") } else { format!("Enter the password for “{name}”") };
    let body = fonts.fit(&body, spx, Weight::Regular, pw - 2.0 * pad);
    centered(fonts, pm, &body, cx, y + px(8.0, s), spx, Weight::Regular, SUB);
    y += px(26.0, s);
    // the field: a dot per character, the caret after them
    let (fx, fw, fh) = (m + pad, pw - 2.0 * pad, px(FIELD_H, s));
    if let Some(p) = rrect(fx, y, fw, fh, px(9.0, s)) {
        fill(pm, &p, FIELD);
    }
    if let Some(p) = rrect(fx + sw / 2.0, y + sw / 2.0, fw - sw, fh - sw, px(9.0, s) - sw / 2.0) {
        stroke(pm, &p, if v.short { RED } else { BLUE }, sw * 1.5);
    }
    let fcy = y + fh / 2.0;
    let step = px(11.0, s);
    let max_dots = ((fw - px(28.0, s)) / step).floor().max(1.0) as usize;
    let dots = v.chars.min(max_dots);
    let mut x = fx + px(14.0, s);
    for _ in 0..dots {
        if let Some(p) = PathBuilder::from_circle(x + step / 2.0 - px(1.0, s), fcy, 3.4 * s) {
            fill(pm, &p, TEXT);
        }
        x += step;
    }
    if v.chars == 0 {
        let hint = if ko { "암호" } else { "Password" };
        fonts.draw(pm, hint, x, baseline(fcy, 14.0 * s), 14.0 * s, Weight::Regular, HINT);
    }
    let ch = px(20.0, s);
    if let Some(p) = rrect(x.round(), fcy - ch / 2.0, (2.0 * s).round().max(1.0), ch, s) {
        fill(pm, &p, BLUE);
    }
    y += fh + px(6.0, s);
    let need = if ko { format!("{PSK_MIN}자 이상") } else { format!("At least {PSK_MIN} characters") };
    let hint_c = if v.short { RED } else { SUB };
    fonts.draw(pm, &need, fx + px(4.0, s), y + px(12.0, s), SMALL_PX * s * 0.92, Weight::Regular, hint_c);
    // the buttons
    let by = m + ph - pad - px(BUTTON_H, s);
    let gap = px(10.0, s);
    let bw = (fw - gap) / 2.0;
    let bh = px(BUTTON_H, s);
    let cancel = (fx, by, bw, bh);
    let join = (fx + bw + gap, by, bw, bh);
    let ready = v.chars >= PSK_MIN;
    for (rect, label, bg, fg) in [
        (cancel, if ko { "취소" } else { "Cancel" }, SEL, TEXT),
        (join, if ko { "연결" } else { "Join" }, if ready { BLUE } else { Rgba(10, 132, 255, 110) }, if ready { TEXT } else { TEXT.with_alpha(0.6) }),
    ] {
        if let Some(p) = rrect(rect.0, rect.1, rect.2, rect.3, px(10.0, s)) {
            fill(pm, &p, bg);
        }
        centered(fonts, pm, label, rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0, 14.0 * s, Weight::Bold, fg);
    }
    PromptDrawn { cancel, join, panel: (m, m, pw, ph) }
}

/// The Wi-Fi fan: three arcs over a dot, its centre (the dot) at (cx, cy).
fn wifi(pm: &mut Pixmap, cx: f32, cy: f32, s: f32) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, 1.9 * s) {
        fill(pm, &p, TEXT);
    }
    for r in [5.5, 9.5, 13.5] {
        let r = r * s;
        // a 90° arc opening upwards: from 225° to 315°
        let (a0, a1) = (225f32.to_radians(), 315f32.to_radians());
        let k = 4.0 / 3.0 * ((a1 - a0) / 4.0).tan();
        let (x0, y0) = (cx + r * a0.cos(), cy + r * a0.sin());
        let (x1, y1) = (cx + r * a1.cos(), cy + r * a1.sin());
        let mut b = PathBuilder::new();
        b.move_to(x0, y0);
        b.cubic_to(x0 - k * r * a0.sin(), y0 + k * r * a0.cos(), x1 + k * r * a1.sin(), y1 - k * r * a1.cos(), x1, y1);
        if let Some(p) = b.finish() {
            pm.stroke_path(&p, &paint(TEXT), &line_stroke(2.0 * s), Transform::identity(), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{self, contrast};
    use island_core::launcher::{History, Sources, search};

    fn fonts() -> Option<Fonts> {
        let mut f = testkit::system_fonts()?;
        if let Some(spec) = crate::emoji::tests::spec() {
            f.set_emoji(&spec);
        }
        Some(f)
    }

    fn entry(kind: Kind, title: &str, action: Action) -> Entry {
        Entry { kind, title: title.into(), subtitle: String::new(), action, icon: None }
    }

    fn sources() -> Sources {
        let app = |id: &str, name: &str, generic: &str| island_core::launcher::App {
            id: id.into(),
            name: name.into(),
            generic: generic.into(),
            ..Default::default()
        };
        Sources {
            apps: vec![
                app("firefox", "Firefox", "Web Browser"),
                app("thunar", "Thunar File Manager", "File Manager"),
                app("org.kde.filelight", "Filelight", "Disk Usage Analyzer"),
                app("kitty", "kitty", "Terminal emulator"),
                app("fish", "fish", "Friendly Interactive Shell"),
            ],
            clips: vec![
                island_core::launcher::Clip { line: "9\tssh-ed25519 AAAAC3Nza… mud@x13s".into(), preview: "ssh-ed25519 AAAAC3Nza… mud@x13s".into() },
                island_core::launcher::Clip {
                    line: "8\t회의록: 5G 측정 결과 정리 🎉".into(), preview: "회의록: 5G 측정 결과 정리 🎉".into()
                },
                island_core::launcher::Clip { line: "7\thttps://github.com/mud".into(), preview: "https://github.com/mud".into() },
            ],
            hosts: vec!["fileserver".into(), "x13s".into(), "lab-gpu".into()],
            dnd: false,
        }
    }

    #[test]
    fn launcher_text_keeps_seven_to_one() {
        for (fg, bg) in PAIRS {
            assert!(contrast(*fg, *bg) >= 7.0, "{fg:?} on {bg:?}: {:.2}", contrast(*fg, *bg));
        }
    }

    #[test]
    fn the_list_scrolls_only_as_far_as_the_selection_needs() {
        let entries: Vec<Entry> = (0..30).map(|i| entry(if i < 10 { Kind::App } else { Kind::Emoji }, &format!("e{i}"), Action::None)).collect();
        let it = items(&entries);
        assert_eq!(it.len(), 32, "two headers");
        let room = 300.0;
        assert_eq!(scroll(&it, &entries, 0, 0, room, 1.0), 0);
        assert_eq!(scroll(&it, &entries, 5, 0, room, 1.0), 0, "the header and 6 rows of 40 fit in 300");
        assert_eq!(scroll(&it, &entries, 6, 0, room, 1.0), 1, "the 7th does not");
        let t = scroll(&it, &entries, 12, 0, room, 1.0);
        let height: f32 = it[t..=it.iter().position(|i| *i == Item::Row(12)).unwrap()].iter().map(|i| item_h(*i, &entries, 1.0)).sum();
        assert!(height <= room && t > 0);
        assert_eq!(scroll(&it, &entries, 12, t, room, 1.0), t, "a visible selection does not move the list");
        assert_eq!(scroll(&it, &entries, 10, t, room, 1.0), t.min(11), "going up shows the row's header with it");
        assert_eq!(scroll(&it, &entries, 0, t, room, 1.0), 0);
    }

    #[test]
    fn rows_are_hit_where_they_are_drawn() {
        let mut fonts = Fonts::new(&[], &[]);
        let (w, h) = launcher_size(1.25);
        let mut pm = Pixmap::new(w, h).unwrap();
        let entries: Vec<Entry> = (0..20).map(|i| entry(Kind::App, &format!("app {i}"), Action::Launch(format!("a{i}")))).collect();
        let v = LauncherView { query: "a", preedit: "", entries: &entries, selected: 15, top: 0, scale: 1.25, lang: Lang::En };
        let d = draw_launcher(&mut pm, &mut fonts, &v);
        assert!(d.hits.iter().any(|h| h.1 == 15), "the selection is shown");
        assert!(d.hits.iter().all(|(r, _)| r.1 >= d.panel.1 && r.1 + r.3 <= d.panel.1 + d.panel.3));
        let (r, i) = d.hits[2];
        assert_eq!(d.at(r.0 + 5.0, r.1 + r.3 / 2.0), Some(i));
        assert_eq!(d.at(1.0, 1.0), None, "the shadow margin is no row");
        assert!(d.caret.0 > d.panel.0 && d.caret.1 > d.panel.1);
    }

    fn shot(name: &str, query: &str, preedit: &str, lang: Lang) {
        let Some(mut fonts) = fonts() else { return };
        let s = 1.25;
        let mut history = History::default();
        history.used("app:kitty");
        history.used("app:firefox");
        let entries = search(&format!("{query}{preedit}"), &sources(), &history, lang);
        let (w, h) = launcher_size(s);
        let mut pm = Pixmap::new(w, h).unwrap();
        let v = LauncherView { query, preedit, entries: &entries, selected: 0, top: 0, scale: s, lang };
        draw_launcher(&mut pm, &mut fonts, &v);
        testkit::shot(name, &pm);
    }

    #[test]
    fn previews() {
        shot("launcher-empty.png", "", "", Lang::Ko);
        shot("launcher-fi.png", "fi", "", Lang::En);
        shot("launcher-calc.png", "=2^10", "", Lang::En);
        shot("launcher-emoji.png", "웃음", "", Lang::Ko);
        shot("launcher-preedit.png", "웃", "음", Lang::Ko);
        shot("launcher-none.png", "qqqzzz", "", Lang::En);
        let Some(mut fonts) = fonts() else { return };
        let (w, h) = prompt_size(1.25);
        let mut pm = Pixmap::new(w, h).unwrap();
        draw_prompt(&mut pm, &mut fonts, &PromptView { ssid: "KT_GiGA_5G_Wave2", chars: 6, short: false, scale: 1.25, lang: Lang::Ko });
        testkit::shot("prompt.png", &pm);
        draw_prompt(&mut pm, &mut fonts, &PromptView { ssid: "eduroam", chars: 3, short: true, scale: 1.25, lang: Lang::En });
        testkit::shot("prompt-short.png", &pm);
    }

    #[test]
    fn the_prompt_has_its_buttons_inside_the_card() {
        let (w, h) = prompt_size(1.25);
        let mut pm = Pixmap::new(w, h).unwrap();
        let d = draw_prompt(&mut pm, &mut Fonts::new(&[], &[]), &PromptView { ssid: "x", chars: 9, short: false, scale: 1.25, lang: Lang::En });
        let inside = |r: Rect| r.0 >= d.panel.0 && r.1 >= d.panel.1 && r.0 + r.2 <= d.panel.0 + d.panel.2 && r.1 + r.3 <= d.panel.1 + d.panel.3;
        assert!(inside(d.cancel) && inside(d.join) && d.cancel.0 + d.cancel.2 < d.join.0);
        // the join button is the accent blue once the password is long enough
        let c = pm.pixel((d.join.0 + 6.0) as u32, (d.join.1 + d.join.3 / 2.0) as u32).unwrap();
        assert_eq!((c.red(), c.green(), c.blue()), (10, 132, 255));
    }
}
