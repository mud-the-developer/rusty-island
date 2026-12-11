//! The control center's panel (milestone 4, W2 owns this file), its glyph and the do-not-disturb bell on the bar, and
//! the do-not-disturb mark in the compact notch. Everything pub here is exported from the crate root.
//!
//! Frozen for the other slices: the `pub(crate)` hooks below, which `draw_bar` and `draw_island` call. W2 shapes
//! `draw_control` / `control_size` / their types freely (only `linux/control.rs` calls them).

use crate::{IslandView, Rect, text::Fonts};
use island_core::{control::ControlState, i18n::Lang};
use tiny_skia::Pixmap;

/// How the panel is laid out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlLayout {
    pub scale: f32,
    pub lang: Lang,
}

/// Where things landed in a panel frame. W2 picks the hit type.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlDrawn {
    pub hits: Vec<Rect>,
}

/// The panel's buffer size in physical px for `state`.
#[must_use]
pub fn control_size(fonts: &Fonts, state: &ControlState, layout: &ControlLayout) -> (u32, u32) {
    let _ = (fonts, state, layout);
    todo!("contract stub (W2)")
}

/// Draws the panel into `pm` (cleared first).
pub fn draw_control(pm: &mut Pixmap, fonts: &mut Fonts, state: &ControlState, layout: &ControlLayout) -> ControlDrawn {
    let _ = (pm, fonts, state, layout);
    todo!("contract stub (W2)")
}

/// The control-center glyph's content width on the bar in physical px at scale `s`; 0 leaves it out.
pub(crate) fn bar_glyph_width(s: f32) -> f32 {
    // contract stub (W2): not on the bar yet
    let _ = s;
    0.0
}

/// Draws the control-center glyph with its left edge at `x`, centred on `cy`; `open`: the panel is open.
pub(crate) fn draw_bar_glyph(pm: &mut Pixmap, x: f32, cy: f32, s: f32, open: bool) {
    // contract stub (W2)
    let _ = (pm, x, cy, s, open);
}

/// The do-not-disturb bell's content width on the bar (drawn only while it is on); 0 leaves it out.
pub(crate) fn bell_width(s: f32) -> f32 {
    // contract stub (W2): not on the bar yet
    let _ = s;
    0.0
}

/// Draws the bell with its left edge at `x`, centred on `cy`.
pub(crate) fn draw_bell(pm: &mut Pixmap, x: f32, cy: f32, s: f32) {
    // contract stub (W2)
    let _ = (pm, x, cy, s);
}

/// Marks do not disturb in the compact notch body `rect` at opacity `a` (only called while it is on).
pub(crate) fn draw_dnd_mark(pm: &mut Pixmap, v: &IslandView, rect: Rect, a: f32) {
    // contract stub (W2): no mark
    let _ = (pm, v, rect, a);
}
