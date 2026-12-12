//! Owns the app drawer's full-output Wayland surface, keyboard and pointer actions, and icon reader. The catalogue,
//! filters and geometry are pure core state; icons live only for the opening and scale that requested them.

use super::{
    App,
    desk::DeskMsg,
    desktop, icons,
    keyboard::Key,
    launcher::{read_history, save_history},
    panels::{pixmap, scale_of},
    popup::{Owner, Parent},
    scale::{Map, Scale120},
    surface::Surface,
};
use island_core::{
    Icon, dock,
    drawer::{Drawer as Catalogue, Grid, Hit, ICON, Move, ROW},
    launcher::{self, History},
};
use island_draw::{DrawerPainter, DrawerView, Pixmap, Rect};
use smithay_client_toolkit::{
    compositor::FrameCallbackData,
    dispatch2::Dispatch2,
    seat::pointer::{AxisScroll, BTN_LEFT, BTN_RIGHT, PointerEvent, PointerEventKind},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceConfigure},
    },
    shm::slot::SlotPool,
};
use std::collections::HashMap;
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{wl_callback::WlCallback, wl_surface::WlSurface},
};

const CACHE_SIZE: usize = 256;
const ICON_BATCH: usize = 32;

/// Messages from the drawer's catalogue and icon readers.
#[derive(Debug, Clone)]
pub enum DrawerMsg {
    Apps(u64, Vec<launcher::App>),
    Icons(IconTag, Vec<(usize, Option<Icon>)>),
}

/// The scale revision also distinguishes a scale that changed away and back while a read was in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconTag {
    generation: u64,
    px: u32,
    revision: u64,
}

struct IconCache {
    tag: IconTag,
    clock: u64,
    icons: HashMap<usize, CachedIcon>,
}

struct CachedIcon {
    icon: Option<Icon>,
    used: u64,
}

impl IconCache {
    fn new(generation: u64, scale120: Scale120) -> Self {
        Self { tag: IconTag { generation, px: icon_px(scale120), revision: 0 }, clock: 0, icons: HashMap::new() }
    }

    fn rescale(&mut self, scale120: Scale120) {
        self.tag.px = icon_px(scale120);
        self.tag.revision += 1;
        self.icons.clear();
    }

    /// A failed lookup is cached, too; otherwise a missing icon would be requested on every redraw.
    fn touch(&mut self, index: usize) -> bool {
        let Some(entry) = self.icons.get_mut(&index) else { return false };
        self.clock += 1;
        entry.used = self.clock;
        true
    }

    fn get(&self, index: usize) -> Option<&Icon> {
        self.icons.get(&index)?.icon.as_ref()
    }

    fn accept(&mut self, tag: IconTag, icons: Vec<(usize, Option<Icon>)>) -> bool {
        if tag != self.tag {
            return false;
        }
        for (index, icon) in icons {
            if self.icons.len() == CACHE_SIZE {
                // The reader asks only for missing icons, so none of the incoming keys can replace an entry.
                let (&oldest, _) = self.icons.iter().min_by_key(|(_, entry)| entry.used).expect("a full cache has an oldest entry");
                self.icons.remove(&oldest);
            }
            self.clock += 1;
            self.icons.insert(index, CachedIcon { icon, used: self.clock });
        }
        true
    }
}

fn icon_px(scale120: Scale120) -> u32 {
    (ICON * scale_of(scale120)).round() as u32
}

#[derive(Default)]
pub(super) struct Drawer {
    open: Option<Box<Open>>,
    generation: u64,
    /// One batch at a time, even across a close or rescale. A reply starts a batch for the current viewport.
    reading_icons: bool,
}

struct Open {
    layer: LayerSurface,
    s: Surface,
    pm: Option<Pixmap>,
    painter: DrawerPainter,
    state: Catalogue,
    loaded: bool,
    grid: Grid,
    history: History,
    query: String,
    preedit: String,
    pointer: Option<(f32, f32)>,
    /// Clicks resolve against the displayed tiles, even if a scroll is waiting for the next frame.
    drawn_scroll: f32,
    /// An outside press can still be in the pointer frame when the compositor dismisses the menu.
    dismissing_menu: bool,
    /// Pointer events and icon batches share one compositor callback. Immediate paints satisfy queued redraws
    /// without cancelling the outstanding callback.
    dirty: bool,
    waiting_for_frame: bool,
    caret: Rect,
    icons: IconCache,
    pool: SlotPool,
}

impl Drawer {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn find(&self, pick: &dyn Fn(&Surface) -> bool) -> bool {
        self.open.as_ref().is_some_and(|o| pick(&o.s))
    }

    pub(super) fn surface(&self) -> Option<&WlSurface> {
        self.open.as_ref().map(|o| o.layer.wl_surface())
    }

    pub(super) fn focused(&self, surface: &WlSurface) -> bool {
        self.surface() == Some(surface)
    }

    pub(super) fn popup_parent(&self) -> Option<(&LayerSurface, Scale120)> {
        self.open.as_ref().map(|o| (&o.layer, o.s.scale120))
    }

    pub(super) fn menu_dismissed(&mut self, conn: &Connection, qh: &QueueHandle<App>) {
        if let Some(o) = self.open.as_mut() {
            o.dismissing_menu = true;
            conn.display().sync(qh, DismissedMenu(self.generation));
        }
    }

    pub(super) fn consume_menu_press(&mut self) -> bool {
        self.open.as_mut().is_some_and(|o| std::mem::take(&mut o.dismissing_menu))
    }
}

impl Open {
    fn hit(&self, (x, y): (f32, f32)) -> Hit {
        self.grid.hit(self.state.len(), self.state.scroll(), x, y)
    }

    fn hover(&self) -> Option<usize> {
        match self.hit(self.pointer?) {
            Hit::Tile(i) => Some(i),
            _ => None,
        }
    }

    fn filter(&mut self) {
        if self.preedit.is_empty() {
            self.state.filter(&self.query, &self.history);
        } else {
            self.state.filter(&format!("{}{}", self.query, self.preedit), &self.history);
        }
    }

    /// Visible tiles take priority over prefetched ones. Never queue work for an old viewport behind a read.
    fn wanted_icons(&mut self) -> Vec<(usize, String)> {
        let visible = self.grid.visible(self.state.len(), self.state.scroll(), 0);
        let nearby = self.grid.visible(self.state.len(), self.state.scroll(), 1);
        let order = visible.clone().chain(visible.end..nearby.end).chain(nearby.start..visible.start);
        let mut want = Vec::new();
        for tile in order {
            let Some((index, app)) = self.state.app(tile) else { continue };
            if !self.icons.touch(index) && want.len() < ICON_BATCH {
                let name = if app.icon.is_empty() { &app.id } else { &app.icon };
                want.push((index, name.clone()));
            }
        }
        want
    }
}

/// Once the dismissal's queued events have drained, the next press belongs to the drawer again.
struct DismissedMenu(u64);

impl Dispatch2<WlCallback, App> for DismissedMenu {
    fn event(&self, app: &mut App, _: &WlCallback, _: <WlCallback as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {
        if app.drawer.generation == self.0
            && let Some(o) = app.drawer.open.as_mut()
        {
            o.dismissing_menu = false;
        }
    }
}

impl App {
    pub(super) fn toggle_drawer(&mut self) {
        if self.drawer.is_open() {
            return self.close_drawer();
        }
        let Some(output) = self.output.clone() else { return };
        // The pool grows when the compositor configures the surface's size.
        let Ok(pool) = SlotPool::new(4096, &self.shm) else {
            eprintln!("rusty-island: no shared memory for the app drawer");
            return;
        };
        self.close_launcher();
        self.close_prompt();
        self.close_popup();
        self.menu_ask = None;
        let scale120 = self.surface.as_ref().map_or_else(|| 120 * self.outputs.info(&output).map_or(1, |i| i.scale_factor.max(1)) as u32, |l| l.s.scale120);
        let qh = &self.qh;
        let layer = self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Overlay, Some("rusty-island-drawer"), Some(&output));
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let s = Surface::new(layer.wl_surface(), self.fractional.as_ref(), scale120, qh);
        layer.commit();
        self.drawer.generation += 1;
        let generation = self.drawer.generation;
        self.drawer.open = Some(Box::new(Open {
            layer,
            s,
            pm: None,
            painter: DrawerPainter::default(),
            state: Catalogue::default(),
            loaded: false,
            grid: Grid::new((0, 0)),
            history: read_history(),
            query: String::new(),
            preedit: String::new(),
            pointer: None,
            drawn_scroll: 0.0,
            dismissing_menu: false,
            dirty: false,
            waiting_for_frame: false,
            caret: Rect::default(),
            icons: IconCache::new(generation, scale120),
            pool,
        }));
        self.draw_dock();
        let (lang, tx) = (self.island.lang(), self.ctl.sender());
        let run = move || {
            let _ = tx.send(DeskMsg::Drawer(DrawerMsg::Apps(generation, desktop::apps(lang))));
        };
        if let Err(e) = std::thread::Builder::new().name("drawer-apps".into()).spawn(run) {
            eprintln!("rusty-island: no drawer reader: {e}");
        }
    }

    pub(super) fn close_drawer(&mut self) {
        let Some(parent) = self.drawer.open.take() else { return };
        if self.drawer_popup_surface().is_some() {
            self.close_popup();
        }
        drop(parent);
        self.keyboard.drawer_closed();
        self.draw_dock();
    }

    pub(super) fn drawer_configured(&mut self, config: LayerSurfaceConfigure) {
        let Some(o) = self.drawer.open.as_mut() else { return };
        let logical = config.new_size;
        if logical.0 == 0 || logical.1 == 0 {
            return;
        }
        o.s.fit(Map::from_logical(logical, o.s.scale120));
        o.s.configured = true;
        o.s.set_input(&self.compositor, Some((0, 0, logical.0 as i32, logical.1 as i32)));
        o.grid = Grid::new(logical);
        o.state.clamp_scroll(o.grid);
        self.paint_drawer();
    }

    pub(super) fn rescale_drawer(&mut self, scale120: Scale120) {
        let Some(o) = self.drawer.open.as_mut().filter(|o| o.s.scale120 != scale120) else { return };
        o.s.scale120 = scale120;
        o.icons.rescale(scale120);
        if o.s.configured {
            o.s.fit(Map::from_logical(o.s.map.logical, scale120));
            self.paint_drawer();
        }
    }

    pub(super) fn drawer_msg(&mut self, msg: DrawerMsg) {
        match msg {
            DrawerMsg::Apps(generation, apps) => {
                if let Some(o) = self.drawer.open.as_mut().filter(|_| generation == self.drawer.generation) {
                    o.state.set_apps(apps);
                    o.loaded = true;
                    o.filter();
                    self.paint_drawer();
                }
            }
            DrawerMsg::Icons(tag, icons) => {
                self.drawer.reading_icons = false;
                if self.drawer.open.as_mut().is_some_and(|o| o.icons.accept(tag, icons)) {
                    self.queue_drawer_frame();
                } else {
                    self.ask_drawer_icons();
                }
            }
        }
    }

    fn open_drawer_menu(&mut self, index: usize, serial: u32) {
        let Some(o) = self.drawer.open.as_ref() else { return };
        let Some((_, app)) = o.state.app(index) else { return };
        let app_id = desktop::dock_id(app, &self.desk.pins, self.desk.windows.iter().map(|w| w.app_id.as_str()));
        let item = dock::pin_item(dock::is_pinned(&self.desk.pins, app_id), self.island.lang());
        let anchor = tile_anchor(o.grid, index, o.drawn_scroll);
        self.open_popup(Owner::Drawer(app_id.to_owned()), Parent::Drawer, anchor, serial, vec![item]);
    }

    pub(super) fn drawer_pointer(&mut self, e: &PointerEvent) {
        let Some(o) = self.drawer.open.as_mut() else { return };
        let point = (e.position.0 as f32, e.position.1 as f32);
        match e.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                let was = o.hover();
                o.pointer = Some(point);
                if o.hover() != was {
                    self.queue_drawer_frame();
                }
            }
            PointerEventKind::Leave { .. } => self.drawer_unhover(),
            PointerEventKind::Press { button, serial, .. } => match o.grid.hit(o.state.len(), o.drawn_scroll, point.0, point.1) {
                Hit::Tile(i) if button == BTN_LEFT => self.launch_drawer_app(i),
                Hit::Tile(i) if button == BTN_RIGHT => self.open_drawer_menu(i, serial),
                Hit::Outside => self.close_drawer(),
                _ => {} // The search field already has focus.
            },
            PointerEventKind::Axis { vertical, .. } => {
                // The menu stays anchored to its tile, so the grid must not scroll under it.
                if self.popup.as_ref().is_some_and(|m| m.on_drawer()) {
                    return;
                }
                let was = o.hover();
                o.pointer = Some(point);
                if o.state.scroll_by(o.grid, axis_delta(vertical)) || o.hover() != was {
                    self.queue_drawer_frame();
                }
            }
            _ => {}
        }
    }

    pub(super) fn drawer_unhover(&mut self) {
        if let Some(o) = self.drawer.open.as_mut() {
            let hovered = o.hover().is_some();
            o.pointer = None;
            if hovered {
                self.queue_drawer_frame();
            }
        }
    }

    /// Mark visual changes without drawing or attaching a buffer until the compositor signals the next frame.
    fn queue_drawer_frame(&mut self) {
        let Some(o) = self.drawer.open.as_mut().filter(|o| o.s.configured) else { return };
        o.dirty = true;
        if !o.waiting_for_frame {
            o.waiting_for_frame = true;
            let wl = o.layer.wl_surface();
            wl.frame(&self.qh, FrameCallbackData(wl.clone()));
            o.layer.commit();
        }
    }

    pub(super) fn drawer_frame(&mut self) {
        if let Some(o) = self.drawer.open.as_mut() {
            o.waiting_for_frame = false;
            if o.dirty {
                self.paint_drawer();
            }
        }
    }

    pub(super) fn drawer_key(&mut self, key: Key) {
        let Some(o) = self.drawer.open.as_mut() else { return };
        let movement = match key {
            Key::Left => Some(Move::Left),
            Key::Right => Some(Move::Right),
            Key::Up => Some(Move::Up),
            Key::Down => Some(Move::Down),
            Key::First => Some(Move::First),
            Key::Last => Some(Move::Last),
            Key::PageUp => Some(Move::PageUp),
            Key::PageDown => Some(Move::PageDown),
            Key::Close if o.query.is_empty() && o.preedit.is_empty() => return self.close_drawer(),
            Key::Close | Key::Clear => {
                o.query.clear();
                o.preedit.clear();
                None
            }
            Key::Enter => {
                let selected = o.state.selected();
                return self.launch_drawer_app(selected);
            }
            Key::Backspace => {
                if o.query.pop().is_none() {
                    return;
                }
                None
            }
            Key::DeleteWord => {
                let kept = o.query.trim_end().trim_end_matches(|c: char| !c.is_whitespace()).len();
                if kept == o.query.len() {
                    return;
                }
                o.query.truncate(kept);
                None
            }
            Key::Text(text) => {
                o.query.push_str(&text);
                None
            }
            Key::NextSection | Key::PrevSection => return,
        };
        if let Some(movement) = movement {
            if !o.state.navigate(o.grid, movement) {
                return;
            }
        } else {
            o.filter();
        }
        self.paint_drawer();
    }

    pub(super) fn drawer_text(&mut self, commit: Option<&str>, preedit: &str) {
        let Some(o) = self.drawer.open.as_ref() else { return };
        if commit.is_none_or(str::is_empty) && o.preedit == preedit {
            return;
        }
        if self.drawer_popup_surface().is_some() {
            // Typing re-filters the grid and moves the tile the menu points at.
            self.close_popup();
        }
        let Some(o) = self.drawer.open.as_mut() else { return };
        o.query.push_str(commit.unwrap_or(""));
        preedit.clone_into(&mut o.preedit);
        o.filter();
        self.paint_drawer();
    }

    pub(super) fn drawer_caret(&mut self) {
        if let Some(o) = self.drawer.open.as_ref().filter(|o| o.s.configured) {
            self.keyboard.caret(o.s.map.region(o.caret));
        }
    }

    fn launch_drawer_app(&mut self, tile: usize) {
        let Some(o) = self.drawer.open.as_mut() else { return };
        let Some((_, app)) = o.state.app(tile) else { return };
        let id = app.id.clone();
        o.history.used(&launcher::app_key(&id));
        save_history(&o.history);
        self.close_drawer();
        self.ctl.dock_launch(&id);
    }

    fn paint_drawer(&mut self) {
        let lang = self.island.lang();
        let Some(o) = self.drawer.open.as_mut().filter(|o| o.s.configured) else { return };
        let (w, h) = o.s.map.buffer;
        let hover = o.hover();
        let Some(pm) = pixmap(&mut o.pm, w, h) else { return };
        let view =
            DrawerView { state: &o.state, loaded: o.loaded, grid: o.grid, query: &o.query, preedit: &o.preedit, hover, scale: scale_of(o.s.scale120), lang };
        o.caret = o.painter.draw(pm, self.island.fonts_mut(), &view, |index| o.icons.get(index));
        o.s.present(&mut o.pool, &self.qh, pm.data(), w as usize, false);
        o.drawn_scroll = o.state.scroll();
        o.dirty = false;
        self.drawer_caret();
        self.ask_drawer_icons();
    }

    fn ask_drawer_icons(&mut self) {
        if self.drawer.reading_icons {
            return;
        }
        let Some(o) = self.drawer.open.as_mut().filter(|o| o.s.configured) else { return };
        let want = o.wanted_icons();
        if want.is_empty() {
            return;
        }
        let (tag, tx) = (o.icons.tag, self.ctl.sender());
        let run = move || {
            let icons = want.into_iter().map(|(i, name)| (i, icons::lookup_uncached(&name, tag.px))).collect();
            let _ = tx.send(DeskMsg::Drawer(DrawerMsg::Icons(tag, icons)));
        };
        match std::thread::Builder::new().name("drawer-icons".into()).spawn(run) {
            Ok(_) => self.drawer.reading_icons = true,
            Err(e) => eprintln!("rusty-island: no drawer icon reader: {e}"),
        }
    }
}

fn axis_delta(a: AxisScroll) -> f32 {
    const NOTCH: f32 = ROW / 3.0;
    if a.value120 != 0 {
        a.value120 as f32 / 120.0 * NOTCH
    } else if a.discrete != 0 {
        a.discrete as f32 * NOTCH
    } else {
        a.absolute as f32
    }
}

/// Only the visible part of the displayed tile is an anchor, in surface-local logical pixels.
fn tile_anchor(grid: Grid, index: usize, scroll: f32) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = grid.tile(index, scroll);
    let (_, top, _, height) = grid.viewport;
    let (left, right) = (x.floor() as i32, (x + w).ceil() as i32);
    let (start, end) = (y.max(top).floor() as i32, (y + h).min(top + height).ceil() as i32);
    (left, start, right - left, end - start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_cache_is_bounded_and_recency_includes_missing_icons() {
        let mut cache = IconCache::new(1, 120);
        let filled = (0..CACHE_SIZE).map(|i| (i, None)).collect();
        assert!(cache.accept(cache.tag, filled));
        assert!(cache.touch(0));
        let icon = Icon { w: 1, h: 1, rgba: vec![0; 4].into() };
        assert!(cache.accept(cache.tag, vec![(CACHE_SIZE, Some(icon.clone()))]));
        assert_eq!(cache.icons.len(), CACHE_SIZE);
        assert!(!cache.touch(1), "the oldest icon was evicted");
        assert!(cache.touch(0), "a missing icon was used recently");
        assert_eq!(cache.get(CACHE_SIZE), Some(&icon));
    }

    #[test]
    fn old_openings_and_scales_cannot_repopulate_an_icon_cache() {
        let mut cache = IconCache::new(2, 120);
        let old_size = cache.tag;
        assert!(!cache.accept(IconTag { generation: 1, ..old_size }, vec![(2, None)]));
        assert!(cache.accept(old_size, vec![(1, None)]));
        cache.rescale(150);
        assert!(!cache.touch(1));
        assert!(!cache.accept(old_size, vec![(2, None)]));
        cache.rescale(120);
        assert!(!cache.accept(old_size, vec![(2, None)]), "a round trip to the same scale is still stale");
        assert!(!cache.touch(2));
        assert!(cache.accept(cache.tag, vec![(3, None)]));
        assert!(cache.touch(3));
    }

    #[test]
    fn smooth_axis_pixels_and_fractional_wheel_steps_keep_their_distance() {
        assert_eq!(axis_delta(AxisScroll { absolute: 1.75, ..AxisScroll::default() }), 1.75);
        assert_eq!(axis_delta(AxisScroll { absolute: 15.0, discrete: 1, ..AxisScroll::default() }), ROW / 3.0);
        assert_eq!(axis_delta(AxisScroll { absolute: -7.5, value120: -60, ..AxisScroll::default() }), -ROW / 6.0);
    }

    #[test]
    fn popup_anchors_to_the_visible_tile_not_the_unscrolled_row() {
        let grid = Grid::new((520, 430));
        assert_eq!(tile_anchor(grid, 0, 20.5), (39, 96, 106, 89), "partially clipped at the top");
        assert_eq!(tile_anchor(grid, 8, 15.5), (39, 307, 106, 99), "partially clipped at the bottom");
    }
}
