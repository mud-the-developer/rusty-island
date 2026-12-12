//! The app drawer's catalogue and grid, in logical pixels. The platform supplies the catalogue and input; drawing
//! and hit testing use the same geometry, including partially visible rows during smooth scrolling.

use crate::launcher::{App, History, providers};
use std::{cmp::Reverse, ops::Range};

pub type Rect = (f32, f32, f32, f32);

pub const ICON: f32 = 64.0;
pub const ROW: f32 = 112.0;
const MARGIN: f32 = 24.0;
const FIELD_H: f32 = 56.0;
const FIELD_GAP: f32 = 16.0;
const MAX_COLS: usize = 7;
const MAX_ROWS: f32 = 10.0;
const TILE_INSET: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Field,
    Tile(usize),
    Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    First,
    Last,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub field: Rect,
    pub viewport: Rect,
    pub columns: usize,
    pitch: f32,
}

impl Grid {
    #[must_use]
    pub fn new((w, h): (u32, u32)) -> Self {
        let (w, h) = (w as f32, h as f32);
        let available = (w - 2.0 * MARGIN).max(w.min(ROW));
        let columns = ((available / ROW) as usize).clamp(1, MAX_COLS);
        let pitch = available.min(ROW);
        let width = columns as f32 * pitch;
        let x = (w - width) / 2.0;
        let field_h = FIELD_H.min(h);
        let gap = FIELD_GAP.min(h - field_h);
        let height = (h - field_h - gap - 2.0 * MARGIN).clamp(0.0, MAX_ROWS * ROW);
        let y = (h - field_h - gap - height) / 2.0;
        Self { field: (x, y, width, field_h), viewport: (x, y + field_h + gap, width, height), columns, pitch }
    }

    fn max_scroll(self, len: usize) -> f32 {
        (len.div_ceil(self.columns) as f32 * ROW - self.viewport.3).max(0.0)
    }

    /// A tile's hit and paint rectangle in surface coordinates; the viewport clips it at either end.
    #[must_use]
    pub fn tile(self, index: usize, scroll: f32) -> Rect {
        let inset = TILE_INSET.min(self.pitch / 4.0);
        let x = self.viewport.0 + (index % self.columns) as f32 * self.pitch + inset;
        let y = self.viewport.1 + (index / self.columns) as f32 * ROW - scroll + TILE_INSET;
        (x, y, self.pitch - 2.0 * inset, ROW - 2.0 * TILE_INSET)
    }

    /// Visible tiles, or those in the adjoining `screens` viewports as well.
    #[must_use]
    pub fn visible(self, len: usize, scroll: f32, screens: usize) -> Range<usize> {
        if self.viewport.3 == 0.0 {
            return 0..0;
        }
        let extra = self.viewport.3 * screens as f32;
        let row = |y: f32| (y as usize * self.columns).min(len);
        row(((scroll - extra) / ROW).floor())..row(((scroll + self.viewport.3 + extra) / ROW).ceil())
    }

    #[must_use]
    pub fn hit(self, len: usize, scroll: f32, x: f32, y: f32) -> Hit {
        if inside(self.field, x, y) {
            return Hit::Field;
        }
        if inside(self.viewport, x, y) {
            let row = ((y - self.viewport.1 + scroll) / ROW) as usize;
            let col = ((x - self.viewport.0) / self.pitch) as usize;
            let i = row * self.columns + col;
            if i < len && inside(self.tile(i, scroll), x, y) {
                return Hit::Tile(i);
            }
        }
        Hit::Outside
    }

    /// Top and length of the scrollbar thumb relative to the viewport, only when it overflows.
    #[must_use]
    pub fn thumb(self, len: usize, scroll: f32) -> Option<(f32, f32)> {
        let max = self.max_scroll(len);
        let h = self.viewport.3;
        if max == 0.0 || h == 0.0 {
            return None;
        }
        let thumb = (h * h / (max + h)).clamp(12.0_f32.min(h), h);
        Some(((h - thumb) * scroll / max, thumb))
    }
}

fn inside((rx, ry, w, h): Rect, x: f32, y: f32) -> bool {
    x >= rx && x < rx + w && y >= ry && y < ry + h
}

#[derive(Debug, Default)]
pub struct Drawer {
    apps: Vec<App>,
    order: Vec<usize>,
    selected: usize,
    scroll: f32,
}

impl Drawer {
    pub fn set_apps(&mut self, mut apps: Vec<App>) {
        apps.sort_by_cached_key(|a| a.name.to_lowercase());
        self.apps = apps;
        self.order.clear();
        self.selected = 0;
        self.scroll = 0.0;
    }

    pub fn filter(&mut self, query: &str, history: &History) {
        let q = query.trim();
        self.order.clear();
        if q.is_empty() {
            self.order.extend(0..self.apps.len());
        } else {
            let mut scored: Vec<_> = self.apps.iter().enumerate().filter_map(|(i, a)| providers::app_score(q, a, history).map(|s| (i, s))).collect();
            scored.sort_by_key(|&(_, score)| Reverse(score));
            self.order.extend(scored.into_iter().map(|(i, _)| i));
        }
        self.selected = 0;
        self.scroll = 0.0;
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.order.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// An app and its stable catalogue index (the icon cache key), given a tile index in filtered order.
    #[must_use]
    pub fn app(&self, tile: usize) -> Option<(usize, &App)> {
        let &i = self.order.get(tile)?;
        Some((i, &self.apps[i]))
    }

    #[must_use]
    pub fn selected(&self) -> usize {
        self.selected
    }

    #[must_use]
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// Pointer scrolling never changes or reveals the keyboard selection.
    pub fn scroll_by(&mut self, grid: Grid, delta: f32) -> bool {
        let next = (self.scroll + delta).clamp(0.0, grid.max_scroll(self.len()));
        let moved = next != self.scroll;
        self.scroll = next;
        moved
    }

    /// Reflow may shorten the catalogue; keep the offset in bounds without following the selection.
    pub fn clamp_scroll(&mut self, grid: Grid) {
        self.scroll_by(grid, 0.0);
    }

    /// Horizontal moves stay within their row; vertical moves keep the column or use the last tile in a short row.
    pub fn navigate(&mut self, grid: Grid, movement: Move) -> bool {
        if self.is_empty() {
            return false;
        }
        let last = self.len() - 1;
        let (row, col) = (self.selected / grid.columns, self.selected % grid.columns);
        let last_row = last / grid.columns;
        let page = ((grid.viewport.3 / ROW) as usize).max(1);
        let in_row = |r: usize| (r * grid.columns + col).min(last);
        let next = match movement {
            Move::Left if col > 0 => self.selected - 1,
            Move::Right if col + 1 < grid.columns => (self.selected + 1).min(last),
            Move::Up => in_row(row.saturating_sub(1)),
            Move::Down => in_row((row + 1).min(last_row)),
            Move::PageUp => in_row(row.saturating_sub(page)),
            Move::PageDown => in_row((row + page).min(last_row)),
            Move::First => 0,
            Move::Last => last,
            _ => self.selected,
        };
        let changed = next != self.selected;
        self.selected = next;
        let top = (next / grid.columns) as f32 * ROW;
        let reveal = self.scroll.clamp(top + ROW.min(grid.viewport.3) - grid.viewport.3, top);
        self.scroll_by(grid, reveal - self.scroll) || changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalogue(names: impl IntoIterator<Item = String>) -> Drawer {
        let mut state = Drawer::default();
        state.set_apps(names.into_iter().enumerate().map(|(i, name)| App { id: i.to_string(), name, ..App::default() }).collect());
        state.filter("", &History::default());
        state
    }

    #[test]
    fn grid_fits_up_to_seven_columns_with_room_for_margins() {
        for (width, columns) in [(80, 1), (271, 1), (272, 2), (500, 4), (1536, 7)] {
            let grid = Grid::new((width, 864));
            assert_eq!(grid.columns, columns);
            let (x, y, w, h) = grid.viewport;
            assert_eq!(2.0 * x + w, width as f32);
            assert_eq!(y + h, 840.0);
            let first = grid.tile(0, 0.0);
            assert!(first.0 >= x && first.0 + first.2 <= x + w);
            assert_eq!(grid.tile(columns, 0.0).1 - first.1, ROW);
        }
    }

    #[test]
    fn navigation_respects_rows_and_pages_even_with_a_short_last_row() {
        let mut state = catalogue((0..14).map(|i| format!("app {i:02}")));
        let grid = Grid::new((500, 344)); // four columns, two complete rows per page
        for (movement, selected) in [
            (Move::Left, 0),
            (Move::Right, 1),
            (Move::Right, 2),
            (Move::Right, 3),
            (Move::Right, 3),
            (Move::Down, 7),
            (Move::Left, 6),
            (Move::PageDown, 13),
            (Move::Right, 13),
            (Move::Left, 12),
            (Move::Up, 8),
            (Move::PageUp, 0),
            (Move::Last, 13),
            (Move::First, 0),
        ] {
            state.navigate(grid, movement);
            assert_eq!(state.selected(), selected, "{movement:?}");
        }
    }

    #[test]
    fn scrolling_is_free_and_clamped_until_keyboard_navigation() {
        let mut state = catalogue((0..20).map(|i| format!("app {i:02}")));
        let grid = Grid::new((500, 344));
        assert!(state.scroll_by(grid, 19.75));
        assert_eq!((state.scroll(), state.selected()), (19.75, 0));
        state.scroll_by(grid, 10_000.0);
        assert_eq!((state.scroll(), state.selected()), (336.0, 0));
        assert!(!state.scroll_by(grid, 1.0));
        assert!(state.navigate(grid, Move::Right));
        assert_eq!((state.scroll(), state.selected()), (0.0, 1));
        state.navigate(grid, Move::Last);
        assert_eq!((state.scroll(), state.selected()), (336.0, 19));
        state.scroll_by(grid, -1000.0);
        assert_eq!((state.scroll(), state.selected()), (0.0, 19));
        assert!(state.navigate(grid, Move::Last), "navigation reveals even when already selected");
        assert_eq!(state.scroll(), 336.0);
        state.clamp_scroll(Grid::new((1536, 864)));
        assert_eq!(state.scroll(), 0.0);
    }

    #[test]
    fn filtering_is_alphabetical_then_stably_score_ordered_without_a_cap() {
        let names = ["zebra", "ZEBRA", "the fox", "fox den", "fox", "unrelated"];
        let mut state = catalogue(names.map(str::to_string).into_iter().chain((0..9).map(|i| format!("fox {i}"))));
        let names = |d: &Drawer| (0..d.len()).map(|i| d.app(i).unwrap().1.name.clone()).collect::<Vec<_>>();
        let blank = names(&state);
        assert_eq!(&blank[..3], ["fox", "fox 0", "fox 1"]);
        assert_eq!(&blank[blank.len() - 2..], ["zebra", "ZEBRA"]);
        state.filter(" fox ", &History::default());
        let found = names(&state);
        assert_eq!(found.len(), 12);
        assert_eq!([found[0].as_str(), found[1].as_str(), found[10].as_str(), found[11].as_str()], ["fox", "fox 0", "fox den", "the fox"]);
        state.filter("no match", &History::default());
        assert!(state.is_empty());
    }

    #[test]
    fn hit_checks_field_tiles_gaps_and_viewport_clipping() {
        let grid = Grid::new((500, 344));
        let (x, y, _, _) = grid.field;
        assert_eq!(grid.hit(9, 0.0, x + 2.0, y + 2.0), Hit::Field);
        let (x, y, _, _) = grid.tile(0, 0.0);
        assert_eq!(grid.hit(9, 0.0, x + 2.0, y + 2.0), Hit::Tile(0));
        assert_eq!(grid.hit(9, 112.0, x + 2.0, y + 2.0), Hit::Tile(4));
        assert_eq!(grid.hit(9, 0.0, x - 1.0, y + 2.0), Hit::Outside);
        assert_eq!(grid.hit(9, 112.0, x + ROW + 5.0, y + ROW + 2.0), Hit::Outside, "empty slot in short last row");
        assert_eq!(grid.hit(9, 20.0, x + 2.0, y - 5.0), Hit::Outside, "clipped part of first tile");
        assert_eq!(grid.visible(40, 115.0, 0), 4..16);
        assert_eq!(grid.visible(40, 115.0, 1), 0..24);
    }
}
