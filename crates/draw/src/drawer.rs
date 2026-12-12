//! Paints the full-output app drawer. The catalogue and hit geometry come from core; a reusable viewport pixmap
//! clips partially visible tiles without drawing over the search field or the surrounding scrim.

use crate::{
    Fonts, Rect, Rgba, Weight,
    dock::{chip, letter_color, paint_icon},
    island::{EDGE, TEXT, fill, rrect, stroke},
    launcher::{PANEL, SEL, centered, search_field},
};
use island_core::{
    Icon,
    drawer::{Drawer, Grid, ICON},
    i18n::{self, Key, Lang},
};
use tiny_skia::{Pixmap, PixmapPaint, Transform};

const SCRIM: Rgba = Rgba(12, 12, 14, 214);
const HOVER: Rgba = Rgba(43, 43, 48, 255);
const THUMB: Rgba = Rgba(225, 225, 232, 130);
const LABEL: f32 = 14.0;

#[cfg(test)]
pub(crate) const PAIRS: &[(Rgba, Rgba)] = &[(TEXT, PANEL), (TEXT, SEL), (TEXT, HOVER), (TEXT, Rgba(51, 51, 53, 255))]; // scrim over white

pub struct DrawerView<'a> {
    pub state: &'a Drawer,
    /// The catalogue has arrived, even if it contains no apps.
    pub loaded: bool,
    pub grid: Grid,
    pub query: &'a str,
    pub preedit: &'a str,
    pub hover: Option<usize>,
    pub scale: f32,
    pub lang: Lang,
}

#[derive(Default)]
pub struct DrawerPainter {
    viewport: Option<Pixmap>,
}

impl DrawerPainter {
    /// Paints the overlay and returns the search caret, in buffer pixels. Icons are borrowed by catalogue index.
    pub fn draw<'a>(&mut self, pm: &mut Pixmap, fonts: &mut Fonts, v: &DrawerView, icon: impl Fn(usize) -> Option<&'a Icon>) -> Rect {
        let s = v.scale;
        pm.fill(SCRIM.skia());
        let field = scaled(v.grid.field, s);
        let (x, y, w, h) = field;
        let sw = s.round().max(1.0);
        if let Some(p) = rrect(x, y, w, h, 16.0 * s) {
            fill(pm, &p, PANEL);
        }
        if let Some(p) = rrect(x + sw / 2.0, y + sw / 2.0, w - sw, h - sw, 16.0 * s - sw / 2.0) {
            stroke(pm, &p, EDGE, sw);
        }
        let caret = search_field(pm, fonts, field, s, v.query, v.preedit, i18n::t(v.lang, Key::SearchApps));
        if !v.loaded {
            return caret;
        }

        let (x, y, w, h) = scaled(v.grid.viewport, s);
        if w == 0.0 || h == 0.0 {
            return caret;
        }
        if v.state.is_empty() {
            let label = fonts.fit(i18n::t(v.lang, Key::NoMatchingApps), LABEL * s, Weight::Regular, w);
            centered(fonts, pm, &label, x + w / 2.0, y + h / 2.0, LABEL * s, Weight::Regular, TEXT);
            return caret;
        }
        if self.viewport.as_ref().is_none_or(|p| p.width() != w as u32 || p.height() != h as u32) {
            self.viewport = Pixmap::new(w as u32, h as u32);
        }
        let Some(tiles) = self.viewport.as_mut() else { return caret };
        tiles.fill(tiny_skia::Color::TRANSPARENT);
        let scroll = v.state.scroll();
        for i in v.grid.visible(v.state.len(), scroll, 0) {
            let Some((index, app)) = v.state.app(i) else { continue };
            let (tx, ty, tw, th) = scaled(v.grid.tile(i, scroll), s);
            let tile = (tx - x, ty - y, tw, th);
            let plate = if i == v.state.selected() {
                Some(SEL)
            } else if Some(i) == v.hover {
                Some(HOVER)
            } else {
                None
            };
            if let Some(c) = plate
                && let Some(p) = rrect(tile.0, tile.1, tw, th, 13.0 * s)
            {
                fill(tiles, &p, c);
            }
            let side = (ICON * s).round().min(tw);
            let cx = tile.0 + tw / 2.0;
            let (ix, iy) = ((cx - side / 2.0).round(), tile.1 + (4.0 * s).round());
            if let Some(icon) = icon(index) {
                paint_icon(tiles, icon, ix, iy, side, 1.0);
            } else {
                let Rgba(r, g, b, a) = letter_color(&app.id);
                chip(tiles, fonts, &app.name, ix, iy, side, Rgba(r / 2, g / 2, b / 2, a));
            }
            name(tiles, fonts, app.name.trim(), cx, (tw - 8.0 * s).max(0.0), tile.1 + 82.0 * s, s);
        }
        pm.draw_pixmap(x as i32, y as i32, tiles.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        if let Some((top, len)) = v.grid.thumb(v.state.len(), scroll) {
            let width = (3.0 * s).round().max(1.0);
            if let Some(p) = rrect(x + w + (7.0 * s).round(), y + top * s, width, len * s, width / 2.0) {
                fill(pm, &p, THUMB);
            }
        }
        caret
    }
}

fn scaled((x, y, w, h): Rect, s: f32) -> Rect {
    let (left, top) = ((x * s).round(), (y * s).round());
    (left, top, ((x + w) * s).round() - left, ((y + h) * s).round() - top)
}

fn name(pm: &mut Pixmap, fonts: &mut Fonts, name: &str, cx: f32, room: f32, cy: f32, s: f32) {
    let px = LABEL * s;
    let end = fonts.fitting_prefix(name, px, Weight::Regular, room);
    if end == name.len() {
        centered(fonts, pm, name, cx, cy + 8.0 * s, px, Weight::Regular, TEXT);
    } else {
        let (first, rest) = wrap(name, end);
        centered(fonts, pm, first, cx, cy, px, Weight::Regular, TEXT);
        let second = fonts.fit(rest, px, Weight::Regular, room);
        centered(fonts, pm, &second, cx, cy + 16.0 * s, px, Weight::Regular, TEXT);
    }
}

fn wrap(name: &str, end: usize) -> (&str, &str) {
    // Keep the last word together when it would otherwise be split; long words and Hangul also break at glyph boundaries.
    let end = if name[end..].starts_with(char::is_whitespace) { end } else { name[..end].rfind(char::is_whitespace).filter(|&i| i > 0).unwrap_or(end) };
    (name[..end].trim_end(), name[end..].trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;
    use island_core::{
        drawer::Hit,
        launcher::{App, History},
    };

    #[test]
    fn grid_and_field_stay_aligned_at_integer_and_fractional_scale() {
        for (logical, scale, columns) in [((320, 360), 1.0_f32, 2), ((501, 341), 1.25, 4), ((1536, 864), 1.5, 7), ((270, 300), 2.0, 1)] {
            let grid = Grid::new(logical);
            let mut state = Drawer::default();
            let app = App { id: "k".into(), name: "Launch a program with a really long application name 시작하는앱".into(), ..App::default() };
            state.set_apps(vec![app]);
            state.filter("", &History::default());
            let mut pm = Pixmap::new((logical.0 as f32 * scale).round() as u32, (logical.1 as f32 * scale).round() as u32).unwrap();
            let mut paint = DrawerPainter::default();
            let mut fonts = Fonts::new(&[], &[]);
            let frame = DrawerView { state: &state, loaded: true, grid, query: "", preedit: "", hover: None, scale, lang: Lang::Ko };
            let caret = paint.draw(&mut pm, &mut fonts, &frame, |_| None);
            assert_eq!(grid.columns, columns);
            let (x, y, w, _) = grid.tile(0, 0.0);
            assert_eq!(grid.hit(1, 0.0, x + w / 2.0, y + 30.0), Hit::Tile(0));
            assert_eq!(pm.pixel(((x + w / 2.0) * scale) as u32, ((y + 30.0) * scale) as u32).unwrap().alpha(), 255);
            assert_eq!(grid.hit(1, 0.0, caret.0 / scale, caret.1 / scale), Hit::Field);
            assert_eq!(pm.pixel(0, 0).unwrap().alpha(), SCRIM.3);
            let empty = Drawer::default();
            paint.draw(&mut pm, &mut fonts, &DrawerView { state: &empty, ..frame }, |_| None);
            assert_eq!(pm.pixel(((x + w / 2.0) * scale) as u32, ((y + 30.0) * scale) as u32).unwrap().alpha(), SCRIM.3);
        }
    }

    #[test]
    fn the_empty_label_only_appears_after_the_catalogue_arrives() {
        let Some(mut fonts) = crate::testkit::system_fonts() else { return };
        let state = Drawer::default();
        let grid = Grid::new((320, 360));
        let mut pm = Pixmap::new(320, 360).unwrap();
        let mut painter = DrawerPainter::default();
        let view = DrawerView { state: &state, loaded: false, grid, query: "", preedit: "", hover: None, scale: 1.0, lang: Lang::En };
        let grid_has_ink = |pm: &Pixmap| {
            let top = grid.viewport.1 as usize * pm.width() as usize;
            pm.pixels()[top..].iter().any(|pixel| pixel.alpha() > SCRIM.3)
        };
        let caret = painter.draw(&mut pm, &mut fonts, &view, |_| None);
        assert!(pm.pixel(caret.0 as u32, (caret.1 + caret.3 / 2.0) as u32).unwrap().alpha() > SCRIM.3, "the field is live while loading");
        assert!(!grid_has_ink(&pm), "no empty message while loading");
        painter.draw(&mut pm, &mut fonts, &DrawerView { loaded: true, ..view }, |_| None);
        assert!(grid_has_ink(&pm), "a finished empty catalogue has a visible label");
    }

    #[test]
    fn names_break_at_spaces_or_at_utf8_boundaries_for_long_words() {
        assert_eq!(wrap("Open Camera App", "Open Cam".len()), ("Open", "Camera App"));
        assert_eq!(wrap("Open Camera App", "Open Camera".len()), ("Open Camera", "App"));
        assert_eq!(wrap("긴이름을사용하는앱", "긴이름".len()), ("긴이름", "을사용하는앱"));
    }
}
