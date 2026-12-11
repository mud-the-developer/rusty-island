//! A tray item's menu (Linux): a plate listing the visible items with their toggle marks, disabled ones dimmed,
//! separators as lines and submenus inline as indented groups. Drawn into the tray popup's surface.

use crate::{Fonts, Rect, inside};
use island_core::menu::MenuItem;
use tiny_skia::Pixmap;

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

/// The popup's size in physical px for `items` at `scale` (labels measured with `fonts`, clipped to a maximum width).
#[must_use]
pub fn menu_size(fonts: &Fonts, items: &[MenuItem], scale: f32) -> (u32, u32) {
    let _ = (fonts, items, scale);
    todo!("D: the menu geometry") // contract stub
}

/// Draws the menu into `pm` (cleared first; sized by [`menu_size`]).
pub fn draw_menu(pm: &mut Pixmap, fonts: &mut Fonts, items: &[MenuItem], layout: &MenuLayout) -> MenuDrawn {
    let _ = (pm, fonts, items, layout);
    todo!("D: the menu renderer") // contract stub
}
