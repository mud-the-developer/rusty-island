//! The control center (milestone 4, W2 owns this file): a layer surface under the bar's right end with Wi-Fi,
//! Bluetooth, the brightness and volume sliders, power profiles, do not disturb and lock, plus a transparent
//! full-output backdrop (a 1 × 1 buffer scaled by the viewporter) whose click closes it (V8). Both are
//! `KeyboardInteractivity::None`; sliders are pointer-driven and throttled to 20 Hz (last value wins). Its buffer
//! pool is its own and dropped on close (V15).
//!
//! Frozen hooks (called from `mod.rs`, `panels.rs`): [`Center::find`], [`App::toggle_center`], [`App::close_center`],
//! [`App::rescale_center`], [`App::center_configured`], [`App::center_pointer`], [`App::center_msg`],
//! [`App::center_changed`], [`App::wifi_password`], [`App::island_secondary`]. Useful from here: `self.ctl`'s
//! `system_bus()`, `sender()`, `volume(VolumeOp::Set)`, `set_brightness`, `set_profile`, `lock`;
//! `self.set_dnd(on)`; `self.ask_password(ssid)` (W4's prompt; the answer comes back as `wifi_password`);
//! `self.desk.parts.center_open` (the bar's glyph), `self.desk.parts.{volume, net}`, `self.desk.brightness`.

use super::{App, scale::Scale120, surface::Surface};
use smithay_client_toolkit::{
    seat::pointer::PointerEvent,
    shell::wlr_layer::{LayerSurface, LayerSurfaceConfigure},
};

/// W2's readers' messages ([`super::desk::DeskMsg::Center`]). W2 adds variants freely.
#[derive(Debug, Clone)]
pub enum CenterMsg {}

/// The control center's surfaces and state; closed while it has no surface. W2 fills it.
#[derive(Default)]
pub(super) struct Center {
    // contract stub (W2): fields are W2's
}

impl Center {
    /// Whether one of its surfaces (the panel, the backdrop) is the one `pick` takes.
    pub(super) fn find(&self, pick: &dyn Fn(&Surface) -> bool) -> bool {
        // contract stub (W2): no surfaces
        let _ = pick;
        false
    }
}

impl App {
    /// Opens the control center, or closes it when open (the bar's glyph or bell, `Effect::OpenControlCenter`).
    pub(super) fn toggle_center(&mut self) {
        // contract stub (W2)
    }

    /// Closes the control center, if open (its output went away, the compositor closed a surface, an action).
    pub(super) fn close_center(&mut self) {
        // contract stub (W2)
    }

    /// The scale of one of its surfaces changed.
    pub(super) fn rescale_center(&mut self, scale120: Scale120) {
        // contract stub (W2)
        let _ = scale120;
    }

    /// A configure of one of its layer surfaces.
    pub(super) fn center_configured(&mut self, layer: &LayerSurface, config: LayerSurfaceConfigure) {
        // contract stub (W2)
        let _ = (layer, config);
    }

    /// A pointer event on one of its surfaces.
    pub(super) fn center_pointer(&mut self, e: &PointerEvent) {
        // contract stub (W2)
        let _ = e;
    }

    /// One of W2's own messages.
    pub(super) fn center_msg(&mut self, m: CenterMsg) {
        match m {}
    }

    /// The desk's volume, brightness or Wi-Fi link changed (`Changed::control`), or do not disturb did.
    pub(super) fn center_changed(&mut self) {
        // contract stub (W2)
    }

    /// The password prompt's answer for `ssid` (None: cancelled).
    pub(super) fn wifi_password(&mut self, ssid: String, psk: Option<String>) {
        // contract stub (W2)
        let _ = (ssid, psk);
    }

    /// A right click on the island (the reducer's `SecondaryClick` opens the control center through
    /// `Effect::OpenControlCenter`).
    pub(super) fn island_secondary(&mut self) {
        // contract stub (W2): the right button does nothing yet
    }
}
