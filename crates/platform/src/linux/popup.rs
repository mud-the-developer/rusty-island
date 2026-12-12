//! Owns the shared layer-parent menu: it is drawn as an `xdg_popup`, grabbed with the opening click's serial,
//! and anchored in the parent bar, dock, or drawer's logical pixels. The owner receives the selected action.

use super::{
    App, Own,
    panels::{pixmap, scale_of},
    scale::{Map, Scale120},
    surface::Surface,
};
use island_core::{
    bar::TrayKey,
    dock::{self, DockAction},
    menu::MenuItem,
};
use island_draw::{MenuDrawn, MenuLayout, Pixmap, draw_menu, menu_size};
use smithay_client_toolkit::{
    seat::pointer::{BTN_LEFT, PointerEvent, PointerEventKind},
    shell::xdg::popup::Popup,
};
use std::time::{Duration, Instant};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::xdg::shell::client::xdg_positioner;

/// Whose menu a popup is: who hears its clicks and its close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Owner {
    /// A tray item's dbusmenu: `Event(id, "clicked")`, then `Event(0, "closed")`.
    Tray(TrayKey),
    /// A dock app's menu (by its app id as the dock item has it): W3's `dock_menu_event` / `dock_menu_closed`.
    Dock(String),
    /// An installed app's dock identity, captured from its drawer tile.
    Drawer(String),
}

/// The surface a popup hangs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Parent {
    /// Opens below the anchor.
    Bar,
    /// Opens above the anchor.
    Dock,
    /// Opens below a tile, or flips above it when constrained.
    Drawer,
}

/// The open popup.
pub(super) struct PopupMenu {
    popup: Popup,
    pub s: Surface,
    owner: Owner,
    items: Vec<MenuItem>,
    pm: Option<Pixmap>,
    drawn: MenuDrawn,
    hover: Option<i32>,
}

impl PopupMenu {
    pub fn is(&self, popup: &Popup) -> bool {
        self.popup == *popup
    }

    pub fn on_drawer(&self) -> bool {
        matches!(self.owner, Owner::Drawer(_))
    }
}

/// How long a tray menu ask waits for its items: a later reply opens no popup (the user has moved on).
const MENU_WAIT: Duration = Duration::from_millis(1500);

/// A click asked tray item `key` for its menu; the popup opens when the items come, grabbed with `serial` under
/// `anchor` (the icon on the bar, logical px).
pub(super) struct MenuAsk {
    pub key: TrayKey,
    pub serial: u32,
    pub anchor: (i32, i32, i32, i32),
    pub at: Instant,
}

impl App {
    /// The only popup the drawer may share its keyboard focus with.
    pub(super) fn drawer_popup_surface(&self) -> Option<&WlSurface> {
        self.popup.as_ref().filter(|m| m.on_drawer()).map(|m| m.popup.wl_surface())
    }

    /// The menu tray item `key` was asked for came: open it under the icon, when the click that asked is still the
    /// last click and at most [`MENU_WAIT`] old. Otherwise (or with nothing to show) the item hears it closed.
    pub(super) fn open_menu(&mut self, key: TrayKey, items: Vec<MenuItem>) {
        match self.menu_ask.take_if(|a| a.key == key).filter(|a| a.at.elapsed() < MENU_WAIT) {
            Some(ask) => self.open_popup(Owner::Tray(key), Parent::Bar, ask.anchor, ask.serial, items),
            None => self.ctl.tray_menu_closed(&key),
        }
    }

    /// Opens `items` as a popup of `parent` at `anchor` (x, y, w, h in the parent surface's logical px), grabbed with
    /// `serial` (the opening click's). Any open popup closes first. When it cannot open (nothing visible, no
    /// `xdg_wm_base`, no seat, no parent surface) `owner` hears it closed at once.
    pub(super) fn open_popup(&mut self, owner: Owner, parent: Parent, anchor: (i32, i32, i32, i32), serial: u32, items: Vec<MenuItem>) {
        self.close_popup();
        let seat = self.pointer.as_ref().map(|p| p.seat.clone());
        let layer = match parent {
            Parent::Bar => self.bar.as_ref().map(|b| (&b.layer, b.s.scale120)),
            Parent::Dock => self.dock.as_ref().map(|d| (&d.layer, d.s.scale120)),
            Parent::Drawer => self.drawer.popup_parent(),
        };
        let (Some(xdg), Some(seat), Some((layer, scale120))) = (self.xdg.as_ref(), seat, layer) else {
            self.popup_closed(owner);
            return;
        };
        let (w, h) = if items.iter().any(|i| i.visible) { menu_size(self.island.fonts_mut(), &items, scale_of(scale120)) } else { (0, 0) };
        if w == 0 || h == 0 {
            self.popup_closed(owner);
            return;
        }
        let Ok(wm) = xdg.get() else {
            self.popup_closed(owner);
            return;
        };
        let positioner = wm.create_positioner(&self.qh, Own);
        let map = Map::new((w, h), scale120);
        let (lw, lh) = (map.logical.0 as i32, map.logical.1 as i32);
        positioner.set_size(lw, lh);
        let (ax, ay, aw, ah) = anchor;
        positioner.set_anchor_rect(ax, ay, aw.max(1), ah.max(1));
        let (edge, gravity) = match parent {
            Parent::Bar | Parent::Drawer => (xdg_positioner::Anchor::Bottom, xdg_positioner::Gravity::Bottom),
            Parent::Dock => (xdg_positioner::Anchor::Top, xdg_positioner::Gravity::Top),
        };
        positioner.set_anchor(edge);
        positioner.set_gravity(gravity);
        positioner.set_constraint_adjustment(
            xdg_positioner::ConstraintAdjustment::SlideX | xdg_positioner::ConstraintAdjustment::SlideY | xdg_positioner::ConstraintAdjustment::FlipY,
        );
        let wl = self.compositor.create_surface(&self.qh);
        let popup = Popup::from_surface(None, &positioner, &self.qh, wl.clone(), xdg);
        positioner.destroy();
        let popup = match popup {
            Ok(p) => p,
            Err(e) => {
                eprintln!("rusty-island: no popup: {e}");
                self.popup_closed(owner);
                return;
            }
        };
        layer.get_popup(popup.xdg_popup());
        // The grab makes off-popup presses dismiss the menu rather than activate its parent.
        popup.xdg_popup().grab(&seat, serial);
        let mut s = Surface::new(&wl, self.fractional.as_ref(), scale120, &self.qh);
        s.fit(map);
        popup.xdg_surface().set_window_geometry(0, 0, lw, lh);
        wl.commit();
        self.popup = Some(PopupMenu { popup, s, owner, items, pm: None, drawn: MenuDrawn::default(), hover: None });
    }

    /// Draws the open popup and commits it.
    pub(super) fn draw_popup(&mut self) {
        let Some(m) = self.popup.as_mut().filter(|m| m.s.configured) else { return };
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

    /// The popup's scale changed.
    pub(super) fn rescale_popup(&mut self, scale120: Scale120) {
        let Some(m) = self.popup.as_mut().filter(|m| m.s.scale120 != scale120) else { return };
        m.s.scale120 = scale120;
        self.draw_popup();
    }

    /// Closes the popup, if open; its owner hears it.
    pub(super) fn close_popup(&mut self) {
        if let Some(PopupMenu { popup, owner, .. }) = self.popup.take() {
            if matches!(owner, Owner::Drawer(_)) {
                let surface = popup.wl_surface().clone();
                drop(popup);
                self.drawer_popup_closed(&surface);
            }
            self.popup_closed(owner);
        }
    }

    /// The pointer went away: nothing is hovered on the popup any more.
    pub(super) fn popup_unhover(&mut self) {
        if let Some(m) = self.popup.as_mut().filter(|m| m.hover.is_some()) {
            m.hover = None;
            self.draw_popup();
        }
    }

    /// A pointer event on the popup: hover, and a left click on an item carries it out and closes the popup.
    pub(super) fn popup_pointer(&mut self, e: &PointerEvent) {
        let Some(m) = self.popup.as_mut() else { return };
        let (x, y) = m.s.map.to_buffer(e.position.0, e.position.1);
        let hover = match e.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => m.drawn.at(x, y),
            PointerEventKind::Leave { .. } => None,
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                if let Some(id) = m.drawn.at(x, y) {
                    let owner = m.owner.clone();
                    match &owner {
                        Owner::Tray(key) => self.ctl.tray_menu_event(key, id),
                        Owner::Dock(app_id) => self.dock_menu_event(app_id, id),
                        Owner::Drawer(app_id) => match dock::action(id) {
                            Some(DockAction::Pin) => self.set_app_pinned(app_id, true),
                            Some(DockAction::Unpin) => self.set_app_pinned(app_id, false),
                            _ => {}
                        },
                    }
                    self.close_popup();
                }
                return;
            }
            _ => return,
        };
        if hover != m.hover {
            m.hover = hover;
            self.draw_popup();
        }
    }

    /// Tells `owner` its popup closed (after an action or not).
    fn popup_closed(&mut self, owner: Owner) {
        match owner {
            Owner::Tray(key) => self.ctl.tray_menu_closed(&key),
            Owner::Dock(app_id) => self.dock_menu_closed(&app_id),
            Owner::Drawer(_) => {}
        }
    }
}
