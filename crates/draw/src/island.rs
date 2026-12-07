//! The island: a black pill that grows from a compact strip (workspace dots, app, a status dot) into an open card
//! (app chip, title, the media line, workspace pills, play state), or into a column of notification cards: the banner
//! of new ones, or the whole list while hovered. The size comes from the caller's springs; the content cross-fades.

use crate::{Fonts, Rgba, Weight};
use island_core::{
    Note,
    i18n::{Key, Lang, t},
    island::{AppEvent, AppState, Feedback, Listing, Row, compact_pills},
};
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

const BG: Rgba = Rgba(0, 0, 0, 250);
const EDGE: Rgba = Rgba(255, 255, 255, 26);
const TEXT: Rgba = Rgba(255, 255, 255, 255);
const DIM: Rgba = Rgba(255, 255, 255, 150);
const FAINT: Rgba = Rgba(255, 255, 255, 60);
const GREEN: Rgba = Rgba(48, 209, 88, 255);
const ORANGE: Rgba = Rgba(255, 159, 10, 255);
const BLUE: Rgba = Rgba(10, 132, 255, 255);

/// What the status dot and the chip say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accent {
    Idle,
    Playing,
    Paused,
    Note,
    Feedback,
}

impl Accent {
    #[must_use]
    pub fn of(s: &AppState) -> Self {
        if s.feedback.is_some() {
            Self::Feedback
        } else if !s.fresh.is_empty() || s.unread > 0 {
            Self::Note
        } else {
            match &s.media {
                Some(m) if m.playing => Self::Playing,
                Some(_) => Self::Paused,
                None => Self::Idle,
            }
        }
    }

    fn color(self) -> Option<Rgba> {
        match self {
            Self::Idle => None,
            Self::Playing => Some(GREEN),
            Self::Paused => Some(DIM),
            Self::Note => Some(ORANGE),
            Self::Feedback => Some(BLUE),
        }
    }
}

/// One frame of the island. Sizes are physical pixels.
pub struct IslandView<'a> {
    pub state: &'a AppState,
    pub lang: Lang,
    /// The pill's current size (from the springs).
    pub w: f32,
    pub h: f32,
    /// The compact and open sizes, for the cross-fade.
    pub compact_h: f32,
    pub open_h: f32,
    /// 1.0 at 100 % display scale.
    pub scale: f32,
    /// The open card's text size at 100 %.
    pub font_px: f32,
    /// Unix seconds, for "3 min ago".
    pub now: i64,
    /// The pointer on the surface, for the card under it.
    pub pointer: Option<(f32, f32)>,
}

/// A rectangle: x, y, w, h.
pub type Rect = (f32, f32, f32, f32);

/// Where things landed in a frame: the pill, and what a click on it does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawn {
    pub rect: Rect,
    /// Clickable areas, innermost first (a close button before the card it sits on).
    pub targets: Vec<(Rect, AppEvent)>,
    /// The cards' column, where the wheel scrolls the list.
    pub list: Option<Rect>,
}

impl Drawn {
    /// What a click at (x, y) does, if it is on something.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<&AppEvent> {
        self.targets.iter().find(|(r, _)| inside(*r, x, y)).map(|t| &t.1)
    }
}

#[must_use]
pub fn inside((rx, ry, rw, rh): Rect, x: f32, y: f32) -> bool {
    x >= rx && x < rx + rw && y >= ry && y < ry + rh
}

// The open layout at 100 %: the chip row, the media line of the list, cards, the list's footer.
const HEAD: f32 = 42.0;
const MEDIA_ROW: f32 = 30.0;
const CARD: f32 = 60.0;
const CARD_SHORT: f32 = 46.0;
const GAP: f32 = 6.0;
const INSET: f32 = 12.0;
const MORE_ROW: f32 = 24.0;
const FOOT: f32 = 36.0;
const BOTTOM: f32 = 12.0;
/// The cards peeking out under a stack, and the head row of an unfolded one.
const STACK: f32 = 9.0;
const GROUP_HEAD: f32 = 26.0;

fn card_h(n: &Note) -> f32 {
    if n.body.trim().is_empty() { CARD_SHORT } else { CARD }
}

/// The open pill's height at 100 % for this state: `rows` (the plain card) when no notifications are on show.
#[must_use]
pub fn open_height(st: &AppState, rows: f32) -> f32 {
    let gaps = |n: usize| GAP * n.saturating_sub(1) as f32;
    match st.listing() {
        Listing::None => rows,
        Listing::Banner { notes, more } => HEAD + notes.iter().map(card_h).sum::<f32>() + gaps(notes.len()) + if more > 0 { MORE_ROW } else { 0.0 } + BOTTOM,
        Listing::Center { rows, .. } => HEAD + if st.media.is_some() { MEDIA_ROW } else { 0.0 } + rows.iter().map(row_h).sum::<f32>() + gaps(rows.len()) + FOOT,
    }
}

fn row_h(r: &Row) -> f32 {
    match r {
        Row::Note(n) => card_h(n),
        Row::Stack { newest, .. } => card_h(newest) + STACK,
        Row::Head { .. } => GROUP_HEAD,
    }
}

/// How far the notch's concave shoulders reach out on each side, at 100 %.
pub const SHOULDER: f32 = 9.0;

/// Draws the notch centred at the top of `pm` (cleared first): flush with the top edge, round at the bottom, with
/// concave shoulders that curve into the edge, so it reads as cut out of the screen over any menu bar colour.
/// Returns its body's rectangle (shoulders not included) and what can be clicked.
pub fn draw_island(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView) -> Drawn {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let (w, h) = (v.w.max(1.0), v.h.max(1.0));
    let x = ((pm.width() as f32 - w) / 2.0).round();
    let y = 0.0;
    let span = (v.open_h - v.compact_h).max(1.0);
    let open = ((h - v.compact_h) / span).clamp(0.0, 1.0);
    // tight corners while it sits in the menu bar (they meet the bar's bottom line), round ones as a card
    let r = ((8.0 + 16.0 * open) * v.scale).min(h / 2.0).min(w / 2.0);
    let sh = (SHOULDER * v.scale).min(h - r).max(0.0);
    if let Some(p) = notch(x, w, h, r, sh, true) {
        fill(pm, &p, BG);
    }
    // the faint rim only on the open card, over windows; in the bar it read as a grey halo
    if open > 0.0
        && let Some(p) = notch(x, w, h, r, sh, false)
    {
        stroke(pm, &p, EDGE.with_alpha(open), 1.0);
    }
    let compact_a = (1.0 - open * 2.5).clamp(0.0, 1.0);
    let open_a = ((open - 0.55) / 0.45).clamp(0.0, 1.0);
    if compact_a > 0.0 {
        compact(pm, fonts, v, (x, y, w, h), compact_a);
    }
    let mut drawn = Drawn { rect: (x, y, w, h), ..Drawn::default() };
    if open_a > 0.0 {
        match v.state.listing() {
            Listing::None => card(pm, fonts, v, (x, y, w, h), open_a),
            listing => notes(pm, fonts, v, (x, y, w, h), open_a, listing, &mut drawn),
        }
    }
    drawn
}

fn compact(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, (x, y, w, h): (f32, f32, f32, f32), a: f32) {
    let s = v.scale;
    let cy = y + h / 2.0;
    // workspace dots on the left: the active one wide
    let mut dx = x + 12.0 * s;
    for i in compact_pills(v.state.workspaces.len(), v.state.active_workspace) {
        let active = i == v.state.active_workspace;
        let dw = if active { 14.0 } else { 6.0 } * s;
        if let Some(p) = rrect(dx, cy - 3.0 * s, dw, 6.0 * s, 3.0 * s) {
            fill(pm, &p, (if active { TEXT } else { FAINT }).with_alpha(a));
        }
        dx += dw + 4.0 * s;
    }
    // the status dot on the right
    let accent = Accent::of(v.state);
    let right = x + w - 12.0 * s;
    if let Some(c) = accent.color()
        && let Some(p) = PathBuilder::from_circle(right - 3.5 * s, cy, 3.5 * s)
    {
        fill(pm, &p, c.with_alpha(a));
    }
    // the app between them
    let px = 12.0 * s;
    let label = if v.state.app.is_empty() { t(v.lang, Key::Desktop) } else { v.state.app.as_str() };
    let room = (right - 12.0 * s) - (dx + 6.0 * s);
    if room > px {
        let text = fonts.fit(label, px, Weight::Bold, room);
        let tw = fonts.measure(&text, px, Weight::Bold);
        let tx = (x + (w - tw) / 2.0).max(dx + 6.0 * s);
        fonts.draw(pm, &text, tx, baseline(cy, px), px, Weight::Bold, TEXT.with_alpha(a * 0.92));
    }
}

fn card(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, (x, y, w, h): (f32, f32, f32, f32), a: f32) {
    let st = v.state;
    let s = v.scale;
    let pad = 20.0 * s;
    let left = x + pad;
    let right = x + w - pad;
    let px = v.font_px * s;
    let accent = Accent::of(st);

    // row 1: the chip (feedback or the front app) and the workspace pills on the right
    chip_row(pm, fonts, v, left, right, y + 24.0 * s, &chip_text(v), accent, a);

    // row 2 and 3: what the island is about, then a detail line
    let (main, detail) = match &st.media {
        // the song on top, then who sings it (or the player's title when the track names no artist)
        Some(m) if m.title.trim().is_empty() => (m.artist.clone(), st.title.clone()),
        Some(m) => (m.title.clone(), if m.artist.trim().is_empty() { st.title.clone() } else { m.artist.clone() }),
        None => (st.title.clone(), t(v.lang, Key::Nothing).to_string()),
    };
    let media = st.media.is_some();
    let text_right = if media { right - 30.0 * s } else { right };
    let r2 = y + h * 0.56;
    let main = fonts.fit(island_core::text::one_line(&[main.as_str()]).as_str(), px * 1.1, Weight::Bold, text_right - left);
    fonts.draw(pm, &main, left, baseline(r2, px * 1.1), px * 1.1, Weight::Bold, TEXT.with_alpha(a));
    let r3 = y + h * 0.80;
    let detail = fonts.fit(island_core::text::one_line(&[detail.as_str()]).as_str(), px * 0.92, Weight::Regular, text_right - left);
    fonts.draw(pm, &detail, left, baseline(r3, px * 0.92), px * 0.92, Weight::Regular, DIM.with_alpha(a));

    // the play state on the right of the media rows
    if media && let Some(m) = &st.media {
        let cx = right - 10.0 * s;
        let cy = (r2 + r3) / 2.0;
        let icon = if m.playing { pause_icon(cx, cy, 8.0 * s) } else { play_icon(cx, cy, 8.0 * s) };
        if let Some(p) = icon {
            fill(pm, &p, TEXT.with_alpha(a));
        }
    }
}

fn chip_text(v: &IslandView) -> String {
    let st = v.state;
    match st.feedback {
        Some(Feedback::MediaToggle) => t(v.lang, Key::MediaToggle).to_string(),
        Some(Feedback::ControlCenter) => t(v.lang, Key::ControlCenter).to_string(),
        Some(Feedback::Workspace) => format!("{} {}", t(v.lang, Key::Workspace), st.workspaces.get(st.active_workspace).map_or("", String::as_str)),
        None if st.app.is_empty() => t(v.lang, Key::Desktop).to_string(),
        None => st.app.clone(),
    }
}

/// The chip on the left of the top row, the workspace pills on its right.
#[allow(clippy::too_many_arguments)]
fn chip_row(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, left: f32, right: f32, cy: f32, text: &str, accent: Accent, a: f32) {
    let s = v.scale;
    let px = v.font_px * s * 0.85;
    let pills_w = pills(pm, v.state, right, cy, s, a, false);
    let room = right - pills_w - 10.0 * s - left;
    let chip = fonts.fit(text, px, Weight::Bold, (room - 16.0 * s).max(0.0));
    let cw = fonts.measure(&chip, px, Weight::Bold) + 16.0 * s;
    if let Some(p) = rrect(left, cy - 10.0 * s, cw, 20.0 * s, 10.0 * s) {
        fill(pm, &p, accent.color().unwrap_or(FAINT).with_alpha(a * 0.28));
    }
    fonts.draw(pm, &chip, left + 8.0 * s, baseline(cy, px), px, Weight::Bold, TEXT.with_alpha(a));
}

/// The open island as a column of notification cards: the banner, or the list with its footer.
fn notes(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, (x, y, w, h): Rect, a: f32, listing: Listing, drawn: &mut Drawn) {
    let st = v.state;
    let s = v.scale;
    let px = v.font_px * s;
    let ko = v.lang == Lang::Ko;
    let (left, right) = (x + INSET * s, x + w - INSET * s);
    let fits = |bottom: f32| bottom <= y + h + 0.5; // the pill is still growing: only what is inside it
    let (rows, banner): (Vec<Row>, bool) = match &listing {
        Listing::Banner { notes, .. } => (notes.iter().map(Row::Note).collect(), true),
        Listing::Center { rows, .. } => (rows.clone(), false),
        Listing::None => return,
    };
    let (chip, accent) = if banner {
        let n = st.fresh.len();
        let label = t(v.lang, Key::Notification);
        (if n > 1 { format!("{label} {n}") } else { label.to_string() }, Accent::Note)
    } else {
        (chip_text(v), Accent::of(st))
    };
    chip_row(pm, fonts, v, x + 20.0 * s, x + w - 20.0 * s, y + 22.0 * s, &chip, accent, a);
    let mut cy = y + HEAD * s;

    // the song, on one line above the list
    if !banner && let Some(m) = &st.media {
        if fits(cy + MEDIA_ROW * s) {
            let mid = cy + MEDIA_ROW * s / 2.0 - 3.0 * s;
            let icon = if m.playing { pause_icon(left + 10.0 * s, mid, 5.5 * s) } else { play_icon(left + 10.0 * s, mid, 5.5 * s) };
            if let Some(p) = icon {
                fill(pm, &p, GREEN.with_alpha(a));
            }
            let line = fonts.fit(&m.line(), px * 0.92, Weight::Regular, right - left - 30.0 * s);
            fonts.draw(pm, &line, left + 24.0 * s, baseline(mid, px * 0.92), px * 0.92, Weight::Regular, DIM.with_alpha(a));
        }
        cy += MEDIA_ROW * s;
    }

    let top = cy;
    for row in &rows {
        let rh = row_h(row) * s;
        if fits(cy + rh) {
            let r = (left, cy, right - left, rh);
            match row {
                Row::Note(n) => note_card(pm, fonts, v, n, None, r, a, drawn),
                Row::Stack { app, newest, count } => {
                    // the two cards under the newest one peek out below it
                    let ch = card_h(newest) * s;
                    for (k, inset) in [(2.0, 18.0), (1.0, 9.0)] {
                        let peek = STACK * s * k / 2.0;
                        if let Some(p) = rrect(left + inset * s, cy + ch - 10.0 * s + peek, right - left - 2.0 * inset * s, 10.0 * s, 8.0 * s) {
                            fill(pm, &p, (if k > 1.5 { Rgba(14, 14, 14, 255) } else { Rgba(19, 19, 19, 255) }).with_alpha(a));
                        }
                    }
                    note_card(pm, fonts, v, newest, Some((app, *count)), (left, cy, right - left, ch), a, drawn);
                }
                Row::Head { app, count } => group_head(pm, fonts, v, app, *count, r, a, drawn),
            }
        }
        cy += rh + GAP * s;
    }
    cy -= GAP * s;
    drawn.list = Some((left, top, right - left, cy - top));

    match listing {
        Listing::Banner { more, .. } if more > 0 && fits(cy + MORE_ROW * s) => {
            let text = if ko { format!("+{more}개 더") } else { format!("+{more} more") };
            let tw = fonts.measure(&text, px * 0.85, Weight::Bold);
            fonts.draw(pm, &text, x + (w - tw) / 2.0, baseline(cy + MORE_ROW * s / 2.0 + 2.0 * s, px * 0.85), px * 0.85, Weight::Bold, DIM.with_alpha(a));
        }
        Listing::Center { above, below, total, .. } if fits(cy + FOOT * s - 6.0 * s) => {
            let mid = cy + FOOT * s / 2.0;
            let count = if ko { format!("알림 {total}개") } else { format!("{total} notifications") };
            let scrolled = match (above, below) {
                (0, 0) => String::new(),
                (_, 0) => {
                    if ko {
                        format!(" · 위로 {above}개")
                    } else {
                        format!(" · {above} above")
                    }
                }
                (_, b) => {
                    if ko {
                        format!(" · 아래로 {b}개 더")
                    } else {
                        format!(" · {b} more below")
                    }
                }
            };
            fonts.draw(pm, &format!("{count}{scrolled}"), left + 4.0 * s, baseline(mid, px * 0.85), px * 0.85, Weight::Regular, DIM.with_alpha(a));
            let label = if ko { "모두 지우기" } else { "Clear all" };
            let lw = fonts.measure(label, px * 0.85, Weight::Bold) + 20.0 * s;
            let r = (right - lw, mid - 11.0 * s, lw, 22.0 * s);
            let hot = v.pointer.is_some_and(|(px_, py_)| inside(r, px_, py_));
            if let Some(p) = rrect(r.0, r.1, r.2, r.3, 11.0 * s) {
                fill(pm, &p, TEXT.with_alpha(a * if hot { 0.22 } else { 0.12 }));
            }
            fonts.draw(pm, label, r.0 + 10.0 * s, baseline(mid, px * 0.85), px * 0.85, Weight::Bold, TEXT.with_alpha(a));
            drawn.targets.push((r, AppEvent::ClearNotes));
        }
        _ => {}
    }
}

/// The head of an unfolded stack: the app and its count, a fold button and a close button that clears the app.
#[allow(clippy::too_many_arguments)]
fn group_head(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, app: &str, count: usize, (x, y, w, h): Rect, a: f32, drawn: &mut Drawn) {
    let s = v.scale;
    let px = v.font_px * s;
    let ko = v.lang == Lang::Ko;
    let mid = y + h / 2.0;
    let name = if app.trim().is_empty() { t(v.lang, Key::Notification) } else { app };
    let label = format!("{name}  {count}");
    let label = fonts.fit(&label, px * 0.92, Weight::Bold, w * 0.6);
    fonts.draw(pm, &label, x + 4.0 * s, baseline(mid, px * 0.92), px * 0.92, Weight::Bold, TEXT.with_alpha(a));
    let close = (x + w - 22.0 * s, mid - 11.0 * s, 22.0 * s, 22.0 * s);
    close_button(pm, v, close, a);
    drawn.targets.push((close, AppEvent::ClearGroup { app: app.to_string() }));
    let fold = if ko { "접기" } else { "Show less" };
    let fw = fonts.measure(fold, px * 0.82, Weight::Bold) + 18.0 * s;
    let fr = (close.0 - 6.0 * s - fw, mid - 11.0 * s, fw, 22.0 * s);
    let hot = v.pointer.is_some_and(|(px_, py_)| inside(fr, px_, py_));
    if let Some(p) = rrect(fr.0, fr.1, fr.2, fr.3, 11.0 * s) {
        fill(pm, &p, TEXT.with_alpha(a * if hot { 0.22 } else { 0.12 }));
    }
    fonts.draw(pm, fold, fr.0 + 9.0 * s, baseline(mid, px * 0.82), px * 0.82, Weight::Bold, TEXT.with_alpha(a));
    drawn.targets.push((fr, AppEvent::ToggleGroup { app: app.to_string() }));
}

/// A round × in `r`, brighter under the pointer.
fn close_button(pm: &mut Pixmap, v: &IslandView, r: Rect, a: f32) {
    let s = v.scale;
    let (cx, cy, k) = (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0, 3.6 * s);
    let on = v.pointer.is_some_and(|(px_, py_)| inside(r, px_, py_));
    if let Some(p) = PathBuilder::from_circle(cx, cy, 9.0 * s) {
        fill(pm, &p, TEXT.with_alpha(a * if on { 0.35 } else { 0.18 }));
    }
    let mut b = PathBuilder::new();
    b.move_to(cx - k, cy - k);
    b.line_to(cx + k, cy + k);
    b.move_to(cx + k, cy - k);
    b.line_to(cx - k, cy + k);
    if let Some(p) = b.finish() {
        stroke(pm, &p, TEXT.with_alpha(a), 1.4 * s);
    }
}

/// One notification: the app and its age on top, the title, then the body; a close button while the pointer is on it.
/// `stack`: it is the newest of a folded stack (app, count): a click unfolds it and the close button clears the app.
#[allow(clippy::too_many_arguments)]
fn note_card(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, n: &Note, stack: Option<(&str, usize)>, r: Rect, a: f32, drawn: &mut Drawn) {
    let s = v.scale;
    let px = v.font_px * s;
    let (x, y, w, h) = r;
    let hot = v.pointer.is_some_and(|(px_, py_)| inside(r, px_, py_));
    if let Some(p) = rrect(x, y, w, h, 14.0 * s) {
        // opaque, so the cards of a stack hide under it
        fill(pm, &p, (if hot { Rgba(38, 38, 38, 255) } else { Rgba(24, 24, 24, 255) }).with_alpha(a));
    }
    let (l, rt) = (x + 12.0 * s, x + w - 12.0 * s);
    let small = px * 0.82;
    let line1 = y + 15.0 * s;
    // the close button takes the age's place under the pointer
    let close = (rt - 20.0 * s, line1 - 10.0 * s, 20.0 * s, 20.0 * s);
    let age_w = if hot {
        close_button(pm, v, close, a);
        let e = match stack {
            Some((app, _)) => AppEvent::ClearGroup { app: app.to_string() },
            None => AppEvent::NoteClosed { id: n.id },
        };
        drawn.targets.push((close, e));
        20.0 * s
    } else {
        let age = if n.at > 0 { crate::dashboard::ago(v.now, Some(n.at), v.lang) } else { String::new() };
        let aw = fonts.measure(&age, small, Weight::Regular);
        fonts.draw(pm, &age, rt - aw, baseline(line1, small), small, Weight::Regular, DIM.with_alpha(a * 0.8));
        aw
    };
    let app = if n.app.trim().is_empty() { t(v.lang, Key::Notification) } else { n.app.as_str() };
    // a stack says how many it holds next to the app
    let badge = stack.map(|(_, c)| c.to_string());
    let badge_w = badge.as_ref().map_or(0.0, |b| fonts.measure(b, small * 0.92, Weight::Bold) + 12.0 * s + 6.0 * s);
    let app = fonts.fit(app, small, Weight::Bold, (rt - l - age_w - badge_w - 10.0 * s).max(0.0));
    let end = fonts.draw(pm, &app, l, baseline(line1, small), small, Weight::Bold, DIM.with_alpha(a));
    if let Some(b) = badge {
        let bx = end + 6.0 * s;
        if let Some(p) = rrect(bx, line1 - 8.0 * s, badge_w - 6.0 * s, 16.0 * s, 8.0 * s) {
            fill(pm, &p, TEXT.with_alpha(a * 0.2));
        }
        fonts.draw(pm, &b, bx + 6.0 * s, baseline(line1, small * 0.92), small * 0.92, Weight::Bold, TEXT.with_alpha(a));
    }
    let title = if n.title.trim().is_empty() { n.body.as_str() } else { n.title.as_str() };
    let title = fonts.fit(&island_core::text::one_line(&[title]), px, Weight::Bold, rt - l);
    fonts.draw(pm, &title, l, baseline(y + 33.0 * s, px), px, Weight::Bold, TEXT.with_alpha(a));
    if !n.body.trim().is_empty() && !n.title.trim().is_empty() {
        let body = fonts.fit(&island_core::text::one_line(&[n.body.as_str()]), px * 0.92, Weight::Regular, rt - l);
        fonts.draw(pm, &body, l, baseline(y + 49.0 * s, px * 0.92), px * 0.92, Weight::Regular, DIM.with_alpha(a));
    }
    let e = match stack {
        Some((app, _)) => AppEvent::ToggleGroup { app: app.to_string() },
        None => AppEvent::NoteClicked { id: n.id },
    };
    drawn.targets.push((r, e));
}

/// The workspace pills, right-aligned at `right`; returns their width. `measure_only` draws nothing.
fn pills(pm: &mut Pixmap, st: &AppState, right: f32, cy: f32, s: f32, a: f32, measure_only: bool) -> f32 {
    let n = st.workspaces.len().min(9);
    if n <= 1 {
        return 0.0;
    }
    let (dot, wide, gap) = (6.0 * s, 16.0 * s, 4.0 * s);
    let total = wide + dot * (n - 1) as f32 + gap * (n - 1) as f32;
    if !measure_only {
        let mut x = right - total;
        for i in 0..n {
            let active = i == st.active_workspace;
            let dw = if active { wide } else { dot };
            if let Some(p) = rrect(x, cy - dot / 2.0, dw, dot, dot / 2.0) {
                fill(pm, &p, (if active { TEXT } else { FAINT }).with_alpha(a));
            }
            x += dw + gap;
        }
    }
    total
}

/// The baseline that centres a line of size `px` on `cy` (cap height about 0.7 em).
pub(crate) fn baseline(cy: f32, px: f32) -> f32 {
    cy + px * 0.32
}

/// The notch outline from the left shoulder's tip round to the right one's; `closed` adds the top edge.
fn notch(x: f32, w: f32, h: f32, r: f32, sh: f32, closed: bool) -> Option<Path> {
    let k = r * 0.447_715;
    let mut b = PathBuilder::new();
    b.move_to(x - sh, 0.0);
    let c = sh * 0.552; // circular quarters, so the shoulder meets the edge and the side without a kink
    b.cubic_to(x - sh + c, 0.0, x, sh - c, x, sh);
    b.line_to(x, h - r);
    b.cubic_to(x, h - k, x + k, h, x + r, h);
    b.line_to(x + w - r, h);
    b.cubic_to(x + w - k, h, x + w, h - k, x + w, h - r);
    b.line_to(x + w, sh);
    b.cubic_to(x + w, sh - c, x + w + sh - c, 0.0, x + w + sh, 0.0);
    if closed {
        b.close();
    }
    b.finish()
}

pub(crate) fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = r * 0.447_715; // 1 - kappa: control points of a circular quarter
    let mut b = PathBuilder::new();
    b.move_to(x + r, y);
    b.line_to(x + w - r, y);
    b.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    b.line_to(x + w, y + h - r);
    b.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    b.line_to(x + r, y + h);
    b.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    b.line_to(x, y + r);
    b.cubic_to(x, y + k, x + k, y, x + r, y);
    b.close();
    b.finish()
}

fn play_icon(cx: f32, cy: f32, r: f32) -> Option<Path> {
    let mut b = PathBuilder::new();
    b.move_to(cx - r * 0.55, cy - r);
    b.line_to(cx + r * 0.9, cy);
    b.line_to(cx - r * 0.55, cy + r);
    b.close();
    b.finish()
}

fn pause_icon(cx: f32, cy: f32, r: f32) -> Option<Path> {
    let mut b = PathBuilder::new();
    for x in [cx - r * 0.7, cx + r * 0.2] {
        b.push_rect(tiny_skia::Rect::from_xywh(x, cy - r, r * 0.5, r * 2.0)?);
    }
    b.finish()
}

pub(crate) fn fill(pm: &mut Pixmap, p: &Path, c: Rgba) {
    let mut paint = Paint::default();
    paint.set_color(c.skia());
    paint.anti_alias = true;
    pm.fill_path(p, &paint, FillRule::Winding, Transform::identity(), None);
}

pub(crate) fn stroke(pm: &mut Pixmap, p: &Path, c: Rgba, width: f32) {
    let mut paint = Paint::default();
    paint.set_color(c.skia());
    paint.anti_alias = true;
    pm.stroke_path(p, &paint, &Stroke { width, ..Stroke::default() }, Transform::identity(), None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use island_core::Media;

    fn view(state: &AppState, h: f32) -> IslandView<'_> {
        IslandView {
            state,
            lang: Lang::En,
            w: 200.0 + (h - 28.0) * 4.0,
            h,
            compact_h: 28.0,
            open_h: 88.0,
            scale: 1.0,
            font_px: 13.0,
            now: 1_000,
            pointer: None,
        }
    }

    fn note(id: u64, body: &str) -> Note {
        Note { id, app: format!("App{id}"), title: "done".into(), body: body.into(), at: 900 }
    }

    #[test]
    fn a_stack_unfolds_on_a_click_and_its_head_folds_it() {
        let slack = |id| Note { id, app: "Slack".into(), title: "hi".into(), body: "b".into(), at: 900 };
        let mut st = AppState { hovered: true, notes: vec![slack(3), note(2, ""), slack(1)], ..AppState::default() };
        assert_eq!(open_height(&st, 88.0), HEAD + CARD + STACK + CARD_SHORT + GAP + FOOT);
        let mut pm = Pixmap::new(480, 400).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let draw = |st: &AppState, pm: &mut Pixmap, fonts: &mut Fonts| {
            let mut v = view(st, open_height(st, 88.0));
            v.w = 460.0;
            draw_island(pm, fonts, &v)
        };
        let d = draw(&st, &mut pm, &mut fonts);
        assert_eq!(d.targets[0].1, AppEvent::ToggleGroup { app: "Slack".into() });
        st.expanded = Some("Slack".into());
        let d = draw(&st, &mut pm, &mut fonts);
        let events: Vec<&AppEvent> = d.targets.iter().map(|t| &t.1).collect();
        assert_eq!(events[..2], [&AppEvent::ClearGroup { app: "Slack".into() }, &AppEvent::ToggleGroup { app: "Slack".into() }]);
        assert!(events.contains(&&AppEvent::NoteClicked { id: 1 }));
    }

    #[test]
    fn the_notch_hangs_from_the_top_edge_with_shoulders() {
        let mut pm = Pixmap::new(480, 100).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let st = AppState::default();
        let (x, _, w, h) = draw_island(&mut pm, &mut fonts, &view(&st, 28.0)).rect;
        assert_eq!((x, w, h), (140.0, 200.0, 28.0));
        let px = |x: u32, y: u32| pm.pixel(x, y).unwrap().alpha();
        assert!(px(141, 0) > 240, "flat top: the corner touches the edge");
        assert!(px(136, 0) > 100, "the shoulder reaches out along the edge");
        assert_eq!(px(136, 6), 0, "and curves in below it");
        assert_eq!(px(130, 0), 0, "nothing past the shoulder");
        assert_eq!(px(141, 27), 0, "round bottom corner");
        assert!(px(240, 14) > 240, "solid middle");
        assert_eq!(px(240, 60), 0, "below the compact notch");
    }

    #[test]
    fn the_open_card_draws_without_fonts_and_with_every_kind_of_content() {
        let mut pm = Pixmap::new(480, 100).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let mut st = AppState { media: Some(Media { title: "Song".into(), artist: "Band".into(), playing: true }), ..AppState::default() };
        draw_island(&mut pm, &mut fonts, &view(&st, 88.0));
        st.unread = 1;
        st.feedback = Some(Feedback::Workspace);
        draw_island(&mut pm, &mut fonts, &view(&st, 88.0));
        assert_eq!(Accent::of(&st), Accent::Feedback);
        st.feedback = None;
        assert_eq!(Accent::of(&st), Accent::Note, "unread keeps the dot");
    }

    #[test]
    fn the_list_grows_with_its_cards_and_reports_where_they_are() {
        let mut st = AppState { hovered: true, notes: vec![note(1, "all 25 passed"), note(2, ""), note(3, "x")], ..AppState::default() };
        let h = open_height(&st, 88.0);
        assert_eq!(h, HEAD + CARD + CARD_SHORT + CARD + 2.0 * GAP + FOOT);
        st.media = Some(Media { title: "Song".into(), artist: String::new(), playing: false });
        assert_eq!(open_height(&st, 88.0), h + MEDIA_ROW);
        let h = open_height(&st, 88.0);
        let mut pm = Pixmap::new(480, h as u32 + 4).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let mut v = view(&st, h);
        v.w = 460.0;
        let d = draw_island(&mut pm, &mut fonts, &v);
        let events: Vec<&AppEvent> = d.targets.iter().map(|t| &t.1).collect();
        assert_eq!(events, [&AppEvent::NoteClicked { id: 1 }, &AppEvent::NoteClicked { id: 2 }, &AppEvent::NoteClicked { id: 3 }, &AppEvent::ClearNotes]);
        // the pointer on the second card brings out its close button, which wins over the card
        let (r, _) = d.targets[1];
        v.pointer = Some((r.0 + 20.0, r.1 + 20.0));
        let d = draw_island(&mut pm, &mut fonts, &v);
        assert_eq!(d.at(r.0 + 20.0, r.1 + 20.0), Some(&AppEvent::NoteClicked { id: 2 }));
        let close = d.targets.iter().find(|t| t.1 == AppEvent::NoteClosed { id: 2 }).expect("a close button").0;
        assert_eq!(d.at(close.0 + 5.0, close.1 + 5.0), Some(&AppEvent::NoteClosed { id: 2 }));
    }

    #[test]
    fn a_growing_pill_only_shows_the_cards_inside_it() {
        let st = AppState { hovered: true, notes: (1..=4).map(|i| note(i, "b")).collect(), ..AppState::default() };
        let mut pm = Pixmap::new(480, 400).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let mut v = view(&st, 130.0);
        v.w = 460.0;
        let d = draw_island(&mut pm, &mut fonts, &v);
        assert_eq!(d.targets.len(), 1);
    }
}
