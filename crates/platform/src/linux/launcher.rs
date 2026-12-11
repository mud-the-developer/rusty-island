//! The launcher (milestone 4, W4 owns this file): an Overlay layer surface, centred, `KeyboardInteractivity::Exclusive`
//! while open, over an output-sized transparent backdrop (1 × 1 + viewporter, Overlay, below it) whose click closes
//! it; Escape, focus loss and an action close it too (V15). Its buffer pool is its own and dropped on close.
//! Providers (`island_core::launcher`): apps from `.desktop` files (launched through niri `Spawn`), the calculator
//! (`wl-copy`), `cliphist`, commands ([`App::run_command`]), SSH hosts (`kitty ssh`), emoji (`wl-copy`). The usage
//! history is `$XDG_STATE_HOME/rusty-island/launcher.json` (`~/.local/state/...`).
//!
//! Frozen hooks (called from `mod.rs`): [`Launcher::find`], [`App::toggle_launcher`], [`App::close_launcher`],
//! [`App::rescale_launcher`], [`App::launcher_configured`], [`App::launcher_pointer`], [`App::launcher_msg`],
//! [`emoji_font`].

use super::{App, scale::Scale120, surface::Surface};
use island_draw::FontSpec;
use smithay_client_toolkit::{
    seat::pointer::PointerEvent,
    shell::wlr_layer::{LayerSurface, LayerSurfaceConfigure},
};

/// W4's readers' messages ([`super::desk::DeskMsg::Launcher`]). W4 adds variants freely.
#[derive(Debug, Clone)]
pub enum LauncherMsg {}

/// The launcher's surfaces and state; closed while it has no surface. W4 fills it.
#[derive(Default)]
pub(super) struct Launcher {
    // contract stub (W4): fields are W4's
}

impl Launcher {
    /// Whether one of its surfaces (the launcher, its backdrop) is the one `pick` takes.
    pub(super) fn find(&self, pick: &dyn Fn(&Surface) -> bool) -> bool {
        // contract stub (W4): no surfaces
        let _ = pick;
        false
    }
}

/// NotoColorEmoji for `Fonts::set_emoji` (the text renderer's colour emoji fallback), when installed.
pub(super) fn emoji_font() -> Option<FontSpec> {
    // contract stub (W4): no colour emoji
    None
}

impl App {
    /// Opens the launcher, or closes it when open (`rusty-island launcher`, Win+Space).
    pub(super) fn toggle_launcher(&mut self) {
        // contract stub (W4)
    }

    /// Closes the launcher, if open.
    pub(super) fn close_launcher(&mut self) {
        // contract stub (W4)
    }

    /// The scale of one of its surfaces changed.
    pub(super) fn rescale_launcher(&mut self, scale120: Scale120) {
        // contract stub (W4)
        let _ = scale120;
    }

    /// A configure of one of its layer surfaces.
    pub(super) fn launcher_configured(&mut self, layer: &LayerSurface, config: LayerSurfaceConfigure) {
        // contract stub (W4)
        let _ = (layer, config);
    }

    /// A pointer event on one of its surfaces.
    pub(super) fn launcher_pointer(&mut self, e: &PointerEvent) {
        // contract stub (W4)
        let _ = e;
    }

    /// One of W4's own messages.
    pub(super) fn launcher_msg(&mut self, m: LauncherMsg) {
        match m {}
    }
}
