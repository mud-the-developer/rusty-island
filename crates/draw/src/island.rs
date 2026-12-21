//! The island: a black pill that grows from a compact strip (workspace dots, app, a status dot) into an open card
//! (app chip, title, the media line, workspace pills, play state), or into a column of notification cards: the banner
//! of new ones, or the whole list while hovered. The size comes from the caller's springs; the content cross-fades.

use crate::{Fonts, Rgba, Weight};
use island_core::{
    Icon, Media, Note,
    i18n::{Key, Lang, t},
    island::{AppEvent, AppState, Feedback, Listing, Row, compact_pills},
};
use tiny_skia::{FillRule, FilterQuality, Paint, Path, PathBuilder, Pattern, Pixmap, PixmapPaint, PixmapRef, SpreadMode, Stroke, Transform};

const BG: Rgba = Rgba(0, 0, 0, 250);
const EDGE: Rgba = Rgba(255, 255, 255, 26);
const TEXT: Rgba = Rgba(255, 255, 255, 255);
const DIM: Rgba = Rgba(255, 255, 255, 150);
const FAINT: Rgba = Rgba(255, 255, 255, 60);
const GREEN: Rgba = Rgba(48, 209, 88, 255);
const ORANGE: Rgba = Rgba(255, 159, 10, 255);
const BLUE: Rgba = Rgba(10, 132, 255, 255);
const MOON: Rgba = Rgba(175, 160, 255, 255);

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
    /// Unix milliseconds, for the track's progress and the level bars.
    pub now_ms: i64,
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

// The open layout at 100 %: the list's title row (in the notch's own strip), the banner's top margin, cards, the
// media card, the "more below" hint.
const HEAD: f32 = 42.0;
const BANNER_TOP: f32 = 34.0;
const CARD: f32 = 62.0;
const CARD_SHORT: f32 = 48.0;
const MEDIA_CARD: f32 = 56.0;
/// The open player: cover, title, progress and buttons.
pub const PLAYER: f32 = 174.0;
const GAP: f32 = 6.0;
const INSET: f32 = 12.0;
const MORE_ROW: f32 = 26.0;
const BOTTOM: f32 = 12.0;
/// The cards peeking out under a stack, and the head row of an unfolded one.
const STACK: f32 = 9.0;
const GROUP_HEAD: f32 = 30.0;
/// The app's square on a card.
const ICON: f32 = 30.0;
const CARD_BG: Rgba = Rgba(26, 26, 28, 255);
const CARD_HOT: Rgba = Rgba(40, 40, 43, 255);

fn card_h(n: &Note) -> f32 {
    if n.body.trim().is_empty() { CARD_SHORT } else { CARD }
}

/// The open pill's height at 100 % for this state: `rows` (the plain card) when no notifications are on show.
#[must_use]
pub fn open_height(st: &AppState, rows: f32) -> f32 {
    let gaps = |n: usize| GAP * n as f32;
    match st.listing() {
        Listing::None if shows_player(st) => PLAYER,
        Listing::None => rows,
        Listing::Banner { notes, more } => {
            BANNER_TOP + notes.iter().map(card_h).sum::<f32>() + gaps(notes.len().saturating_sub(1)) + if more > 0 { MORE_ROW } else { 0.0 } + BOTTOM
        }
        Listing::Center { rows, below, .. } => {
            let media = if st.media.is_some() { MEDIA_CARD + GAP } else { 0.0 };
            HEAD + media + rows.iter().map(row_h).sum::<f32>() + gaps(rows.len().saturating_sub(1)) + if below > 0 { MORE_ROW } else { 0.0 } + BOTTOM
        }
    }
}

/// Whether the open island is the music player: a song is there and no other action is being confirmed.
#[must_use]
pub fn shows_player(st: &AppState) -> bool {
    st.media.is_some() && st.feedback.is_none_or(|f| f == Feedback::MediaToggle)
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
            Listing::None if shows_player(v.state) => player(pm, fonts, v, (x, y, w, h), open_a, &mut drawn),
            Listing::None => card(pm, fonts, v, (x, y, w, h), open_a),
            listing => notes(pm, fonts, v, (x, y, w, h), open_a, listing, &mut drawn),
        }
    }
    drawn
}

fn compact(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, (x, y, w, h): (f32, f32, f32, f32), a: f32) {
    let s = v.scale;
    let cy = y + h / 2.0;
    let accent = Accent::of(v.state);
    let quiet = v.state.quiet_until.is_some();
    if accent == Accent::Playing
        && !quiet
        && let Some(m) = &v.state.media
    {
        compact_song(pm, fonts, v, m, (x, y, w, h), a);
        return;
    }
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
    // the status dot on the right; a moon while pop-ups are paused (orange when something came meanwhile)
    let right = x + w - 12.0 * s;
    if quiet {
        let c = if v.state.unread > 0 { ORANGE } else { MOON };
        moon(pm, right - 4.5 * s, cy, 4.5 * s, c.with_alpha(a));
    } else if let Some(c) = accent.color()
        && let Some(p) = PathBuilder::from_circle(right - 3.5 * s, cy, 3.5 * s)
    {
        fill(pm, &p, c.with_alpha(a));
    }
    // the app between them
    let px = 12.0 * s;
    let label = if v.state.app.is_empty() { t(v.lang, Key::Desktop) } else { v.state.app.as_str() };
    let room = (right - 12.0 * s) - (dx + 6.0 * s);
    // paused is private: the front app is nobody's business
    if room > px && !quiet {
        let text = fonts.fit(label, px, Weight::Bold, room);
        let tw = fonts.measure(&text, px, Weight::Bold);
        let tx = (x + (w - tw) / 2.0).max(dx + 6.0 * s);
        fonts.draw(pm, &text, tx, baseline(cy, px), px, Weight::Bold, TEXT.with_alpha(a * 0.92));
    }
}

/// The compact notch while a song plays: its cover on the left, the title in the middle, level bars on the right.
fn compact_song(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, m: &Media, (x, y, w, h): Rect, a: f32) {
    let s = v.scale;
    let cy = y + h / 2.0;
    let side = 18.0 * s;
    cover(pm, fonts, m, x + 10.0 * s, cy - side / 2.0, side, 5.0 * s, a);
    let tint = tint(m);
    let bars_w = levels(pm, m, x + w - 12.0 * s, cy, 10.0 * s, s, v.now_ms, false, tint.with_alpha(a));
    let left = x + 10.0 * s + side + 8.0 * s;
    let right = x + w - 12.0 * s - bars_w - 8.0 * s;
    let px = 11.5 * s;
    let title = if m.title.trim().is_empty() { m.artist.as_str() } else { m.title.as_str() };
    let text = fonts.fit(&island_core::text::one_line(&[title]), px, Weight::Bold, (right - left).max(0.0));
    let tw = fonts.measure(&text, px, Weight::Bold);
    fonts.draw(pm, &text, left + ((right - left - tw) / 2.0).max(0.0), baseline(cy, px), px, Weight::Bold, TEXT.with_alpha(a * 0.92));
}

/// The cover's colour, or a soft white.
fn tint(m: &Media) -> Rgba {
    m.tint.map_or(Rgba(235, 235, 240, 255), |[r, g, b]| Rgba(r, g, b, 255))
}

/// The album cover in a rounded square; without one, a square in the cover colour with a note on it.
#[allow(clippy::too_many_arguments)]
fn cover(pm: &mut Pixmap, fonts: &mut Fonts, m: &Media, x: f32, y: f32, side: f32, r: f32, a: f32) {
    let Some(path) = rrect(x, y, side, side, r) else { return };
    if let Some(Icon { w, h, rgba }) = &m.art
        && let Some(src) = PixmapRef::from_bytes(rgba, *w, *h)
    {
        // fill the square (the long side cropped), drawn through the rounded path
        let k = side / (*w).min(*h) as f32;
        let (dx, dy) = (x + (side - *w as f32 * k) / 2.0, y + (side - *h as f32 * k) / 2.0);
        let shader = Pattern::new(src, SpreadMode::Pad, FilterQuality::Bicubic, a, Transform::from_row(k, 0.0, 0.0, k, dx, dy));
        let paint = Paint { shader, anti_alias: true, ..Paint::default() };
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        return;
    }
    let t = tint(m);
    let deep = Rgba((f32::from(t.0) * 0.3) as u8, (f32::from(t.1) * 0.3) as u8, (f32::from(t.2) * 0.3) as u8, 255);
    let shader = tiny_skia::LinearGradient::new(
        tiny_skia::Point::from_xy(x, y),
        tiny_skia::Point::from_xy(x + side, y + side),
        vec![tiny_skia::GradientStop::new(0.0, t.with_alpha(a * 0.8).skia()), tiny_skia::GradientStop::new(1.0, deep.with_alpha(a).skia())],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or_else(|| tiny_skia::Shader::SolidColor(deep.with_alpha(a).skia()));
    let paint = Paint { shader, anti_alias: true, ..Paint::default() };
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    let px = side * 0.5;
    let note = "\u{266a}";
    let nw = fonts.measure(note, px, Weight::Bold);
    fonts.draw(pm, note, x + (side - nw) / 2.0, baseline(y + side / 2.0, px), px, Weight::Bold, TEXT.with_alpha(a * 0.9));
}

/// Level bars right-aligned at `right`, at most `tall` high. They dance with the clock while the song plays and the
/// caller keeps drawing (`moving`), stand still otherwise, and rest low when paused. Returns their width.
#[allow(clippy::too_many_arguments)]
fn levels(pm: &mut Pixmap, m: &Media, right: f32, cy: f32, tall: f32, s: f32, now_ms: i64, moving: bool, c: Rgba) -> f32 {
    const REST: [f32; 4] = [0.55, 1.0, 0.7, 0.4];
    const SPEED: [f32; 4] = [3.1, 4.3, 2.6, 3.7];
    let (bw, gap) = (2.4 * s, 2.2 * s);
    let total = REST.len() as f32 * bw + (REST.len() - 1) as f32 * gap;
    let t = (now_ms % 600_000) as f32 / 1000.0;
    for (i, rest) in REST.iter().enumerate() {
        let k = if !m.playing {
            0.22
        } else if moving {
            let f = SPEED[i];
            let wave = 0.5 + 0.5 * (t * f + i as f32 * 1.7).sin();
            let swell = 0.6 + 0.4 * (t * f * 0.37 + i as f32).cos().abs();
            (0.3 + 0.7 * wave * swell).min(1.0)
        } else {
            *rest
        };
        let bh = (tall * k).max(bw);
        let bx = right - total + i as f32 * (bw + gap);
        if let Some(p) = rrect(bx, cy - bh / 2.0, bw, bh, bw / 2.0) {
            fill(pm, &p, c);
        }
    }
    total
}

/// A round button: a soft disc under the pointer, the glyph on top. Records the click target.
#[allow(clippy::too_many_arguments)]
fn button(pm: &mut Pixmap, v: &IslandView, cx: f32, cy: f32, radius: f32, glyph: Option<Path>, e: AppEvent, a: f32, drawn: &mut Drawn) {
    let r = (cx - radius, cy - radius, radius * 2.0, radius * 2.0);
    let hot = v.pointer.is_some_and(|(px_, py_)| inside(r, px_, py_));
    if hot && let Some(p) = PathBuilder::from_circle(cx, cy, radius) {
        fill(pm, &p, TEXT.with_alpha(a * 0.14));
    }
    if let Some(p) = glyph {
        fill(pm, &p, TEXT.with_alpha(a));
    }
    drawn.targets.push((r, e));
}

/// The open island as a music player: the cover and the song on top with level bars, the progress line with its
/// times, and previous / play-pause / next.
fn player(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, (x, y, w, h): Rect, a: f32, drawn: &mut Drawn) {
    let Some(m) = &v.state.media else { return };
    let s = v.scale;
    let px = v.font_px * s;
    let fits = |bottom: f32| bottom <= y + h + 0.5;
    let pad = 22.0 * s;
    let (left, right) = (x + pad, x + w - pad);
    let tint = tint(m);

    // the cover, and the song beside it
    let side = 64.0 * s;
    let top = y + 24.0 * s;
    cover(pm, fonts, m, left, top, side, 14.0 * s, a);
    let l = left + side + 14.0 * s;
    let bars_w = levels(pm, m, right, top + 10.0 * s, 16.0 * s, s, v.now_ms, true, tint.with_alpha(a));
    let small = px * 0.8;
    let source = if m.app.trim().is_empty() { t(v.lang, Key::NowPlaying) } else { m.app.as_str() };
    let source = fonts.fit(source, small, Weight::Bold, (right - bars_w - 10.0 * s - l).max(0.0));
    fonts.draw(pm, &source, l, baseline(top + 10.0 * s, small), small, Weight::Bold, tint.with_alpha(a * 0.95));
    let (title, artist) = if m.title.trim().is_empty() { (m.artist.as_str(), "") } else { (m.title.as_str(), m.artist.as_str()) };
    let big = px * 1.22;
    let title = fonts.fit(&island_core::text::one_line(&[title]), big, Weight::Bold, right - l);
    fonts.draw(pm, &title, l, baseline(top + 32.0 * s, big), big, Weight::Bold, TEXT.with_alpha(a));
    if !artist.trim().is_empty() {
        let artist = fonts.fit(&island_core::text::one_line(&[artist]), px, Weight::Regular, right - l);
        fonts.draw(pm, &artist, l, baseline(top + 53.0 * s, px), px, Weight::Regular, DIM.with_alpha(a));
    }

    // the progress line with the time gone and the time left
    let row = top + side + 20.0 * s;
    if m.duration_ms > 0 && fits(row + 8.0 * s) {
        let pos = m.position_at(v.now_ms);
        let tiny = px * 0.74;
        let gone = island_core::clock(pos);
        let rest = format!("-{}", island_core::clock(m.duration_ms.saturating_sub(pos)));
        let rw = fonts.measure(&rest, tiny, Weight::Regular);
        let gw = fonts.measure(&gone, tiny, Weight::Regular);
        let slot = fonts.measure("-0:00", tiny, Weight::Regular);
        fonts.draw(pm, &gone, left, baseline(row, tiny), tiny, Weight::Regular, DIM.with_alpha(a * 0.85));
        fonts.draw(pm, &rest, right - rw, baseline(row, tiny), tiny, Weight::Regular, DIM.with_alpha(a * 0.85));
        let (bx, bh) = (left + gw.max(slot) + 10.0 * s, 4.0 * s);
        let bw = right - rw.max(slot) - 10.0 * s - bx;
        if bw > 0.0 {
            if let Some(p) = rrect(bx, row - bh / 2.0, bw, bh, bh / 2.0) {
                fill(pm, &p, TEXT.with_alpha(a * 0.16));
            }
            let k = (pos as f32 / m.duration_ms as f32).clamp(0.0, 1.0);
            if k > 0.0
                && let Some(p) = rrect(bx, row - bh / 2.0, (bw * k).max(bh), bh, bh / 2.0)
            {
                fill(pm, &p, tint.with_alpha(a));
            }
        }
    }

    // previous, play / pause, next
    let cy = row + 34.0 * s;
    if fits(cy + 18.0 * s) {
        let mid = x + w / 2.0;
        let gap = 70.0 * s;
        button(pm, v, mid - gap, cy, 20.0 * s, skip_icon(mid - gap, cy, 8.0 * s, false), AppEvent::MediaPrev, a, drawn);
        let glyph = if m.playing { pause_icon(mid + 1.0 * s, cy, 11.0 * s) } else { play_icon(mid + 1.5 * s, cy, 11.0 * s) };
        button(pm, v, mid, cy, 24.0 * s, glyph, AppEvent::MediaPlayPause, a, drawn);
        button(pm, v, mid + gap, cy, 20.0 * s, skip_icon(mid + gap, cy, 8.0 * s, true), AppEvent::MediaNext, a, drawn);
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
    // paused: the front window's title is never shown, not even in place of a missing artist
    let window = if st.quiet_until.is_some() { String::new() } else { st.title.clone() };
    let (main, detail) = match &st.media {
        // the song on top, then who sings it (or the player's title when the track names no artist)
        Some(m) if m.title.trim().is_empty() => (m.artist.clone(), window),
        Some(m) => (m.title.clone(), if m.artist.trim().is_empty() { window } else { m.artist.clone() }),
        // paused: no window title either
        None if st.quiet_until.is_some() => (String::new(), String::new()),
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
        None if st.quiet_until.is_some() => t(v.lang, Key::Paused).to_string(),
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

/// The open island as a column of notification cards: the banner (cards only), or the list under its title row,
/// with the song on top.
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
    let mut cy = y + if banner { BANNER_TOP } else { HEAD } * s;

    if let Listing::Center { total, .. } = listing {
        // the title, its count, and "clear all" as plain text on the right
        let mid = y + 22.0 * s;
        let title = t(v.lang, Key::Notification);
        let end = fonts.draw(pm, title, x + 22.0 * s, baseline(mid, px * 1.08), px * 1.08, Weight::Bold, TEXT.with_alpha(a));
        let count = total.to_string();
        fonts.draw(pm, &count, end + 7.0 * s, baseline(mid, px * 1.08), px * 1.08, Weight::Regular, DIM.with_alpha(a * 0.8));
        let label = if ko { "모두 지우기" } else { "Clear all" };
        let lw = fonts.measure(label, px * 0.88, Weight::Regular);
        let r = (x + w - 22.0 * s - lw - 8.0 * s, mid - 11.0 * s, lw + 16.0 * s, 22.0 * s);
        let hot = v.pointer.is_some_and(|(px_, py_)| inside(r, px_, py_));
        fonts.draw(pm, label, r.0 + 8.0 * s, baseline(mid, px * 0.88), px * 0.88, Weight::Regular, (if hot { TEXT } else { DIM }).with_alpha(a));
        drawn.targets.push((r, AppEvent::ClearNotes));
    }

    // the song as a small card above the list (a click on it plays or pauses)
    if !banner && let Some(m) = &st.media {
        let r = (left, cy, right - left, MEDIA_CARD * s);
        if fits(cy + r.3) {
            let hot = v.pointer.is_some_and(|(px_, py_)| inside(r, px_, py_));
            if let Some(p) = rrect(r.0, r.1, r.2, r.3, 14.0 * s) {
                fill(pm, &p, (if hot { CARD_HOT } else { CARD_BG }).with_alpha(a));
            }
            let side = 40.0 * s;
            let (ix, iy) = (left + 8.0 * s, cy + (r.3 - side) / 2.0);
            cover(pm, fonts, m, ix, iy, side, 9.0 * s, a);
            // the buttons on the right (targets before the card's own)
            let mid = cy + r.3 / 2.0;
            let nx = right - 22.0 * s;
            button(pm, v, nx, mid, 15.0 * s, skip_icon(nx, mid, 6.0 * s, true), AppEvent::MediaNext, a, drawn);
            let px_ = nx - 32.0 * s;
            let glyph = if m.playing { pause_icon(px_ + 0.5 * s, mid, 7.5 * s) } else { play_icon(px_ + 1.0 * s, mid, 7.5 * s) };
            button(pm, v, px_, mid, 15.0 * s, glyph, AppEvent::MediaPlayPause, a, drawn);
            button(pm, v, nx - 64.0 * s, mid, 15.0 * s, skip_icon(nx - 64.0 * s, mid, 6.0 * s, false), AppEvent::MediaPrev, a, drawn);
            let l = ix + side + 10.0 * s;
            let room = (nx - 64.0 * s - 20.0 * s - l).max(0.0);
            let (title, artist) = if m.title.trim().is_empty() { (m.artist.as_str(), "") } else { (m.title.as_str(), m.artist.as_str()) };
            let title = fonts.fit(title, px * 0.95, Weight::Bold, room);
            if artist.trim().is_empty() {
                fonts.draw(pm, &title, l, baseline(mid, px * 0.95), px * 0.95, Weight::Bold, TEXT.with_alpha(a));
            } else {
                fonts.draw(pm, &title, l, baseline(mid - 8.0 * s, px * 0.95), px * 0.95, Weight::Bold, TEXT.with_alpha(a));
                let artist = fonts.fit(artist, px * 0.85, Weight::Regular, room);
                fonts.draw(pm, &artist, l, baseline(mid + 9.0 * s, px * 0.85), px * 0.85, Weight::Regular, DIM.with_alpha(a));
            }
            // the rest of the card plays or pauses
            drawn.targets.push((r, AppEvent::MediaPlayPause));
        }
        cy += (MEDIA_CARD + GAP) * s;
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
                    for (k, inset, c) in [(2.0, 18.0, Rgba(16, 16, 17, 255)), (1.0, 9.0, Rgba(21, 21, 22, 255))] {
                        let peek = STACK * s * k / 2.0;
                        if let Some(p) = rrect(left + inset * s, cy + ch - 12.0 * s + peek, right - left - 2.0 * inset * s, 12.0 * s, 8.0 * s) {
                            fill(pm, &p, c.with_alpha(a));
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

    let more = match listing {
        Listing::Banner { more, .. } => more,
        Listing::Center { below, .. } => below,
        Listing::None => 0,
    };
    if more > 0 && fits(cy + MORE_ROW * s) {
        let text = match (banner, ko) {
            (true, true) => format!("+{more}개 더"),
            (true, false) => format!("+{more} more"),
            (false, true) => format!("아래로 {more}개 더"),
            (false, false) => format!("{more} more below"),
        };
        let tw = fonts.measure(&text, px * 0.82, Weight::Regular);
        fonts.draw(pm, &text, x + (w - tw) / 2.0, baseline(cy + MORE_ROW * s / 2.0 + 2.0 * s, px * 0.82), px * 0.82, Weight::Regular, DIM.with_alpha(a * 0.8));
    }
}

/// Scales a picture down to fit `max` pixels square (smaller ones as they are).
#[must_use]
pub fn shrink(pm: Pixmap, max: u32) -> Pixmap {
    let k = max as f32 / pm.width().max(pm.height()) as f32;
    if k >= 1.0 {
        return pm;
    }
    let (w, h) = (((pm.width() as f32 * k).round() as u32).max(1), ((pm.height() as f32 * k).round() as u32).max(1));
    let Some(mut out) = Pixmap::new(w, h) else { return pm };
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..PixmapPaint::default() };
    out.draw_pixmap(0, 0, pm.as_ref(), &paint, Transform::from_scale(k, k), None);
    out
}

/// The app's own logo, fitted into the square; else a rounded square with its first letter, in a colour of its own
/// (the same app, the same colour).
#[allow(clippy::too_many_arguments)]
fn app_icon(pm: &mut Pixmap, fonts: &mut Fonts, app: &str, icon: Option<&island_core::Icon>, x: f32, y: f32, size: f32, a: f32) {
    if let Some(i) = icon
        && let Some(src) = PixmapRef::from_bytes(&i.rgba, i.w, i.h)
    {
        let k = size / i.w.max(i.h) as f32;
        let (dx, dy) = (x + (size - i.w as f32 * k) / 2.0, y + (size - i.h as f32 * k) / 2.0);
        let paint = PixmapPaint { quality: FilterQuality::Bicubic, opacity: a, ..PixmapPaint::default() };
        pm.draw_pixmap(0, 0, src, &paint, Transform::from_row(k, 0.0, 0.0, k, dx, dy), None);
        return;
    }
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
    if let Some(p) = rrect(x, y, size, size, size * 0.27) {
        fill(pm, &p, COLORS[hash as usize % COLORS.len()].with_alpha(a));
    }
    let letter: String = app.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "•".into());
    let lp = size * 0.5;
    let lw = fonts.measure(&letter, lp, Weight::Bold);
    fonts.draw(pm, &letter, x + (size - lw) / 2.0, baseline(y + size / 2.0, lp), lp, Weight::Bold, TEXT.with_alpha(a));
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

/// One notification: the app's square on the left; the app and its age on top, the title, then the body; a close
/// button in place of the age while the pointer is on it. `stack`: it is the newest of a folded stack (app, count): a
/// click unfolds it and the close button clears the app.
#[allow(clippy::too_many_arguments)]
fn note_card(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, n: &Note, stack: Option<(&str, usize)>, r: Rect, a: f32, drawn: &mut Drawn) {
    let s = v.scale;
    let px = v.font_px * s;
    let (x, y, w, h) = r;
    let hot = v.pointer.is_some_and(|(px_, py_)| inside(r, px_, py_));
    // opaque, so the cards of a stack hide under it
    if let Some(p) = rrect(x, y, w, h, 14.0 * s) {
        fill(pm, &p, (if hot { CARD_HOT } else { CARD_BG }).with_alpha(a));
    }
    let app = if n.app.trim().is_empty() { t(v.lang, Key::Notification) } else { n.app.as_str() };
    app_icon(pm, fonts, app, n.icon.as_ref(), x + 10.0 * s, y + (h - ICON * s) / 2.0, ICON * s, a);
    let (l, rt) = (x + 10.0 * s + ICON * s + 10.0 * s, x + w - 12.0 * s);
    let small = px * 0.8;
    let two = n.body.trim().is_empty() || n.title.trim().is_empty();
    let line1 = y + if two { 16.0 } else { 15.0 } * s;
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
        fonts.draw(pm, &age, rt - aw, baseline(line1, small), small, Weight::Regular, DIM.with_alpha(a * 0.75));
        aw
    };
    // a stack says how many it holds next to the app
    let badge = stack.map(|(_, c)| c.to_string());
    let badge_w = badge.as_ref().map_or(0.0, |b| fonts.measure(b, small * 0.92, Weight::Bold) + 18.0 * s);
    let app = fonts.fit(app, small, Weight::Regular, (rt - l - age_w - badge_w - 10.0 * s).max(0.0));
    let end = fonts.draw(pm, &app, l, baseline(line1, small), small, Weight::Regular, DIM.with_alpha(a));
    if let Some(b) = badge {
        let bx = end + 6.0 * s;
        if let Some(p) = rrect(bx, line1 - 8.0 * s, badge_w - 6.0 * s, 16.0 * s, 8.0 * s) {
            fill(pm, &p, TEXT.with_alpha(a * 0.16));
        }
        fonts.draw(pm, &b, bx + 6.0 * s, baseline(line1, small * 0.92), small * 0.92, Weight::Bold, TEXT.with_alpha(a));
    }
    let title = if n.title.trim().is_empty() { n.body.as_str() } else { n.title.as_str() };
    let title = fonts.fit(&island_core::text::one_line(&[title]), px * 0.98, Weight::Bold, rt - l);
    fonts.draw(pm, &title, l, baseline(y + if two { 34.0 } else { 33.0 } * s, px * 0.98), px * 0.98, Weight::Bold, TEXT.with_alpha(a));
    if !two {
        let body = fonts.fit(&island_core::text::one_line(&[n.body.as_str()]), px * 0.9, Weight::Regular, rt - l);
        fonts.draw(pm, &body, l, baseline(y + 50.0 * s, px * 0.9), px * 0.9, Weight::Regular, DIM.with_alpha(a));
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

/// A crescent: a disc with a smaller one cut out of its upper right (in the pill's black).
fn moon(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgba) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
        fill(pm, &p, c);
    }
    if let Some(p) = PathBuilder::from_circle(cx + r * 0.45, cy - r * 0.35, r * 0.8) {
        fill(pm, &p, BG);
    }
}

fn play_icon(cx: f32, cy: f32, r: f32) -> Option<Path> {
    let mut b = PathBuilder::new();
    b.move_to(cx - r * 0.55, cy - r);
    b.line_to(cx + r * 0.9, cy);
    b.line_to(cx - r * 0.55, cy + r);
    b.close();
    b.finish()
}

/// Next (or previous when not `forward`): two triangles against a bar.
fn skip_icon(cx: f32, cy: f32, r: f32, forward: bool) -> Option<Path> {
    let d = if forward { 1.0 } else { -1.0 };
    let mut b = PathBuilder::new();
    for start in [-1.0f32, 0.0] {
        let x0 = cx + d * (start * r - 0.15 * r);
        b.move_to(x0, cy - r * 0.8);
        b.line_to(x0 + d * r, cy);
        b.line_to(x0, cy + r * 0.8);
        b.close();
    }
    let bar = if forward { cx + 0.85 * r } else { cx - 0.85 * r - 0.28 * r };
    b.push_rect(tiny_skia::Rect::from_xywh(bar, cy - r * 0.8, 0.28 * r, r * 1.6)?);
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
            now_ms: 1_000_000,
            pointer: None,
        }
    }

    fn note(id: u64, body: &str) -> Note {
        Note { id, app: format!("App{id}"), title: "done".into(), body: body.into(), at: 900, icon: None }
    }

    #[test]
    fn a_card_shows_the_apps_own_logo_and_shrinks_big_ones() {
        // a red 128 px logo, cached at 64 px
        let mut logo = Pixmap::new(128, 128).unwrap();
        logo.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let logo = shrink(logo, 64);
        assert_eq!((logo.width(), logo.height()), (64, 64));
        let icon = island_core::Icon { w: 64, h: 64, rgba: logo.data().into() };
        let mut n = note(1, "b");
        n.icon = Some(icon);
        let st = AppState { hovered: true, notes: vec![n], ..AppState::default() };
        let mut pm = Pixmap::new(480, 200).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let mut v = view(&st, open_height(&st, 88.0));
        v.w = 460.0;
        let d = draw_island(&mut pm, &mut fonts, &v);
        let (r, _) = d.targets[1];
        let c = pm.pixel((r.0 + 10.0 + ICON / 2.0) as u32, (r.1 + r.3 / 2.0) as u32).unwrap();
        assert!(c.red() > 240 && c.green() < 20, "the logo's red in the square: {c:?}");
    }

    #[test]
    fn a_stack_unfolds_on_a_click_and_its_head_folds_it() {
        let slack = |id| Note { id, app: "Slack".into(), title: "hi".into(), body: "b".into(), at: 900, icon: None };
        let mut st = AppState { hovered: true, notes: vec![slack(3), note(2, ""), slack(1)], ..AppState::default() };
        assert_eq!(open_height(&st, 88.0), HEAD + CARD + STACK + CARD_SHORT + GAP + BOTTOM);
        let mut pm = Pixmap::new(480, 400).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let draw = |st: &AppState, pm: &mut Pixmap, fonts: &mut Fonts| {
            let mut v = view(st, open_height(st, 88.0));
            v.w = 460.0;
            draw_island(pm, fonts, &v)
        };
        let d = draw(&st, &mut pm, &mut fonts);
        assert_eq!(d.targets[1].1, AppEvent::ToggleGroup { app: "Slack".into() });
        st.expanded = Some("Slack".into());
        let d = draw(&st, &mut pm, &mut fonts);
        let events: Vec<&AppEvent> = d.targets.iter().map(|t| &t.1).collect();
        assert_eq!(events[1..3], [&AppEvent::ClearGroup { app: "Slack".into() }, &AppEvent::ToggleGroup { app: "Slack".into() }]);
        assert!(events.contains(&&AppEvent::NoteClicked { id: 1 }));
    }

    #[test]
    fn a_paused_notch_shows_a_moon_instead_of_the_song() {
        let mut pm = Pixmap::new(480, 100).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let m = Media { title: "Song".into(), playing: true, tint: Some([255, 0, 0]), ..Media::default() };
        let st = AppState { media: Some(m), quiet_until: Some(u64::MAX), ..AppState::default() };
        let (x, _, w, _) = draw_island(&mut pm, &mut fonts, &view(&st, 28.0)).rect;
        let right = x + w - 12.0;
        let lit = pm.pixel((right - 7.0) as u32, 14).unwrap();
        assert!(lit.blue() > 200 && lit.red() < 200, "the moon's lit edge: {lit:?}");
        let cut = pm.pixel((right - 2.5) as u32, 12).unwrap();
        assert!(cut.blue() < 60, "its cut-out side is black: {cut:?}");
    }

    #[test]
    fn a_paused_notch_does_not_name_the_front_app() {
        // the system's bold face where there is one; without it nothing is drawn and the test proves nothing
        let bold = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_default()).join("Fonts").join("segoeuib.ttf");
        let spec = vec![crate::FontSpec { path: bold, index: 0 }];
        let mut fonts = Fonts::new(&spec, &spec);
        let shot = |st: &AppState, fonts: &mut Fonts| {
            let mut pm = Pixmap::new(480, 100).unwrap();
            draw_island(&mut pm, fonts, &view(st, 28.0));
            // the middle of the compact notch, where the app's name goes
            (175..290).flat_map(|x| (6..22).map(move |y| (x, y))).filter(|&(x, y)| pm.pixel(x, y).unwrap().red() > 120).count()
        };
        let mut st = AppState { app: "Secret Chat".into(), ..AppState::default() };
        let shown = shot(&st, &mut fonts);
        st.quiet_until = Some(u64::MAX);
        let paused = shot(&st, &mut fonts);
        if shown > 0 {
            assert_eq!(paused, 0, "no text in the middle while paused");
        }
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
        let mut st = AppState { media: Some(Media { title: "Song".into(), artist: "Band".into(), playing: true, ..Media::default() }), ..AppState::default() };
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
        assert_eq!(h, HEAD + CARD + CARD_SHORT + CARD + 2.0 * GAP + BOTTOM);
        st.media = Some(Media { title: "Song".into(), artist: String::new(), playing: false, ..Media::default() });
        assert_eq!(open_height(&st, 88.0), h + MEDIA_CARD + GAP);
        let h = open_height(&st, 88.0);
        let mut pm = Pixmap::new(480, h as u32 + 4).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let mut v = view(&st, h);
        v.w = 460.0;
        let d = draw_island(&mut pm, &mut fonts, &v);
        let events: Vec<&AppEvent> = d.targets.iter().map(|t| &t.1).collect();
        let player = [AppEvent::MediaNext, AppEvent::MediaPlayPause, AppEvent::MediaPrev, AppEvent::MediaPlayPause];
        assert_eq!(events[..5], [&AppEvent::ClearNotes, &player[0], &player[1], &player[2], &player[3]], "the song's buttons, then its card");
        assert_eq!(events[5..], [&AppEvent::NoteClicked { id: 1 }, &AppEvent::NoteClicked { id: 2 }, &AppEvent::NoteClicked { id: 3 }]);
        // the pointer on the second card brings out its close button, which wins over the card
        let (r, _) = d.targets[6];
        v.pointer = Some((r.0 + 20.0, r.1 + 20.0));
        let d = draw_island(&mut pm, &mut fonts, &v);
        assert_eq!(d.at(r.0 + 20.0, r.1 + 20.0), Some(&AppEvent::NoteClicked { id: 2 }));
        let close = d.targets.iter().find(|t| t.1 == AppEvent::NoteClosed { id: 2 }).expect("a close button").0;
        assert_eq!(d.at(close.0 + 5.0, close.1 + 5.0), Some(&AppEvent::NoteClosed { id: 2 }));
    }

    #[test]
    fn the_open_player_has_its_three_buttons_and_grows_taller() {
        let m = Media { title: "Song".into(), artist: "Band".into(), playing: true, duration_ms: 200_000, position_ms: 50_000, ..Media::default() };
        let st = AppState { hovered: true, media: Some(m), ..AppState::default() };
        assert_eq!(open_height(&st, 88.0), PLAYER);
        let mut pm = Pixmap::new(480, PLAYER as u32 + 4).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let mut v = view(&st, PLAYER);
        v.w = 460.0;
        let d = draw_island(&mut pm, &mut fonts, &v);
        let events: Vec<&AppEvent> = d.targets.iter().map(|t| &t.1).collect();
        assert_eq!(events, [&AppEvent::MediaPrev, &AppEvent::MediaPlayPause, &AppEvent::MediaNext]);
        let (r, _) = d.targets[2];
        assert!(r.0 > 240.0 + 40.0, "next sits right of the middle: {r:?}");
    }

    #[test]
    fn a_growing_pill_only_shows_the_cards_inside_it() {
        let st = AppState { hovered: true, notes: (1..=4).map(|i| note(i, "b")).collect(), ..AppState::default() };
        let mut pm = Pixmap::new(480, 400).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let mut v = view(&st, 130.0);
        v.w = 460.0;
        let d = draw_island(&mut pm, &mut fonts, &v);
        assert_eq!(d.targets.len(), 2, "clear all and the first card");
    }
}
