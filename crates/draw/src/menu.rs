//! A tray item's menu (Linux): a plate listing the visible items with their toggle marks, disabled ones dimmed,
//! separators as lines and submenus inline as indented groups. Drawn into the tray popup's surface.

use crate::{
    Fonts, Rect, Rgba, Weight, inside,
    island::{EDGE, FAINT, TEXT, baseline, fill, rrect, stroke},
};
use island_core::menu::{MenuItem, Toggle};
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// The plate: near black, solid (it sits over windows).
const MENU: Rgba = Rgba(24, 24, 27, 255);
/// The row under the pointer.
const HOT: Rgba = Rgba(58, 58, 64, 255);
/// A submenu's heading.
const HEAD: Rgba = Rgba(200, 200, 206, 255);
/// A disabled item: dimmer than the rest, still 7:1 on the plate (R14).
const DISABLED: Rgba = Rgba(168, 168, 174, 255);

/// Every text colour on the plate it is drawn on (R14).
#[cfg(test)]
pub(crate) const PAIRS: &[(Rgba, Rgba)] = &[(TEXT, MENU), (TEXT, HOT), (HEAD, MENU), (DISABLED, MENU)];

// The layout at 100 %.
const PAD_Y: f32 = 5.0;
const PAD_X: f32 = 5.0;
const ROW: f32 = 24.0;
const SEP: f32 = 9.0;
/// The toggle marks' column.
const GUTTER: f32 = 22.0;
const INDENT: f32 = 14.0;
const RIGHT: f32 = 14.0;
const TEXT_PX: f32 = 13.0;
const MIN_W: f32 = 140.0;
const MAX_W: f32 = 320.0;
const RADIUS: f32 = 8.0;

/// How the menu is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuLayout {
    /// 1.0 at 100 % display scale.
    pub scale: f32,
    /// The hovered item's id: highlighted.
    pub hover: Option<i32>,
}

/// Where things landed in a menu frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuDrawn {
    /// The enabled, visible, non-separator items' rows in physical px with their dbusmenu ids.
    pub hits: Vec<(Rect, i32)>,
}

impl MenuDrawn {
    /// The item id at (x, y), if any.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<i32> {
        self.hits.iter().find(|(r, _)| inside(*r, x, y)).map(|h| h.1)
    }
}

fn px(v: f32, s: f32) -> f32 {
    (v * s).round()
}

/// The rows to draw with their depth: visible items, children after their parent; no separator first, last or
/// twice in a row.
fn rows(items: &[MenuItem]) -> Vec<(&MenuItem, usize)> {
    fn walk<'a>(items: &'a [MenuItem], depth: usize, out: &mut Vec<(&'a MenuItem, usize)>) {
        for it in items.iter().filter(|i| i.visible) {
            if it.separator && out.last().is_none_or(|l| l.0.separator) {
                continue;
            }
            out.push((it, depth));
            walk(&it.children, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(items, 0, &mut out);
    while out.last().is_some_and(|l| l.0.separator) {
        out.pop();
    }
    out
}

fn row_h(it: &MenuItem, s: f32) -> f32 {
    px(if it.separator { SEP } else { ROW }, s)
}

/// Where the label starts.
fn text_x(depth: usize, s: f32) -> f32 {
    px(PAD_X + GUTTER, s) + px(INDENT, s) * depth as f32
}

fn weight(it: &MenuItem) -> Weight {
    if it.children.is_empty() { Weight::Regular } else { Weight::Bold }
}

/// The popup's size in physical px for `items` at `scale` (labels measured with `fonts`, clipped to a maximum width).
#[must_use]
pub fn menu_size(fonts: &Fonts, items: &[MenuItem], scale: f32) -> (u32, u32) {
    let s = scale.max(0.1);
    let rows = rows(items);
    let widest = rows
        .iter()
        .filter(|r| !r.0.separator)
        .map(|&(it, depth)| text_x(depth, s) + fonts.measure(&it.label, TEXT_PX * s, weight(it)) + px(RIGHT, s))
        .fold(0.0, f32::max);
    let w = widest.clamp(px(MIN_W, s), px(MAX_W, s)).ceil();
    let h = 2.0 * px(PAD_Y, s) + rows.iter().map(|r| row_h(r.0, s)).sum::<f32>();
    (w as u32, h as u32)
}

/// Draws the menu into `pm` (cleared first; sized by [`menu_size`]).
pub fn draw_menu(pm: &mut Pixmap, fonts: &mut Fonts, items: &[MenuItem], layout: &MenuLayout) -> MenuDrawn {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let s = layout.scale.max(0.1);
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let sw = s.round().max(1.0);
    if let Some(p) = rrect(0.0, 0.0, w, h, px(RADIUS, s)) {
        fill(pm, &p, MENU);
    }
    if let Some(p) = rrect(sw / 2.0, sw / 2.0, w - sw, h - sw, px(RADIUS, s) - sw / 2.0) {
        stroke(pm, &p, EDGE, sw);
    }
    let pad_x = px(PAD_X, s);
    let tpx = TEXT_PX * s;
    let mut drawn = MenuDrawn::default();
    let mut y = px(PAD_Y, s);
    for (it, depth) in rows(items) {
        let rh = row_h(it, s);
        if it.separator {
            let ly = (y + rh / 2.0).floor();
            let x0 = text_x(depth, s) - px(GUTTER / 2.0, s);
            if let Some(r) = tiny_skia::Rect::from_xywh(x0, ly, w - pad_x - x0, sw) {
                pm.fill_rect(r, &paint(FAINT), Transform::identity(), None);
            }
            y += rh;
            continue;
        }
        let actionable = it.enabled && it.children.is_empty();
        let row = (pad_x, y, w - 2.0 * pad_x, rh);
        if actionable {
            if layout.hover == Some(it.id)
                && let Some(p) = rrect(row.0, row.1, row.2, row.3, px(5.0, s))
            {
                fill(pm, &p, HOT);
            }
            drawn.hits.push((row, it.id));
        }
        let color = if !it.enabled {
            DISABLED
        } else if it.children.is_empty() {
            TEXT
        } else {
            HEAD
        };
        let tx = text_x(depth, s);
        let cy = y + rh / 2.0;
        mark(pm, it.toggle, tx - px(GUTTER / 2.0, s), cy, s, color);
        let room = w - tx - px(RIGHT, s);
        if room > 0.0 {
            let label = fonts.fit(&it.label, tpx, weight(it), room);
            fonts.draw(pm, &label, tx, baseline(cy, tpx), tpx, weight(it), color);
        }
        y += rh;
    }
    drawn
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c.skia());
    p.anti_alias = true;
    p
}

/// A checkmark when checked; a radio ring, filled when on.
fn mark(pm: &mut Pixmap, t: Toggle, cx: f32, cy: f32, s: f32, c: Rgba) {
    let st = Stroke { width: 1.6 * s, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
    match t {
        Toggle::None | Toggle::Check(false) => {}
        Toggle::Check(true) => {
            let mut b = PathBuilder::new();
            b.move_to(cx - 4.0 * s, cy + 0.2 * s);
            b.line_to(cx - 1.2 * s, cy + 3.0 * s);
            b.line_to(cx + 4.2 * s, cy - 3.6 * s);
            if let Some(p) = b.finish() {
                pm.stroke_path(&p, &paint(c), &st, Transform::identity(), None);
            }
        }
        Toggle::Radio(on) => {
            if let Some(p) = PathBuilder::from_circle(cx, cy, 4.2 * s) {
                pm.stroke_path(&p, &paint(if on { c } else { FAINT }), &Stroke { width: 1.3 * s, ..Stroke::default() }, Transform::identity(), None);
            }
            if on && let Some(p) = PathBuilder::from_circle(cx, cy, 2.0 * s) {
                fill(pm, &p, c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    fn it(id: i32, label: &str) -> MenuItem {
        MenuItem { id, label: label.into(), enabled: true, visible: true, ..MenuItem::default() }
    }

    fn sep(id: i32) -> MenuItem {
        MenuItem { separator: true, ..it(id, "") }
    }

    /// fcitx5's menu as its tray item gives it, with a submenu.
    fn fcitx() -> Vec<MenuItem> {
        vec![
            MenuItem {
                children: vec![
                    MenuItem { toggle: Toggle::Radio(true), ..it(11, "Hangul") },
                    MenuItem { toggle: Toggle::Radio(false), ..it(12, "Keyboard - English (US)") },
                ],
                ..it(10, "Input Method")
            },
            sep(1),
            MenuItem { toggle: Toggle::Check(true), ..it(2, "Virtual Keyboard") },
            MenuItem { enabled: false, ..it(3, "Restart (disabled)") },
            MenuItem { visible: false, ..it(4, "Hidden") },
            sep(5),
            sep(6),
            it(7, "Configure"),
            it(8, "Exit"),
            sep(9),
        ]
    }

    #[test]
    fn rows_follow_the_visible_items_with_children_inline() {
        let items = fcitx();
        let rows: Vec<(i32, usize)> = rows(&items).iter().map(|r| (r.0.id, r.1)).collect();
        assert_eq!(rows, [(10, 0), (11, 1), (12, 1), (1, 0), (2, 0), (3, 0), (5, 0), (7, 0), (8, 0)], "hidden 4, the doubled 6 and the trailing 9 out");
        let lead = [sep(1), it(2, "a")];
        assert_eq!(super::rows(&lead).len(), 1, "no leading separator");
    }

    #[test]
    fn size_and_hits_match_the_rows() {
        let fonts = Fonts::new(&[], &[]);
        let items = fcitx();
        let (w, h) = menu_size(&fonts, &items, 1.25);
        assert_eq!(w, 175, "the minimum width without fonts");
        assert_eq!(h as f32, 2.0 * 6.0 + 7.0 * 30.0 + 2.0 * 11.0);
        let mut pm = Pixmap::new(w, h).unwrap();
        let mut fonts = fonts;
        let d = draw_menu(&mut pm, &mut fonts, &items, &MenuLayout { scale: 1.25, hover: Some(2) });
        let ids: Vec<i32> = d.hits.iter().map(|h| h.1).collect();
        assert_eq!(ids, [11, 12, 2, 7, 8], "not the heading, the separators, the disabled or the hidden");
        let (r, _) = d.hits[0];
        assert_eq!(r, (6.0, 6.0 + 30.0, w as f32 - 12.0, 30.0));
        assert_eq!(d.at(r.0 + 5.0, r.1 + 29.0), Some(11));
        assert_eq!(d.at(r.0 + 5.0, r.1 + 30.0), Some(12));
        for pair in d.hits.windows(2) {
            assert!(pair[0].0.1 + pair[0].0.3 <= pair[1].0.1, "rows do not overlap");
        }
        // the hovered row is lit
        let (hr, _) = d.hits[2];
        let c = pm.pixel((hr.0 + hr.2 - 4.0) as u32, (hr.1 + hr.3 / 2.0) as u32).unwrap();
        assert_eq!((c.red(), c.green(), c.blue()), (HOT.0, HOT.1, HOT.2));
    }

    #[test]
    fn long_labels_are_clipped_and_empty_menus_still_draw() {
        let fonts = testkit::system_fonts().unwrap_or_else(|| Fonts::new(&[], &[]));
        let (w, _) = menu_size(&fonts, &[it(1, &"wide ".repeat(200))], 1.0);
        assert!(w <= 320);
        let (w, h) = menu_size(&fonts, &[], 1.0);
        let mut pm = Pixmap::new(w, h).unwrap();
        let mut fonts = fonts;
        assert!(draw_menu(&mut pm, &mut fonts, &[], &MenuLayout { scale: 1.0, hover: None }).hits.is_empty());
    }

    #[test]
    fn preview() {
        let Some(mut fonts) = testkit::system_fonts() else { return };
        let items = fcitx();
        for (s, name) in [(1.25, "menu-1.25.png"), (1.0, "menu-1.0.png")] {
            let (w, h) = menu_size(&fonts, &items, s);
            let mut pm = Pixmap::new(w, h).unwrap();
            draw_menu(&mut pm, &mut fonts, &items, &MenuLayout { scale: s, hover: Some(7) });
            testkit::shot(name, &pm);
        }
    }
}
