//! The launcher's and the Wi-Fi password prompt's pixels (milestone 4, W4 owns this file). Everything pub here is
//! exported from the crate root; W4 shapes it freely (only `linux/launcher.rs` and `linux/prompt.rs` call it).

use crate::{Rect, text::Fonts};
use island_core::{i18n::Lang, launcher::Entry};
use tiny_skia::Pixmap;

/// One launcher frame.
#[derive(Debug, Clone, Copy)]
pub struct LauncherView<'a> {
    pub query: &'a str,
    /// The input method's preedit (Hangul being composed), drawn after the query.
    pub preedit: &'a str,
    pub entries: &'a [Entry],
    pub selected: usize,
    pub scale: f32,
    pub lang: Lang,
}

/// Where the rows landed (index into `entries`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LauncherDrawn {
    pub hits: Vec<(Rect, usize)>,
}

/// The launcher's buffer size in physical px.
#[must_use]
pub fn launcher_size(scale: f32) -> (u32, u32) {
    let _ = scale;
    todo!("contract stub (W4)")
}

pub fn draw_launcher(pm: &mut Pixmap, fonts: &mut Fonts, v: &LauncherView) -> LauncherDrawn {
    let _ = (pm, fonts, v);
    todo!("contract stub (W4)")
}

/// The password prompt's buffer size in physical px.
#[must_use]
pub fn prompt_size(scale: f32) -> (u32, u32) {
    let _ = scale;
    todo!("contract stub (W4)")
}

/// Draws the prompt for `ssid` with `chars` masked characters typed.
pub fn draw_prompt(pm: &mut Pixmap, fonts: &mut Fonts, ssid: &str, chars: usize, scale: f32, lang: Lang) {
    let _ = (pm, fonts, ssid, chars, scale, lang);
    todo!("contract stub (W4)")
}
