//! The bar (Main owns this file): Top layer across the output's top edge, 28 logical px tall with an exclusive zone as
//! tall; the compositor gives its width. Its centre stays empty for the notch, which is created after it and so stacks
//! above it (R1). Drawn by `island_draw::draw_bar` when what it shows changes (never per frame).
//!
//! The dock is in `dockpanel.rs` (W3), the tray menu and the dock menu in `popup.rs`. Milestone 4's bar hits go to
//! their owners: the control-center glyph and the do-not-disturb bell to `control.rs` (W2), the empty bar to niri's
//! overview (W3, through `DeskCtl::overview`).

use super::{
    App, Wheel,
    desk::{TrayClick, VolumeOp, WorkspaceAction},
    popup::MenuAsk,
    scale::{Map, Scale120},
    surface::Surface,
};
use crate::COMPACT;
use island_core::bar::{BarHit, TrayKey};
use island_draw::{BarDrawn, BarLayout, Pixmap, SHOULDER, draw_bar};
use smithay_client_toolkit::{
    seat::pointer::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, PointerEvent, PointerEventKind},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
};
use std::time::Instant;
use wayland_client::protocol::wl_output::WlOutput;

/// The bar's height in logical px: its exclusive zone too.
pub(super) const BAR_H: u32 = 28;
/// Logical px of room on each side of the notch in the bar's empty centre (R13: 2 × 12).
const GAP_ROOM: f32 = 24.0;

pub(super) struct Bar {
    pub layer: LayerSurface,
    pub s: Surface,
    /// The width the compositor gave (logical px; 0 before the first configure).
    pub width: u32,
    pm: Option<Pixmap>,
    drawn: BarDrawn,
}

/// A pixmap of `w` × `h` in `slot`, kept while the size stays (for every surface drawn by `island_draw`).
pub(super) fn pixmap(slot: &mut Option<Pixmap>, w: u32, h: u32) -> Option<&mut Pixmap> {
    if slot.as_ref().is_none_or(|p| p.width() != w || p.height() != h) {
        *slot = Some(Pixmap::new(w, h)?);
    }
    slot.as_mut()
}

/// A surface's draw scale.
pub(super) fn scale_of(scale120: Scale120) -> f32 {
    scale120 as f32 / 120.0
}

impl App {
    /// The bar's layer surface on `output`; it draws once the compositor gives its width.
    pub(super) fn open_bar(&mut self, output: &WlOutput, scale120: Scale120) {
        let qh = &self.qh;
        let layer = self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Top, Some("rusty-island-bar"), Some(output));
        layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, BAR_H);
        layer.set_exclusive_zone(BAR_H as i32);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let s = Surface::new(layer.wl_surface(), self.fractional.as_ref(), scale120, qh);
        layer.commit();
        self.bar = Some(Bar { layer, s, width: 0, pm: None, drawn: BarDrawn::default() });
    }

    /// The bar's configure: draw at the width the compositor chose, when it is new.
    pub(super) fn bar_configured(&mut self, width: u32) {
        let Some(bar) = self.bar.as_mut().filter(|b| !b.s.configured || b.width != width) else { return };
        bar.s.configured = true;
        bar.width = width;
        self.draw_bar();
    }

    /// Draws the bar from [`super::desk::Desk::bar`] and commits it.
    pub(super) fn draw_bar(&mut self) {
        // R13: the notch's compact width with its shoulders as the island draws it, plus room on both sides
        let gap = (COMPACT.0 + 2.0 * SHOULDER) * self.island_factor() + GAP_ROOM;
        let Some(bar) = self.bar.as_mut().filter(|b| b.s.configured && b.width > 0) else { return };
        let map = Map::from_logical((bar.width, BAR_H), bar.s.scale120);
        bar.s.fit(map); // the compositor sizes the bar: nothing to ask for
        let Some(pm) = pixmap(&mut bar.pm, map.buffer.0, map.buffer.1) else { return };
        let scale = scale_of(bar.s.scale120);
        let layout = BarLayout { scale, center_gap_px: gap * scale, lang: self.island.lang() };
        bar.drawn = draw_bar(pm, self.island.fonts_mut(), &self.desk.bar(), &layout);
        bar.s.present(&mut self.pool, &self.qh, pm.data(), map.buffer.0 as usize, false);
    }

    /// The bar's scale changed.
    pub(super) fn rescale_bar(&mut self, scale120: Scale120) {
        let Some(bar) = self.bar.as_mut().filter(|b| b.s.scale120 != scale120) else { return };
        bar.s.scale120 = scale120;
        self.draw_bar();
    }

    /// A pointer event on the bar: clicks and the wheel by what they hit (it has no hover look).
    pub(super) fn bar_pointer(&mut self, e: &PointerEvent) {
        let Some(bar) = self.bar.as_ref() else { return };
        let (x, y) = bar.s.map.to_buffer(e.position.0, e.position.1);
        let hit = bar.drawn.at(x, y).cloned();
        // output-logical coordinates: the bar sits at the output's top left
        let (lx, ly) = (e.position.0.round() as i32, e.position.1.round() as i32);
        match (e.kind.clone(), hit) {
            (PointerEventKind::Leave { .. }, _) => self.bar_wheel = Wheel::default(),
            (PointerEventKind::Press { button: BTN_LEFT, .. }, Some(BarHit::Workspace(id))) => self.ctl.workspace(WorkspaceAction::Focus { id }),
            (PointerEventKind::Press { button: BTN_LEFT, .. }, Some(BarHit::Volume)) => self.ctl.volume(VolumeOp::ToggleMute),
            (PointerEventKind::Press { button: BTN_LEFT, .. }, Some(BarHit::Ime)) => self.ctl.ime_toggle(),
            (PointerEventKind::Press { button: BTN_LEFT, .. }, Some(BarHit::Cell)) => {
                let now = self.now();
                if self.island.activities.toggle_cell(now) {
                    self.activities_changed();
                }
            }
            (PointerEventKind::Press { button: BTN_LEFT, .. }, Some(BarHit::Ue)) => {
                self.ctl.open_url(&format!("{}/", self.island.config.ue.url.trim_end_matches('/')));
            }
            (PointerEventKind::Press { button: BTN_LEFT, serial, .. }, Some(BarHit::Tray(key))) => {
                // R15: an ItemIsMenu item shows its menu on a left click too
                if self.desk.parts.tray.iter().any(|i| i.key == key && i.item_is_menu) {
                    self.ask_menu(key, serial);
                } else {
                    self.ctl.tray_activate(&key, TrayClick::Primary, lx, ly);
                }
            }
            (PointerEventKind::Press { button: BTN_MIDDLE, .. }, Some(BarHit::Tray(key))) => self.ctl.tray_activate(&key, TrayClick::Secondary, lx, ly),
            (PointerEventKind::Press { button: BTN_RIGHT, serial, .. }, Some(BarHit::Tray(key))) => self.ask_menu(key, serial),
            // W2: the control-center glyph, and the bell while do not disturb is on
            (PointerEventKind::Press { button: BTN_LEFT, .. }, Some(BarHit::ControlCenter | BarHit::Dnd)) => self.toggle_center(),
            // W3: a click on the empty bar shows niri's overview
            (PointerEventKind::Press { button: BTN_LEFT, .. }, None) => self.ctl.overview(),
            (PointerEventKind::Axis { vertical, .. }, Some(BarHit::Volume)) => {
                let n = self.bar_wheel.steps(&vertical);
                let op = if n < 0 { VolumeOp::Up } else { VolumeOp::Down };
                for _ in 0..n.unsigned_abs() {
                    self.ctl.volume(op);
                }
            }
            _ => {}
        }
    }

    /// Asks tray item `key` for its menu (or `ContextMenu` under its icon when it has none).
    fn ask_menu(&mut self, key: TrayKey, serial: u32) {
        let Some(bar) = self.bar.as_ref() else { return };
        let Some(r) = bar.drawn.rect_of(&BarHit::Tray(key.clone())) else { return };
        let anchor = bar.s.map.region(r);
        self.ctl.tray_menu(&key, anchor.0, anchor.1 + anchor.3);
        self.menu_ask = Some(MenuAsk { key, serial, anchor, at: Instant::now() });
    }
}
