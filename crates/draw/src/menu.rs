//! The island's right-click menu, in the pill's own look: a black rounded panel with a hairline rim and a soft shadow,
//! section titles with a small glyph, and indented choices that light up under the pointer. Sizes are physical pixels.

use crate::{Fonts, Rect, Rgba, Weight};
use tiny_skia::{FillRule, LineCap, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

const BG: Rgba = Rgba(18, 18, 20, 246);
const EDGE: Rgba = Rgba(255, 255, 255, 34);
const TEXT: Rgba = Rgba(255, 255, 255, 240);
const DIM: Rgba = Rgba(255, 255, 255, 140);
const LINE: Rgba = Rgba(255, 255, 255, 22);
const HOVER: Rgba = Rgba(255, 255, 255, 30);
const GREEN: Rgba = Rgba(48, 209, 88, 255);
const MOON: Rgba = Rgba(175, 160, 255, 255);

/// A small glyph beside a title or a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuGlyph {
    /// Notifications on again.
    Bell,
    /// Pause notifications.
    Moon,
    /// Hide the notch.
    Hidden,
}

/// One line of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuLine<'a> {
    /// A section title (not a choice).
    Title(MenuGlyph, &'a str),
    /// A choice under a title, returning `id` when picked.
    Choice(u32, &'a str),
    /// A choice of its own, with its glyph.
    Action(u32, MenuGlyph, &'a str),
    Separator,
}

/// Room around the panel for its shadow.
fn margin(s: f32) -> f32 {
    12.0 * s
}

fn line_h(l: &MenuLine, s: f32) -> f32 {
    match l {
        MenuLine::Title(..) => 26.0 * s,
        MenuLine::Choice(..) | MenuLine::Action(..) => 30.0 * s,
        MenuLine::Separator => 11.0 * s,
    }
}

const PAD: f32 = 6.0;
const TEXT_PX: f32 = 13.0;
const TITLE_PX: f32 = 11.5;
const INDENT: f32 = 34.0;

/// The surface size for `lines` and where the panel sits on it: (width, height, panel rectangle).
#[must_use]
pub fn menu_size(fonts: &Fonts, lines: &[MenuLine], scale: f32) -> (u32, u32, Rect) {
    let s = scale;
    let widest = lines
        .iter()
        .map(|l| match l {
            MenuLine::Title(_, t) => fonts.measure(t, TITLE_PX * s, Weight::Bold) + 30.0 * s,
            MenuLine::Choice(_, t) | MenuLine::Action(_, _, t) => fonts.measure(t, TEXT_PX * s, Weight::Regular) + INDENT * s,
            MenuLine::Separator => 0.0,
        })
        .fold(0.0f32, f32::max);
    let pw = (widest + 2.0 * PAD * s + 18.0 * s).max(196.0 * s).ceil();
    let ph = (lines.iter().map(|l| line_h(l, s)).sum::<f32>() + 2.0 * PAD * s).ceil();
    let m = margin(s);
    ((pw + 2.0 * m).ceil() as u32, (ph + 2.0 * m).ceil() as u32, (m, m, pw, ph))
}

/// Draws the menu with `hover` (an index into `lines`) lit; returns each choice's rectangle and id.
pub fn draw_menu(pm: &mut Pixmap, fonts: &mut Fonts, lines: &[MenuLine], hover: Option<usize>, scale: f32) -> Vec<(Rect, u32)> {
    let s = scale;
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let (_, _, (x, y, w, h)) = menu_size(fonts, lines, s);
    let r = 13.0 * s;
    // a soft shadow: a few widening rounded rectangles, faint, a little below
    for k in 1..=6 {
        let g = k as f32 * 1.6 * s;
        if let Some(p) = rrect(x - g, y - g + 3.0 * s, w + 2.0 * g, h + 2.0 * g, r + g) {
            fill(pm, &p, Rgba(0, 0, 0, (22 - 3 * k) as u8));
        }
    }
    if let Some(p) = rrect(x, y, w, h, r) {
        fill(pm, &p, BG);
        stroke(pm, &p, EDGE, s);
    }
    // a faint light along the top, as on the notch's open cards
    if let Some(p) = rrect(x + r, y + 0.5 * s, w - 2.0 * r, 0.8 * s, 0.4 * s) {
        fill(pm, &p, Rgba(255, 255, 255, 18));
    }
    let mut hits = Vec::new();
    let mut cy = y + PAD * s;
    let (ix, iw) = (x + PAD * s, w - 2.0 * PAD * s);
    for (i, l) in lines.iter().enumerate() {
        let lh = line_h(l, s);
        let mid = cy + lh / 2.0;
        match *l {
            MenuLine::Title(g, t) => {
                glyph(pm, g, ix + 15.0 * s, mid + 1.0 * s, 6.0 * s, DIM);
                fonts.draw(pm, t, ix + 28.0 * s, base(mid + 1.0 * s, TITLE_PX * s), TITLE_PX * s, Weight::Bold, DIM);
            }
            MenuLine::Choice(id, t) | MenuLine::Action(id, _, t) => {
                let row = (ix, cy, iw, lh);
                if hover == Some(i)
                    && let Some(p) = rrect(row.0, row.1, row.2, row.3, 7.0 * s)
                {
                    fill(pm, &p, HOVER);
                }
                if let MenuLine::Action(_, g, _) = *l {
                    glyph(pm, g, ix + 15.0 * s, mid, 6.5 * s, if g == MenuGlyph::Bell { GREEN } else { TEXT });
                }
                let tx = ix + INDENT * s - PAD * s;
                let t = fonts.fit(t, TEXT_PX * s, Weight::Regular, iw - (tx - ix) - 8.0 * s);
                fonts.draw(pm, &t, tx, base(mid, TEXT_PX * s), TEXT_PX * s, Weight::Regular, TEXT);
                hits.push((row, id));
            }
            MenuLine::Separator => {
                if let Some(p) = rrect(ix + 8.0 * s, mid - 0.5 * s, iw - 16.0 * s, 1.0 * s, 0.5 * s) {
                    fill(pm, &p, LINE);
                }
            }
        }
        cy += lh;
    }
    hits
}

/// The index into `lines` of the choice under (px, py), from `draw_menu`'s rectangles.
#[must_use]
pub fn menu_hit(lines: &[MenuLine], hits: &[(Rect, u32)], px: f32, py: f32) -> Option<usize> {
    let (r, id) = hits.iter().find(|((x, y, w, h), _)| px >= *x && px < x + w && py >= *y && py < y + h)?;
    let _ = r;
    lines.iter().position(|l| matches!(l, MenuLine::Choice(i, _) | MenuLine::Action(i, _, _) if i == id))
}

fn base(cy: f32, px: f32) -> f32 {
    cy + px * 0.34
}

fn glyph(pm: &mut Pixmap, g: MenuGlyph, cx: f32, cy: f32, r: f32, c: Rgba) {
    match g {
        MenuGlyph::Moon => {
            let c = if c == DIM { MOON.with_alpha(0.85) } else { MOON };
            // a crescent: the disc, then a smaller one up and to the right in the panel's colour (titles are never lit)
            if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
                fill(pm, &p, c);
            }
            if let Some(p) = PathBuilder::from_circle(cx + r * 0.45, cy - r * 0.35, r * 0.78) {
                pm.fill_path(&p, &paint(Rgba(BG.0, BG.1, BG.2, 255)), FillRule::Winding, Transform::identity(), None);
            }
        }
        MenuGlyph::Bell => {
            let mut b = PathBuilder::new();
            b.move_to(cx - r * 0.85, cy + r * 0.55);
            b.cubic_to(cx - r * 0.6, cy + r * 0.2, cx - r * 0.7, cy - r * 0.95, cx, cy - r * 0.95);
            b.cubic_to(cx + r * 0.7, cy - r * 0.95, cx + r * 0.6, cy + r * 0.2, cx + r * 0.85, cy + r * 0.55);
            b.close();
            if let Some(p) = b.finish() {
                fill(pm, &p, c);
            }
            if let Some(p) = PathBuilder::from_circle(cx, cy + r * 0.82, r * 0.22) {
                fill(pm, &p, c);
            }
        }
        MenuGlyph::Hidden => {
            // an eye with a slash through it
            let mut b = PathBuilder::new();
            b.move_to(cx - r, cy);
            b.quad_to(cx, cy - r * 1.05, cx + r, cy);
            b.quad_to(cx, cy + r * 1.05, cx - r, cy);
            b.close();
            if let Some(p) = b.finish() {
                stroke(pm, &p, c, r * 0.2);
            }
            if let Some(p) = PathBuilder::from_circle(cx, cy, r * 0.3) {
                fill(pm, &p, c);
            }
            let mut b = PathBuilder::new();
            b.move_to(cx - r * 0.8, cy + r * 0.8);
            b.line_to(cx + r * 0.8, cy - r * 0.8);
            if let Some(p) = b.finish() {
                stroke(pm, &p, BG, r * 0.5);
                stroke(pm, &p, c, r * 0.2);
            }
        }
    }
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c.skia());
    p.anti_alias = true;
    p
}

fn fill(pm: &mut Pixmap, p: &Path, c: Rgba) {
    pm.fill_path(p, &paint(c), FillRule::Winding, Transform::identity(), None);
}

fn stroke(pm: &mut Pixmap, p: &Path, c: Rgba, width: f32) {
    let st = Stroke { width, line_cap: LineCap::Round, ..Stroke::default() };
    pm.stroke_path(p, &paint(c), &st, Transform::identity(), None);
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    crate::island::rrect(x, y, w, h, r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FontSpec;

    fn fonts() -> Fonts {
        let f = |p: &str| FontSpec { path: format!("C:/Windows/Fonts/{p}").into(), index: 0 };
        Fonts::new(&[f("segoeui.ttf"), f("malgun.ttf")], &[f("segoeuib.ttf"), f("malgunbd.ttf")])
    }

    const LINES: [MenuLine; 6] = [
        MenuLine::Action(1, MenuGlyph::Bell, "Turn notifications back on"),
        MenuLine::Separator,
        MenuLine::Title(MenuGlyph::Moon, "Pause notifications"),
        MenuLine::Choice(2, "For an hour"),
        MenuLine::Choice(3, "For today"),
        MenuLine::Choice(4, "Until turned back on"),
    ];

    #[test]
    fn every_choice_can_be_hit_and_titles_cannot() {
        let mut f = fonts();
        let (w, h, panel) = menu_size(&f, &LINES, 1.0);
        let mut pm = Pixmap::new(w, h).unwrap();
        let hits = draw_menu(&mut pm, &mut f, &LINES, None, 1.0);
        assert_eq!(hits.iter().map(|h| h.1).collect::<Vec<_>>(), [1, 2, 3, 4]);
        for ((x, y, rw, rh), id) in &hits {
            let i = menu_hit(&LINES, &hits, x + rw / 2.0, y + rh / 2.0).unwrap();
            assert!(matches!(LINES[i], MenuLine::Choice(j, _) | MenuLine::Action(j, _, _) if j == *id));
        }
        // the title row and the shadow margin pick nothing
        let title_y = hits[0].0.1 + hits[0].0.3 + 11.0 + 13.0;
        assert_eq!(menu_hit(&LINES, &hits, panel.0 + 40.0, title_y), None);
        assert_eq!(menu_hit(&LINES, &hits, 2.0, 2.0), None);
    }

    #[test]
    fn the_hovered_choice_is_lit() {
        let mut f = fonts();
        let (w, h, _) = menu_size(&f, &LINES, 1.0);
        let mut a = Pixmap::new(w, h).unwrap();
        let mut b = Pixmap::new(w, h).unwrap();
        let hits = draw_menu(&mut a, &mut f, &LINES, None, 1.0);
        draw_menu(&mut b, &mut f, &LINES, Some(3), 1.0);
        let ((x, y, _, rh), _) = hits[1];
        let at = |p: &Pixmap| p.pixel((x + 3.0) as u32, (y + rh / 2.0) as u32).unwrap().red();
        assert!(at(&b) > at(&a) + 8, "lit {} vs {}", at(&b), at(&a));
    }
}
