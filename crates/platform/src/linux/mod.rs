//! The Linux backend (niri and other wlroots-style compositors): one layer-shell surface at the top centre of an
//! output, frames drawn only while the pill moves, and reader threads for niri, notifications and MPRIS (`desk`).

pub mod cli;
pub mod desk;
pub mod desktop;
pub mod fonts;
pub mod icons;
pub mod mpris;
pub mod niri;
pub mod notes;
pub mod notify;
pub mod scale;

use crate::Island;

/// Runs the island until the compositor goes away. `demo` shows a made-up notification now and then. Returns the
/// process exit code: 0, or 3 when another notification server owns the name.
pub fn run(island: Island, demo: bool) -> i32 {
    let _ = (island, demo);
    todo!("A: the Wayland loop")
}
