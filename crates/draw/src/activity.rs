//! The live activities in the notch (milestone 4, W1 owns this file): the OSD bar and number, the 한/EN flash, the
//! charging and low-battery battery, the 5G compact / expanded sparklines, and the camera and microphone dots beside
//! the notch. Called by `draw_island` (the hooks there are frozen); the pill's size comes from
//! `island_core::activity::size`.

use crate::{Drawn, IslandView, Rect, text::Fonts};
use island_core::activity::Activity;
use tiny_skia::Pixmap;

/// Draws `a` inside the notch body `rect` (the notch's black is drawn already); may add click targets to `drawn`.
pub(crate) fn draw(pm: &mut Pixmap, fonts: &mut Fonts, v: &IslandView, a: &Activity, rect: Rect, drawn: &mut Drawn) {
    let _ = (pm, fonts, v, a, rect, drawn);
    todo!("contract stub (W1)")
}

/// Draws the camera (green) and microphone (orange) dots beside the notch body `rect`, from
/// `v.activities.privacy()`. Called on every frame.
pub(crate) fn draw_privacy(pm: &mut Pixmap, v: &IslandView, rect: Rect) {
    // contract stub (W1): no dots
    let _ = (pm, v, rect);
}
