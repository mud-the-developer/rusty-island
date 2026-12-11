//! The dock (Linux): a plate of app icons at the bottom centre, a running dot under running apps, the focused app
//! highlighted, and above the hovered icon a tooltip with its name. The surface is taller than the plate to leave
//! room for the tooltip; that room is transparent and outside the input region.

use crate::{Fonts, Rect, inside};
use island_core::dock::DockItem;
use tiny_skia::Pixmap;

/// The dock surface's geometry in physical px for a number of items.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DockSize {
    /// The surface (and buffer) size: the plate, the bottom margin under it and the tooltip room above it.
    pub w: u32,
    pub h: u32,
    /// The plate inside the surface: the input region.
    pub plate: Rect,
    /// The exclusive zone: from the surface's bottom edge to the plate's top (plate height + bottom margin).
    pub zone: u32,
}

/// How the dock is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockLayout {
    /// The icons' size in px at 100 % (`[dock] icon_px`).
    pub icon_px: f32,
    /// 1.0 at 100 % display scale (the island's R3 draw scale).
    pub scale: f32,
    /// The hovered item's index: highlighted, with its tooltip.
    pub hover: Option<usize>,
}

/// Where things landed in a dock frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DockDrawn {
    /// Each item's icon cell in physical px with its index into the items.
    pub hits: Vec<(Rect, usize)>,
}

impl DockDrawn {
    /// The item at (x, y), if any.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        self.hits.iter().find(|(r, _)| inside(*r, x, y)).map(|h| h.1)
    }
}

/// The surface geometry for `n_items` icons of `icon_px` (at 100 %) at `scale`. Pure: the surface resizes when this
/// changes.
#[must_use]
pub fn dock_size(n_items: usize, icon_px: f32, scale: f32) -> DockSize {
    let _ = (n_items, icon_px, scale);
    todo!("D: the dock geometry") // contract stub
}

/// Draws the dock into `pm` (cleared first; sized by [`dock_size`] for `items.len()`).
pub fn draw_dock(pm: &mut Pixmap, fonts: &mut Fonts, items: &[DockItem], layout: &DockLayout) -> DockDrawn {
    let _ = (pm, fonts, items, layout);
    todo!("D: the dock renderer") // contract stub
}
