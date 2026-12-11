//! The dock (W3 owns this file, milestone 4): Top layer at the bottom centre. Its exclusive zone is the plate and the
//! margin under it only (R12); the room above the plate is for the hovered icon's name, transparent and outside the
//! input region.
//!
//! Milestone 4 (W3): magnification on hover with frame-callback redraws (V13), unread badges (`Desk::badges`), the
//! right-click menu through the generic popup (`popup::Owner::Dock`, `Parent::Dock`), drag to reorder and pins
//! written back to the config (`pins.rs`), niri's overview and `CloseWindow`.
//!
//! The hooks `mod.rs` and `popup.rs` call are frozen by name and signature: `open_dock`, `update_dock`, `dock_wants`,
//! `draw_dock`, `rescale_dock`, `dock_configured`, `dock_unhover`, `dock_pointer`, `dock_frame`, `dock_msg`,
//! `dock_menu_event`, `dock_menu_closed`, and the free functions `overview` / `close_window` (`DeskCtl`). The
//! [`Dock`] struct's `layer` and `s` are read by `mod.rs` and `popup.rs`; its other fields are W3's.

use super::{
    App,
    panels::{pixmap, scale_of},
    scale::{Map, Scale120},
};
use island_core::dock::{self, DockItem};
use island_draw::{DockDrawn, DockLayout, DockSize, Pixmap, dock_size, draw_dock};
use smithay_client_toolkit::{
    seat::pointer::{BTN_LEFT, PointerEvent, PointerEventKind},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
};
use std::collections::HashSet;
use wayland_client::protocol::wl_output::WlOutput;

pub(super) struct Dock {
    pub layer: LayerSurface,
    pub s: super::surface::Surface,
    /// What is drawn: [`super::desk::Desk::dock`] when it was last asked.
    items: Vec<DockItem>,
    /// The exclusive zone last set (logical px).
    zone: i32,
    pm: Option<Pixmap>,
    drawn: DockDrawn,
    /// The item under the pointer: highlighted, with its name above it.
    hover: Option<usize>,
    /// The app ids (lower case) whose names and icons were asked for at `asked_px`.
    asked: HashSet<String>,
    asked_px: u32,
}

/// W3's own replies through the main loop ([`super::desk::DeskMsg::Dock`]). W3 adds variants freely.
#[derive(Debug, Clone)]
pub enum DockMsg {}

/// niri's `ToggleOverview`, on a short thread (`DeskCtl::overview`).
pub(super) fn overview() {
    // contract stub (W3): `super::niri::act("niri-overview", json!({"ToggleOverview": {}}))`
}

/// niri's `CloseWindow` on window `id`, on a short thread (`DeskCtl::close_window`).
pub(super) fn close_window(id: u64) {
    // contract stub (W3)
    let _ = id;
}

/// The dock's geometry for `n` items: a 1 × 1 transparent surface with no zone and no input when there are none
/// (a layer surface cannot be empty).
fn dock_geometry(n: usize, icon_px: f32, scale: f32) -> DockSize {
    if n == 0 { DockSize { w: 1, h: 1, ..DockSize::default() } } else { dock_size(n, icon_px, scale) }
}

/// The dock's exclusive zone in logical px: from the surface's bottom edge (the buffer's padding included) to the
/// plate's top.
fn zone_logical(map: &Map, size: &DockSize) -> i32 {
    if size.zone == 0 {
        return 0;
    }
    let top = size.h.saturating_sub(size.zone) as f32;
    (f64::from(map.logical.1) - map.to_logical(0.0, top).1.floor()) as i32
}

impl App {
    /// The dock's layer surface on `output`, sized for the items it has now.
    pub(super) fn open_dock(&mut self, output: &WlOutput, scale120: Scale120) {
        let items = self.desk.dock();
        let size = dock_geometry(items.len(), self.island.config.dock.icon_px as f32, scale_of(scale120));
        let map = Map::new((size.w, size.h), scale120);
        let qh = &self.qh;
        let layer = self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Top, Some("rusty-island-dock"), Some(output));
        layer.set_anchor(Anchor::BOTTOM);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let mut s = super::surface::Surface::new(layer.wl_surface(), self.fractional.as_ref(), scale120, qh);
        s.fit(map);
        layer.set_size(map.logical.0, map.logical.1);
        let zone = zone_logical(&map, &size);
        layer.set_exclusive_zone(zone);
        layer.commit();
        self.dock = Some(Dock { layer, s, items, zone, pm: None, drawn: DockDrawn::default(), hover: None, asked: HashSet::new(), asked_px: 0 });
        self.ask_looks();
    }

    /// The desk's dock may have changed: redraw when the items did, and ask for the looks of new apps.
    pub(super) fn update_dock(&mut self) {
        let Some(d) = self.dock.as_mut() else { return };
        let items = self.desk.dock();
        if items == d.items {
            return;
        }
        d.items = items;
        d.hover = d.hover.filter(|&i| i < d.items.len());
        self.ask_looks();
        self.draw_dock();
    }

    /// Whether dock looks resolved at `px` are for the dock as it is now (an older scale's are not).
    pub(super) fn dock_wants(&self, px: u32) -> bool {
        self.dock.as_ref().is_some_and(|d| d.asked_px == px)
    }

    /// Asks for the names and icons of the dock's apps not asked for yet at the dock's icon size, `ceil(icon_px ×
    /// scale)` (all of them again after a scale change).
    fn ask_looks(&mut self) {
        let icon_px = self.island.config.dock.icon_px as f32;
        let Some(d) = self.dock.as_mut() else { return };
        let px = (icon_px * scale_of(d.s.scale120)).ceil() as u32;
        if px != d.asked_px {
            d.asked.clear();
            d.asked_px = px;
        }
        let new: Vec<String> = d.items.iter().filter(|i| d.asked.insert(i.app_id.to_lowercase())).map(|i| i.app_id.clone()).collect();
        if !new.is_empty() {
            self.ctl.request_dock_icons(new, px);
        }
    }

    /// Draws the dock and commits it, resizing the surface and its zone when the geometry changed.
    pub(super) fn draw_dock(&mut self) {
        let icon_px = self.island.config.dock.icon_px as f32;
        let Some(d) = self.dock.as_mut().filter(|d| d.s.configured) else { return };
        let scale = scale_of(d.s.scale120);
        let size = dock_geometry(d.items.len(), icon_px, scale);
        let map = Map::new((size.w, size.h), d.s.scale120);
        if d.s.fit(map) {
            d.layer.set_size(map.logical.0, map.logical.1);
        }
        let zone = zone_logical(&map, &size);
        if zone != d.zone {
            d.layer.set_exclusive_zone(zone);
            d.zone = zone;
        }
        let Some(pm) = pixmap(&mut d.pm, size.w, size.h) else { return };
        if d.items.is_empty() {
            pm.fill(island_draw::Color::TRANSPARENT);
            d.drawn = DockDrawn::default();
        } else {
            d.drawn = draw_dock(pm, self.island.fonts_mut(), &d.items, &DockLayout { icon_px, scale, hover: d.hover });
        }
        let plate = (size.plate.2 > 0.0 && size.plate.3 > 0.0).then(|| map.region(size.plate));
        d.s.set_input(&self.compositor, plate);
        d.s.present(&mut self.pool, &self.qh, pm.data(), size.w as usize, false);
    }

    /// The dock's scale changed: its geometry and its icons' size follow.
    pub(super) fn rescale_dock(&mut self, scale120: Scale120) {
        let Some(d) = self.dock.as_mut().filter(|d| d.s.scale120 != scale120) else { return };
        d.s.scale120 = scale120;
        self.ask_looks();
        self.draw_dock();
    }

    /// The dock's first configure: draw.
    pub(super) fn dock_configured(&mut self) {
        if let Some(d) = self.dock.as_mut().filter(|d| !d.s.configured) {
            d.s.configured = true;
            self.draw_dock();
        }
    }

    /// The pointer went away (its seat lost it): nothing is hovered on the dock any more.
    pub(super) fn dock_unhover(&mut self) {
        if let Some(d) = self.dock.as_mut().filter(|d| d.hover.is_some()) {
            d.hover = None;
            self.draw_dock();
        }
    }

    /// A frame callback of the dock's surface came (`time`: the compositor's ms): the magnification's next step.
    pub(super) fn dock_frame(&mut self, time: u32) {
        // contract stub (W3): the dock asks for no frames yet
        let _ = time;
    }

    /// One of W3's own messages came back.
    pub(super) fn dock_msg(&mut self, m: DockMsg) {
        match m {}
    }

    /// Item `id` of the dock menu of `app_id` was clicked (the popup closes after this).
    pub(super) fn dock_menu_event(&mut self, app_id: &str, id: i32) {
        // contract stub (W3): the dock opens no menu yet
        let _ = (app_id, id);
    }

    /// The dock menu of `app_id` closed (after an action or not).
    pub(super) fn dock_menu_closed(&mut self, app_id: &str) {
        // contract stub (W3)
        let _ = app_id;
    }

    /// A pointer event on the dock: hover (redrawn when the item changes) and left clicks.
    pub(super) fn dock_pointer(&mut self, e: &PointerEvent) {
        let Some(d) = self.dock.as_mut() else { return };
        let (x, y) = d.s.map.to_buffer(e.position.0, e.position.1);
        let hover = match e.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => d.drawn.at(x, y),
            PointerEventKind::Leave { .. } => None,
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                if let Some(item) = d.drawn.at(x, y).and_then(|i| d.items.get(i)) {
                    // R6: the app's most recent window, then the next of its windows on each click while it is focused
                    match dock::click_target(item, self.desk.focused_window) {
                        Some(id) => self.ctl.dock_focus(id),
                        None => self.ctl.dock_launch(&item.app_id),
                    }
                }
                return;
            }
            _ => return,
        };
        if hover != d.hover {
            d.hover = hover;
            self.draw_dock();
        }
    }
}
