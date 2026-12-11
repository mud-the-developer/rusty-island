//! The bar, the dock and the tray menu: three more surfaces on the island's output, drawn by `island_draw` when what
//! they show changes (never per frame), each with its own pointer state.
//!
//! - The bar: Top layer across the output's top edge, 28 logical px tall with an exclusive zone as tall; the
//!   compositor gives its width. Its centre stays empty for the notch, which is created after it and so stacks above
//!   it (R1).
//! - The dock: Top layer at the bottom centre. Its exclusive zone is the plate and the margin under it only (R12); the
//!   room above the plate is for the hovered icon's name, transparent and outside the input region.
//! - The tray menu: an `xdg_popup` of the bar (`get_popup`), grabbed with the right click's serial and without
//!   keyboard focus (R2). It closes on `popup_done`, after an action and on the next click on our other surfaces.

use super::{
    App, Own, Wheel,
    desk::{TrayClick, VolumeOp, WorkspaceAction},
    scale::{Map, Scale120},
    surface::Surface,
};
use crate::COMPACT;
use island_core::{
    bar::{BarHit, TrayKey},
    dock::{self, DockItem},
    menu::MenuItem,
};
use island_draw::{
    BarDrawn, BarLayout, DockDrawn, DockLayout, DockSize, MenuDrawn, MenuLayout, Pixmap, SHOULDER, dock_size, draw_bar, draw_dock, draw_menu, menu_size,
};
use smithay_client_toolkit::{
    seat::pointer::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, PointerEvent, PointerEventKind},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
        xdg::popup::Popup,
    },
};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use wayland_client::protocol::wl_output::WlOutput;
use wayland_protocols::xdg::shell::client::xdg_positioner;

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

pub(super) struct Dock {
    pub layer: LayerSurface,
    pub s: Surface,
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

pub(super) struct Menu {
    popup: Popup,
    pub s: Surface,
    key: TrayKey,
    items: Vec<MenuItem>,
    pm: Option<Pixmap>,
    drawn: MenuDrawn,
    hover: Option<i32>,
}

impl Menu {
    pub fn is(&self, popup: &Popup) -> bool {
        self.popup == *popup
    }
}

/// How long a menu ask waits for its items: a later reply opens no popup (the user has moved on).
const MENU_WAIT: Duration = Duration::from_millis(1500);

/// A right click asked tray item `key` for its menu `at`; the popup opens when the items come, grabbed with `serial`
/// under `anchor` (the icon on the bar, logical px).
pub(super) struct MenuAsk {
    key: TrayKey,
    serial: u32,
    anchor: (i32, i32, i32, i32),
    at: Instant,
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

/// A pixmap of `w` × `h` in `slot`, kept while the size stays.
fn pixmap(slot: &mut Option<Pixmap>, w: u32, h: u32) -> Option<&mut Pixmap> {
    if slot.as_ref().is_none_or(|p| p.width() != w || p.height() != h) {
        *slot = Some(Pixmap::new(w, h)?);
    }
    slot.as_mut()
}

fn scale_of(scale120: Scale120) -> f32 {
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

    /// The dock's layer surface on `output`, sized for the items it has now.
    pub(super) fn open_dock(&mut self, output: &WlOutput, scale120: Scale120) {
        let items = self.desk.dock();
        let size = dock_geometry(items.len(), self.island.config.dock.icon_px as f32, scale_of(scale120));
        let map = Map::new((size.w, size.h), scale120);
        let qh = &self.qh;
        let layer = self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Top, Some("rusty-island-dock"), Some(output));
        layer.set_anchor(Anchor::BOTTOM);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let mut s = Surface::new(layer.wl_surface(), self.fractional.as_ref(), scale120, qh);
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

    /// The pointer went away (its seat lost it): nothing is hovered on the dock or the menu any more.
    pub(super) fn unhover(&mut self) {
        if let Some(d) = self.dock.as_mut().filter(|d| d.hover.is_some()) {
            d.hover = None;
            self.draw_dock();
        }
        if let Some(m) = self.menu.as_mut().filter(|m| m.hover.is_some()) {
            m.hover = None;
            self.draw_menu();
        }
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

    /// The menu tray item `key` was asked for came: open it as a popup of the bar under the icon, when the right
    /// click that asked is still the last click and at most [`MENU_WAIT`] old. Otherwise (or with nothing to show) the
    /// item hears it closed.
    pub(super) fn open_menu(&mut self, key: TrayKey, items: Vec<MenuItem>) {
        let ask = self.menu_ask.take_if(|a| a.key == key).filter(|a| a.at.elapsed() < MENU_WAIT);
        let seat = self.pointer.as_ref().map(|p| p.seat.clone());
        let (Some(ask), Some(xdg), Some(seat), Some(bar)) = (ask, self.xdg.as_ref(), seat, self.bar.as_ref()) else {
            self.ctl.tray_menu_closed(&key);
            return;
        };
        let scale120 = bar.s.scale120;
        let (w, h) = if items.iter().any(|i| i.visible) { menu_size(self.island.fonts_mut(), &items, scale_of(scale120)) } else { (0, 0) };
        if w == 0 || h == 0 {
            self.ctl.tray_menu_closed(&key);
            return;
        }
        let Ok(wm) = xdg.get() else {
            self.ctl.tray_menu_closed(&key);
            return;
        };
        let positioner = wm.create_positioner(&self.qh, Own);
        let map = Map::new((w, h), scale120);
        let (lw, lh) = (map.logical.0 as i32, map.logical.1 as i32);
        positioner.set_size(lw, lh);
        let (ax, ay, aw, ah) = ask.anchor;
        positioner.set_anchor_rect(ax, ay, aw.max(1), ah.max(1));
        positioner.set_anchor(xdg_positioner::Anchor::Bottom);
        positioner.set_gravity(xdg_positioner::Gravity::Bottom);
        positioner.set_constraint_adjustment(
            xdg_positioner::ConstraintAdjustment::SlideX | xdg_positioner::ConstraintAdjustment::SlideY | xdg_positioner::ConstraintAdjustment::FlipY,
        );
        let wl = self.compositor.create_surface(&self.qh);
        let popup = Popup::from_surface(None, &positioner, &self.qh, wl.clone(), xdg);
        positioner.destroy();
        let popup = match popup {
            Ok(p) => p,
            Err(e) => {
                eprintln!("rusty-island: no tray menu: {e}");
                self.ctl.tray_menu_closed(&key);
                return;
            }
        };
        bar.layer.get_popup(popup.xdg_popup());
        // R2: no keyboard focus; the grab makes a click elsewhere on the desktop send popup_done
        popup.xdg_popup().grab(&seat, ask.serial);
        let mut s = Surface::new(&wl, self.fractional.as_ref(), scale120, &self.qh);
        s.fit(map);
        popup.xdg_surface().set_window_geometry(0, 0, lw, lh);
        wl.commit();
        self.menu = Some(Menu { popup, s, key, items, pm: None, drawn: MenuDrawn::default(), hover: None });
    }

    /// Draws the open menu and commits it.
    pub(super) fn draw_menu(&mut self) {
        let Some(m) = self.menu.as_mut().filter(|m| m.s.configured) else { return };
        let scale = scale_of(m.s.scale120);
        let (w, h) = menu_size(self.island.fonts_mut(), &m.items, scale);
        let map = Map::new((w, h), m.s.scale120);
        if m.s.fit(map) {
            m.popup.xdg_surface().set_window_geometry(0, 0, map.logical.0 as i32, map.logical.1 as i32);
        }
        let Some(pm) = pixmap(&mut m.pm, w, h) else { return };
        m.drawn = draw_menu(pm, self.island.fonts_mut(), &m.items, &MenuLayout { scale, hover: m.hover });
        m.s.present(&mut self.pool, &self.qh, pm.data(), w as usize, false);
    }

    /// The menu's scale changed.
    pub(super) fn rescale_menu(&mut self, scale120: Scale120) {
        let Some(m) = self.menu.as_mut().filter(|m| m.s.scale120 != scale120) else { return };
        m.s.scale120 = scale120;
        self.draw_menu();
    }

    /// Closes the menu, if open; its item hears it (`Event(0, "closed")`).
    pub(super) fn close_menu(&mut self) {
        if let Some(m) = self.menu.take() {
            self.ctl.tray_menu_closed(&m.key);
        }
    }

    /// A pointer event on the menu: hover, and a left click on an item carries it out and closes the menu.
    pub(super) fn menu_pointer(&mut self, e: &PointerEvent) {
        let Some(m) = self.menu.as_mut() else { return };
        let (x, y) = m.s.map.to_buffer(e.position.0, e.position.1);
        let hover = match e.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => m.drawn.at(x, y),
            PointerEventKind::Leave { .. } => None,
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                if let Some(id) = m.drawn.at(x, y) {
                    self.ctl.tray_menu_event(&m.key, id);
                    self.close_menu();
                }
                return;
            }
            _ => return,
        };
        if hover != m.hover {
            m.hover = hover;
            self.draw_menu();
        }
    }
}
