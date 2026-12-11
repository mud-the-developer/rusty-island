//! The Wi-Fi password prompt (milestone 4, W4 owns this file, V9): a small layer surface with keyboard focus for
//! W2's Wi-Fi join. Raw xkb keysyms only (no text-input, so no Hangul composition); the text is masked. Enter
//! answers `DeskMsg::Password { ssid, psk: Some(..) }`, Escape (or closing) `psk: None`, through `self.desk_msg`.
//!
//! Frozen hooks: [`App::ask_password`] (W2 calls it), and from `mod.rs` [`Prompt::find`], [`App::close_prompt`],
//! [`App::rescale_prompt`], [`App::prompt_configured`], [`App::prompt_pointer`].

use super::{App, desk::DeskMsg, scale::Scale120, surface::Surface};
use smithay_client_toolkit::{
    seat::pointer::PointerEvent,
    shell::wlr_layer::{LayerSurface, LayerSurfaceConfigure},
};

/// The prompt's surface and the text typed; closed while it has no surface. W4 fills it.
#[derive(Default)]
pub(super) struct Prompt {
    // contract stub (W4): fields are W4's
}

impl Prompt {
    /// Whether its surface is the one `pick` takes.
    pub(super) fn find(&self, pick: &dyn Fn(&Surface) -> bool) -> bool {
        // contract stub (W4): no surface
        let _ = pick;
        false
    }
}

impl App {
    /// Asks for the password of Wi-Fi network `ssid`; the answer comes back as `DeskMsg::Password`. A prompt already
    /// open for another network is cancelled (its answer is `psk: None`).
    #[allow(dead_code, reason = "W2's Wi-Fi join calls it")]
    pub(super) fn ask_password(&mut self, ssid: String) {
        // contract stub (W4): cancelled at once
        self.desk_msg(DeskMsg::Password { ssid, psk: None });
    }

    /// Closes the prompt, if open (answering `psk: None`).
    pub(super) fn close_prompt(&mut self) {
        // contract stub (W4)
    }

    /// The scale of its surface changed.
    pub(super) fn rescale_prompt(&mut self, scale120: Scale120) {
        // contract stub (W4)
        let _ = scale120;
    }

    /// A configure of its layer surface.
    pub(super) fn prompt_configured(&mut self, layer: &LayerSurface, config: LayerSurfaceConfigure) {
        // contract stub (W4)
        let _ = (layer, config);
    }

    /// A pointer event on its surface.
    pub(super) fn prompt_pointer(&mut self, e: &PointerEvent) {
        // contract stub (W4)
        let _ = e;
    }
}
