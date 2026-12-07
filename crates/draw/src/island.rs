//! The island: a black pill that grows from a compact strip (workspace dots, app, a status dot) into an open card
//! (app chip, title, the media or notification line, workspace pills, play state). The size comes from the caller's
//! springs; the content cross-fades with it.

use crate::{Fonts, Rgba, Weight};
use island_core::{
    i18n::{Key, Lang, t},
    island::{AppState, Feedback, compact_pills},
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
        } else if s.note.is_some() {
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
}

/// How far the notch's concave shoulders reach out on each side, at 100 %.
pub const SHOULDER: f32 = 9.0;

/// Draws the notch centred at the top of `pm` (cleared first): flush with the top edge, round at the bottom, with
/// concave shoulders that curve into the edge, so it reads as cut out of the screen over any menu bar colour.
/// Returns its body's rectangle (x, y, w, h), shoulders not included.
pub fn draw_island(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView) -> (f32, f32, f32, f32) {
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
    if open_a > 0.0 {
        card(pm, fonts, v, (x, y, w, h), open_a);
    }
    (x, y, w, h)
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

    // row 1: the chip (feedback, notification app, or the front app) and the workspace pills on the right
    let chip = match (st.feedback, &st.note) {
        (Some(Feedback::MediaToggle), _) => t(v.lang, Key::MediaToggle).to_string(),
        (Some(Feedback::ControlCenter), _) => t(v.lang, Key::ControlCenter).to_string(),
        (Some(Feedback::Workspace), _) => format!("{} {}", t(v.lang, Key::Workspace), st.workspaces.get(st.active_workspace).map_or("", String::as_str)),
        (None, Some(n)) => {
            if n.app.is_empty() {
                t(v.lang, Key::Notification).to_string()
            } else {
                n.app.clone()
            }
        }
        (None, None) if st.app.is_empty() => t(v.lang, Key::Desktop).to_string(),
        (None, None) => st.app.clone(),
    };
    let r1 = y + 24.0 * s;
    let pills_w = pills(pm, st, right, r1, s, a, false);
    let chip_px = px * 0.85;
    let chip_room = right - pills_w - 10.0 * s - left;
    let chip = fonts.fit(&chip, chip_px, Weight::Bold, (chip_room - 16.0 * s).max(0.0));
    let cw = fonts.measure(&chip, chip_px, Weight::Bold) + 16.0 * s;
    let chip_c = accent.color().unwrap_or(FAINT);
    if let Some(p) = rrect(left, r1 - 10.0 * s, cw, 20.0 * s, 10.0 * s) {
        fill(pm, &p, chip_c.with_alpha(a * 0.28));
    }
    fonts.draw(pm, &chip, left + 8.0 * s, baseline(r1, chip_px), chip_px, Weight::Bold, TEXT.with_alpha(a));

    // row 2 and 3: what the island is about, then a detail line
    let (main, detail) = match (&st.note, &st.media) {
        (Some(n), _) => (n.text.clone(), if n.count > 1 { format!("+{}", n.count - 1) } else { String::new() }),
        // the song on top, then who sings it (or the player's title when the track names no artist)
        (None, Some(m)) if m.title.trim().is_empty() => (m.artist.clone(), st.title.clone()),
        (None, Some(m)) => (m.title.clone(), if m.artist.trim().is_empty() { st.title.clone() } else { m.artist.clone() }),
        (None, None) => (st.title.clone(), t(v.lang, Key::Nothing).to_string()),
    };
    let media = st.note.is_none() && st.media.is_some();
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
    use island_core::{Media, Note};

    fn view(state: &AppState, h: f32) -> IslandView<'_> {
        IslandView { state, lang: Lang::En, w: 200.0 + (h - 28.0) * 4.0, h, compact_h: 28.0, open_h: 88.0, scale: 1.0, font_px: 13.0 }
    }

    #[test]
    fn the_notch_hangs_from_the_top_edge_with_shoulders() {
        let mut pm = Pixmap::new(480, 100).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let st = AppState::default();
        let (x, _, w, h) = draw_island(&mut pm, &mut fonts, &view(&st, 28.0));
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
        st.note = Some(Note { id: 1, app: "Build".into(), text: "done".into(), count: 2 });
        st.feedback = Some(Feedback::Workspace);
        draw_island(&mut pm, &mut fonts, &view(&st, 88.0));
        assert_eq!(Accent::of(&st), Accent::Feedback);
    }
}
