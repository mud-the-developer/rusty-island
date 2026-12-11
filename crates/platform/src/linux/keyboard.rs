//! The keyboard (milestone 4, W4 owns this file): sctk's `KeyboardHandler` with xkbcommon (`delegate_keyboard!`
//! goes here too), and `zwp_text_input_v3` (wayland-protocols `unstable`) for Korean typing in the launcher through
//! fcitx5, with the preedit shown. Key events go to the launcher or the password prompt, whichever has focus; nothing
//! else of ours ever takes keyboard focus.
//!
//! Frozen hooks (called from `mod.rs`): [`Keyboard::new`], [`App::keyboard_seat`], [`App::keyboard_gone`].

use super::App;
use wayland_client::{QueueHandle, globals::GlobalList, protocol::wl_seat::WlSeat};

/// The seat's keyboard and the text-input manager. W4 fills it.
#[derive(Default)]
pub(super) struct Keyboard {
    // contract stub (W4): fields are W4's
}

impl Keyboard {
    /// Binds what it needs from the registry (the text-input manager) at start.
    pub(super) fn new(globals: &GlobalList, qh: &QueueHandle<App>) -> Self {
        // contract stub (W4)
        let _ = (globals, qh);
        Self::default()
    }
}

impl App {
    /// Seat `seat` has a keyboard.
    pub(super) fn keyboard_seat(&mut self, qh: &QueueHandle<App>, seat: &WlSeat) {
        // contract stub (W4): no keyboard is taken yet
        let _ = (qh, seat, &self.keyboard);
    }

    /// Seat `seat` lost its keyboard.
    pub(super) fn keyboard_gone(&mut self, seat: &WlSeat) {
        // contract stub (W4)
        let _ = seat;
    }
}
