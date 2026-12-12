//! The dock (W3 owns this file, milestone 4): Top layer at the bottom centre. Its exclusive zone is the plate and the
//! margin under it only (R12); the room around the plate is for the magnified icons and the hovered icon's name,
//! transparent and outside the input region unless the magnified icons fill it.
//!
//! Milestone 4 (W3): magnification on hover with frame-callback redraws (V13), unread badges (`Desk::badges`), the
//! right-click menu through the generic popup (`popup::Owner::Dock`, `Parent::Dock`), drag to reorder and pins
//! written back to the config (`pins.rs`), niri's overview and `CloseWindow`.
//!
//! Redraws: a pointer move marks the dock dirty and draws at once only when no frame callback is on its way; every
//! draw while hovered or animating asks for the next frame, whose callback steps the animations and draws again when
//! something moved. A still pointer over a settled dock costs nothing.
//!
//! The hooks `mod.rs` and `popup.rs` call are frozen by name and signature: `open_dock`, `update_dock`, `dock_wants`,
//! `draw_dock`, `rescale_dock`, `dock_configured`, `dock_unhover`, `dock_pointer`, `dock_frame`, `dock_msg`,
//! `dock_menu_event`, `dock_menu_closed`, and the free functions `overview` / `close_window` (`DeskCtl`). The
//! [`Dock`] struct's `layer` and `s` are read by `mod.rs` and `popup.rs`; its other fields are W3's.

use super::{
    App,
    panels::{pixmap, scale_of},
    popup::{Owner, Parent},
    scale::{Map, Scale120},
};
use island_core::dock::{self, DockAction, DockItem};
use island_draw::{DockDrag, DockDrawn, DockHit, DockLayout, DockSize, Pixmap, dock_icon, dock_size, dock_slot, draw_dock};
use serde_json::json;
use smithay_client_toolkit::{
    seat::pointer::{BTN_LEFT, BTN_RIGHT, PointerEvent, PointerEventKind},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use wayland_client::protocol::wl_output::WlOutput;

/// How long the magnification takes to come in, and to settle back after the pointer left (ms).
const GROW_MS: f32 = 140.0;
const SHRINK_MS: f32 = 220.0;
/// The time constant of the icons sliding aside for a dragged one (ms).
const SLIDE_MS: f32 = 45.0;
/// How far (logical px) a pressed icon moves before the press becomes a drag.
const DRAG_START: f32 = 6.0;
/// A frame callback this late is taken as lost (the output went off): a pointer move draws anyway.
const FRAME_LOST: Duration = Duration::from_millis(250);

pub(super) struct Dock {
    pub layer: LayerSurface,
    pub s: super::surface::Surface,
    /// What is drawn: [`super::desk::Desk::dock`] when it was last asked.
    items: Vec<DockItem>,
    /// The exclusive zone last set (logical px).
    zone: i32,
    pm: Option<Pixmap>,
    drawn: DockDrawn,
    /// The item under the pointer: its name above it.
    hover: Option<DockHit>,
    /// The pointer on the surface (buffer px) while it is over the dock, or held by a press on it.
    pointer: Option<(f32, f32)>,
    /// The x the magnification centres on: the pointer's, kept while the magnification settles after it left.
    focus_x: Option<f32>,
    /// The magnification's progress, 0 at rest to 1 (linear in time; eased when drawn).
    amount: f32,
    /// A left press on an item: a click on release, or a drag once the pointer moves away.
    press: Option<Press>,
    /// The item being dragged.
    drag: Option<usize>,
    /// Each item's sideways shift in pitches, and where it heads (making room for the dragged icon).
    shift: Vec<f32>,
    shift_to: Vec<f32>,
    /// The app whose menu is open.
    menu: Option<String>,
    /// Something changed since the last draw: the next frame callback draws.
    dirty: bool,
    /// When the last frame callback was asked for.
    frame_at: Option<Instant>,
    /// The app ids (lower case) whose names and icons were asked for at `asked_px`.
    asked: HashSet<String>,
    asked_px: u32,
}

/// A click requires release on the same tile. Only an app press can turn into a reorder.
enum Press {
    App { item: usize, app_id: String, x: f32, y: f32 },
    Drawer,
}

impl Dock {
    /// Where the magnification heads: in while the pointer is over the dock, and neither a drag nor a menu is on.
    fn target(&self) -> f32 {
        if self.pointer.is_some() && self.drag.is_none() && self.menu.is_none() { 1.0 } else { 0.0 }
    }

    fn animating(&self) -> bool {
        self.amount != self.target() || self.shift != self.shift_to
    }

    /// Moves the animations on by `dt` ms; true when something moved.
    fn step(&mut self, dt: f32) -> bool {
        let mut moved = false;
        let target = self.target();
        if self.amount != target {
            let rate = if target > self.amount { GROW_MS } else { SHRINK_MS };
            let d = dt / rate;
            self.amount = if target > self.amount { (self.amount + d).min(target) } else { (self.amount - d).max(target) };
            moved = true;
        }
        if self.amount == 0.0 && self.pointer.is_none() {
            self.focus_x = None;
        }
        let k = 1.0 - (-dt / SLIDE_MS).exp();
        for (s, &to) in self.shift.iter_mut().zip(&self.shift_to) {
            if *s != to {
                *s += (to - *s) * k;
                if (to - *s).abs() < 0.01 {
                    *s = to;
                }
                moved = true;
            }
        }
        moved
    }

    /// Ends a drag without a drop: the icons slide back.
    fn cancel_drag(&mut self) {
        self.drag = None;
        self.shift_to.iter_mut().for_each(|s| *s = 0.0);
    }

    /// The icons' shifts while dragging `from` to the slot nearest `x`: the ones between make room where it lands.
    fn aim(&mut self, from: usize, x: f32, icon_px: f32) {
        let Some(slot) = dock_slot(self.items.len(), icon_px, scale_of(self.s.scale120), x) else { return };
        let to = dock::drop_at(&self.items, from, slot);
        for (j, s) in self.shift_to.iter_mut().enumerate() {
            *s = if from < to && j > from && j <= to {
                -1.0
            } else if to < from && j >= to && j < from {
                1.0
            } else {
                0.0
            };
        }
    }
}

/// W3's own replies through the main loop ([`super::desk::DeskMsg::Dock`]). W3 adds variants freely.
#[derive(Debug, Clone)]
pub enum DockMsg {}

/// niri's `ToggleOverview`, on a short thread (`DeskCtl::overview`).
pub(super) fn overview() {
    super::niri::act("niri-overview", json!({ "ToggleOverview": {} }));
}

/// niri's `CloseWindow` on window `id`, on a short thread (`DeskCtl::close_window`).
pub(super) fn close_window(id: u64) {
    super::niri::act("niri-close", json!({ "CloseWindow": { "id": id } }));
}

/// The dock's exclusive zone in logical px: from the surface's bottom edge (the buffer's padding included) to the
/// plate's top.
fn zone_logical(map: &Map, size: &DockSize) -> i32 {
    // The fixed drawer tile reserves a zone even when there are no app items.
    let top = size.h.saturating_sub(size.zone) as f32;
    (f64::from(map.logical.1) - map.to_logical(0.0, top).1.floor()) as i32
}

/// The magnification's progress `a` eased in and out.
fn ease(a: f32) -> f32 {
    a * a * (3.0 - 2.0 * a)
}

impl App {
    /// The dock's layer surface on `output`, sized for the items it has now.
    pub(super) fn open_dock(&mut self, output: &WlOutput, scale120: Scale120) {
        let items = self.desk.dock();
        let size = dock_size(items.len(), self.island.config.dock.icon_px as f32, scale_of(scale120));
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
        let n = items.len();
        self.dock = Some(Dock {
            layer,
            s,
            items,
            zone,
            pm: None,
            drawn: DockDrawn::default(),
            hover: None,
            pointer: None,
            focus_x: None,
            amount: 0.0,
            press: None,
            drag: None,
            shift: vec![0.0; n],
            shift_to: vec![0.0; n],
            menu: None,
            dirty: false,
            frame_at: None,
            asked: HashSet::new(),
            asked_px: 0,
        });
        self.ask_looks();
    }

    /// The desk's dock may have changed: redraw when the items did, and ask for the looks of new apps. A drag in
    /// progress ends (its indices no longer hold).
    pub(super) fn update_dock(&mut self) {
        let Some(d) = self.dock.as_mut() else { return };
        let items = self.desk.dock();
        if items == d.items {
            return;
        }
        let order_kept = items.len() == d.items.len() && items.iter().zip(&d.items).all(|(a, b)| a.app_id == b.app_id);
        if !order_kept {
            d.press = None;
            d.drag = None;
            d.shift = vec![0.0; items.len()];
            d.shift_to = vec![0.0; items.len()];
        }
        d.items = items;
        d.hover = d.hover.filter(|h| !matches!(h, DockHit::App(i) if *i >= d.items.len()));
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

    /// Draws the dock and commits it, resizing the surface and its zone when the geometry changed. While the pointer
    /// is over it or something animates, the commit asks for the next frame ([`App::dock_frame`]).
    pub(super) fn draw_dock(&mut self) {
        let icon_px = self.island.config.dock.icon_px as f32;
        let lang = self.island.lang();
        let drawer_open = self.drawer.is_open();
        let Some(d) = self.dock.as_mut().filter(|d| d.s.configured) else { return };
        let scale = scale_of(d.s.scale120);
        let size = dock_size(d.items.len(), icon_px, scale);
        let map = Map::new((size.w, size.h), d.s.scale120);
        if d.s.fit(map) {
            d.layer.set_size(map.logical.0, map.logical.1);
        }
        let zone = zone_logical(&map, &size);
        if zone != d.zone {
            d.layer.set_exclusive_zone(zone);
            d.zone = zone;
        }
        let moving = d.animating() || d.pointer.is_some();
        let Some(pm) = pixmap(&mut d.pm, size.w, size.h) else { return };
        let layout = DockLayout {
            icon_px,
            scale,
            hover: d.hover,
            cursor: d.focus_x,
            magnify: ease(d.amount),
            shift: &d.shift,
            drag: d.drag.zip(d.pointer).map(|(from, (x, _))| DockDrag { from, x }),
            menu: d.menu.as_ref().and_then(|a| d.items.iter().position(|i| &i.app_id == a)),
            drawer_open,
            lang,
        };
        d.drawn = draw_dock(pm, self.island.fonts_mut(), &d.items, &layout);
        d.s.set_input(&self.compositor, Some(map.region(d.drawn.input)));
        d.dirty = false;
        d.frame_at = moving.then(Instant::now);
        d.s.present(&mut self.pool, &self.qh, pm.data(), size.w as usize, moving);
    }

    /// Something to show changed: draw now, unless a frame callback is on its way (it draws then).
    fn dock_dirty(&mut self) {
        let Some(d) = self.dock.as_mut() else { return };
        d.dirty = true;
        let lost = d.frame_at.is_none_or(|t| t.elapsed() > FRAME_LOST);
        if !d.s.frame_pending || lost {
            self.draw_dock();
        }
    }

    /// The dock's scale changed: its geometry and its icons' size follow.
    pub(super) fn rescale_dock(&mut self, scale120: Scale120) {
        let Some(d) = self.dock.as_mut().filter(|d| d.s.scale120 != scale120) else { return };
        d.s.scale120 = scale120;
        d.press = None;
        d.cancel_drag();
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

    /// The pointer went away (its seat lost it): nothing is hovered, pressed or dragged on the dock any more.
    pub(super) fn dock_unhover(&mut self) {
        let Some(d) = self.dock.as_mut() else { return };
        if d.pointer.is_none() && d.hover.is_none() && d.drag.is_none() {
            return;
        }
        d.pointer = None;
        d.hover = None;
        d.press = None;
        d.cancel_drag();
        self.dock_dirty();
    }

    /// A frame callback of the dock's surface came (`time`: the compositor's ms): the animations' next step, drawn
    /// when something moved or changed.
    pub(super) fn dock_frame(&mut self, time: u32) {
        let Some(d) = self.dock.as_mut() else { return };
        d.s.frame_pending = false;
        d.frame_at = None;
        let dt = d.s.last_time.map_or(16.0, |t| time.wrapping_sub(t) as f32).clamp(1.0, 50.0);
        if d.step(dt) || d.dirty {
            d.s.last_time = Some(time);
            self.draw_dock();
        } else {
            d.s.last_time = None;
        }
    }

    /// One of W3's own messages came back.
    pub(super) fn dock_msg(&mut self, m: DockMsg) {
        match m {}
    }

    /// Item `id` of the dock menu of `app_id` was clicked (the popup closes after this).
    pub(super) fn dock_menu_event(&mut self, app_id: &str, id: i32) {
        let Some(item) = self.dock.as_ref().and_then(|d| d.items.iter().find(|i| i.app_id == app_id)).cloned() else { return };
        match dock::action(id) {
            Some(DockAction::NewWindow) => self.ctl.dock_launch(&item.app_id),
            Some(DockAction::Close) => {
                if let Some(&w) = item.windows.first() {
                    self.ctl.close_window(w);
                }
            }
            Some(DockAction::CloseAll) => item.windows.iter().for_each(|&w| self.ctl.close_window(w)),
            Some(DockAction::Pin) => {
                let mut pins = self.desk.pins.clone();
                pins.push(item.app_id);
                self.set_pins(pins);
            }
            Some(DockAction::Unpin) => {
                let key = item.app_id.to_lowercase();
                let pins = self.desk.pins.iter().filter(|p| p.to_lowercase() != key).cloned().collect();
                self.set_pins(pins);
            }
            None => {}
        }
    }

    /// The dock menu of `app_id` closed (after an action or not).
    pub(super) fn dock_menu_closed(&mut self, app_id: &str) {
        if let Some(d) = self.dock.as_mut().filter(|d| d.menu.as_deref() == Some(app_id)) {
            d.menu = None;
            self.dock_dirty();
        }
    }

    /// The dock's pins changed (a drop, the menu): the desk folds the dock from them, and the config keeps them.
    fn set_pins(&mut self, pins: Vec<String>) {
        if pins == self.desk.pins {
            return;
        }
        self.desk.pins.clone_from(&pins);
        super::pins::save(pins);
        self.update_dock();
    }

    /// A pointer event on the dock: hover (the magnification and the name), a left click (on release) focuses or
    /// launches, a left drag reorders, a right press opens the app's menu.
    pub(super) fn dock_pointer(&mut self, e: &PointerEvent) {
        let icon_px = self.island.config.dock.icon_px as f32;
        let Some(d) = self.dock.as_mut() else { return };
        let (x, y) = d.s.map.to_buffer(e.position.0, e.position.1);
        match e.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                d.pointer = Some((x, y));
                let start = scale_of(d.s.scale120) * DRAG_START;
                if let Some(Press::App { item, x: px, y: py, .. }) = d.press.as_ref()
                    && (x - px).hypot(y - py) > start
                {
                    d.drag = Some(*item);
                    d.press = None;
                }
                if let Some(from) = d.drag {
                    d.aim(from, x, icon_px);
                }
                if d.drag.is_none() && d.menu.is_none() {
                    d.focus_x = Some(x);
                }
                d.hover = if d.drag.is_some() || d.menu.is_some() { None } else { d.drawn.at(x, y) };
                self.dock_dirty();
            }
            PointerEventKind::Leave { .. } => {
                d.pointer = None;
                d.hover = None;
                d.press = None;
                d.cancel_drag();
                self.dock_dirty();
            }
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                d.press = match d.drawn.at(x, y) {
                    Some(DockHit::App(i)) => d.items.get(i).map(|item| Press::App { item: i, app_id: item.app_id.clone(), x, y }),
                    Some(DockHit::Drawer) => Some(Press::Drawer),
                    None => None,
                };
            }
            PointerEventKind::Release { button: BTN_LEFT, .. } => {
                let press = d.press.take();
                if let Some(from) = d.drag {
                    self.dock_drop(from, x);
                } else {
                    match (press, d.drawn.at(x, y)) {
                        (Some(Press::Drawer), Some(DockHit::Drawer)) => self.toggle_drawer(),
                        (Some(Press::App { item: i, app_id, .. }), Some(DockHit::App(j))) if i == j => {
                            if let Some(item) = d.items.get(i).filter(|i| i.app_id == app_id) {
                                // R6: focus the app's most recent window, or cycle its windows when already focused.
                                match dock::click_target(item, self.desk.focused_window) {
                                    Some(id) => self.ctl.dock_focus(id),
                                    None => self.ctl.dock_launch(&item.app_id),
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            PointerEventKind::Press { button: BTN_RIGHT, serial, .. } => {
                d.press = None;
                if d.drag.is_none()
                    && let Some(DockHit::App(i)) = d.drawn.at(x, y)
                {
                    self.dock_menu(i, serial);
                }
            }
            _ => {}
        }
    }

    /// Drops the dragged item `from` at the slot nearest `x`: the pins change when it lands elsewhere among them.
    fn dock_drop(&mut self, from: usize, x: f32) {
        let icon_px = self.island.config.dock.icon_px as f32;
        let Some(d) = self.dock.as_mut() else { return };
        let Some(to) = dock_slot(d.items.len(), icon_px, scale_of(d.s.scale120), x) else { return };
        let pins = dock::reorder(&self.desk.pins, &d.items, from, to);
        let kept = dock::reorder(&self.desk.pins, &d.items, from, from);
        d.cancel_drag();
        if pins == kept {
            self.dock_dirty();
            return;
        }
        // the new order shows at once where the gap was: no slide back
        d.shift.iter_mut().for_each(|s| *s = 0.0);
        d.hover = None;
        self.set_pins(pins);
        self.dock_dirty();
    }

    /// Opens item `i`'s menu above its icon at rest, grabbed with the right press's `serial`; the magnification
    /// settles while it is open.
    fn dock_menu(&mut self, i: usize, serial: u32) {
        let icon_px = self.island.config.dock.icon_px as f32;
        let lang = self.island.lang();
        let Some(d) = self.dock.as_mut() else { return };
        let Some(item) = d.items.get(i).cloned() else { return };
        let scale = scale_of(d.s.scale120);
        let n = d.items.len();
        let (ix, _, iw, _) = dock_icon(n, icon_px, scale, i);
        let top = dock_size(n, icon_px, scale).plate.1 - (6.0 * scale).round();
        let (x0, y0) = d.s.map.to_logical(ix, top);
        let (x1, _) = d.s.map.to_logical(ix + iw, top);
        let anchor = (x0.round() as i32, y0.floor() as i32, (x1 - x0).round() as i32, 1);
        d.menu = Some(item.app_id.clone());
        d.hover = None;
        self.dock_dirty();
        let items = dock::menu(&item, lang);
        self.open_popup(Owner::Dock(item.app_id), Parent::Dock, anchor, serial, items);
    }
}
