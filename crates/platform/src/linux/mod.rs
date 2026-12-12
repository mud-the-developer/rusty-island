//! The Linux backend (niri and other wlroots-style compositors): layer-shell surfaces on one output (the island at
//! the top centre, and with `[bar]` / `[dock]` the bar across the top and the dock at the bottom, see `panels` and `dockpanel`),
//! frames drawn only while something moves or changes, and reader threads for niri, notifications, MPRIS and the
//! bar's sources (`desk`).
//!
//! Milestone 4's slices hook in here at fixed points (each hook lives in its owner's file; this file is Main's):
//! W1 activities and 5G (`activity`, `backlight`, `privacy`, `uesse`), W2 the control center (`control`, `wifi`,
//! `bt`, `profiles`), W3 the dock (`dockpanel`, `pins`), W4 the launcher (`keyboard`, `launcher`, `prompt`).

pub mod activity;
pub mod audio;
mod backlight;
mod bt;
pub mod cli;
pub mod clock;
pub mod control;
pub mod desk;
pub mod desktop;
pub mod dockpanel;
pub mod drawer;
pub mod fonts;
pub mod icons;
pub mod ime;
mod keyboard;
pub mod launcher;
mod modem;
pub mod mpris;
pub mod net;
pub mod niri;
pub mod notes;
pub mod notify;
mod panels;
pub mod pins;
mod popup;
pub mod power;
mod privacy;
mod profiles;
mod prompt;
pub mod scale;
mod surface;
pub mod svgicon;
pub mod tray;
pub mod ue;
mod uesse;
mod wifi;

use self::{
    desk::{Control, Desk, DeskCtl, DeskMsg, MediaOp, Reason, StartError},
    dockpanel::Dock,
    panels::Bar,
    popup::{MenuAsk, PopupMenu},
    scale::{Map, Scale120},
    surface::Surface,
};
use crate::Island;
use island_core::{
    Note, Snapshot,
    activity::Activity,
    island::{AppEvent, Effect},
    launcher::Command,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_dispatch2, delegate_registry,
    dispatch2::Dispatch2,
    globals::GlobalData,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle, RegistrationToken, channel,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState, SimpleGlobal},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{AxisScroll, BTN_LEFT, BTN_RIGHT, PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        xdg::popup::{Popup, PopupConfigure, PopupHandler},
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer::WlPointer, wl_seat::WlSeat, wl_surface::WlSurface},
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::{
    activation::v1::client::{
        xdg_activation_token_v1::{self, XdgActivationTokenV1},
        xdg_activation_v1::XdgActivationV1,
    },
    shell::client::{xdg_positioner::XdgPositioner, xdg_wm_base::XdgWmBase},
};

/// How often `Tick` comes while the island waits for a deadline (a banner, feedback), as on Windows.
const TICK: Duration = Duration::from_millis(200);
/// How often `--demo` sends a made-up notification.
const DEMO: Duration = Duration::from_millis(2_500);
/// Touchpad scrolling (no wheel steps): logical px of travel per workspace.
const SMOOTH_STEP: f64 = 40.0;
/// How long a clicked notification waits for its activation token before it opens without one.
const TOKEN_WAIT: Duration = Duration::from_millis(500);

/// Runs the island until the compositor goes away. `demo` shows a made-up notification now and then. Returns the
/// process exit code: 0 when the compositor closed the connection, 1 without a usable Wayland display or session
/// bus (or after a protocol error), 3 when another notification server owns the name.
pub fn run(island: Island, demo: bool) -> i32 {
    match start(island, demo) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("rusty-island: {e}");
            1
        }
    }
}

fn start(mut island: Island, demo: bool) -> Result<i32, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland display: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn).map_err(|e| format!("Wayland: {e}"))?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor: {e}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| format!("the compositor has no layer shell: {e}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm: {e}"))?;
    let pool = SlotPool::new(256 * 1024, &shm).map_err(|e| format!("shared memory: {e}"))?;
    // crisp at 125 %: both, or the integer buffer scale
    let fractional = globals.bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, Own).ok().zip(globals.bind::<WpViewporter, _, _>(&qh, 1..=1, Own).ok());
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new().map_err(|e| format!("event loop: {e}"))?;
    let handle = event_loop.handle();
    // W4: colour emoji for the text renderer
    if let Some(spec) = launcher::emoji_font() {
        island.fonts_mut().set_emoji(&spec);
    }

    // an empty desk first: whatever the readers find from now on is news, the notification that started us too
    let mut desk = Desk::default();
    if island.config.dock.enabled {
        desk.pins = island.config.dock.pins.clone();
    }
    let last = desk.snapshot();
    island.event(AppEvent::SnapshotUpdated { snapshot: last.clone(), now_ms: 0 });
    let (tx, rx) = channel::channel();
    // with `[bar] enabled` the bar's readers start too; their parts land in `desk` and `apply` says which view changed
    let ctl = match DeskCtl::start(tx.clone(), &island.config) {
        Ok(ctl) => ctl,
        Err(StartError::NameTaken { owner }) => {
            eprintln!("rusty-island: the bus name is taken ({owner}); stop the other notification server (mako?) or island first");
            return Ok(3);
        }
        Err(StartError::Bus(e)) => return Err(format!("the session bus: {e}")),
    };
    let cell = (island.config.bar.enabled && island.config.cell.enabled).then(|| modem::spawn(tx));

    let mut app = App {
        island,
        desk,
        last,
        ctl,
        start: Instant::now(),
        qh: qh.clone(),
        handle: handle.clone(),
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        seats: SeatState::new(&globals, &qh),
        cursor_shape: CursorShapeManager::bind(&globals, &qh).ok(),
        activation: globals.bind(&qh, 1..=1, Own).ok(),
        // xdg_wm_base answers its pings through sctk (GlobalData); version 5 is all the popup asks for
        xdg: globals.bind::<XdgWmBase, _, _>(&qh, 1..=5, GlobalData).ok().map(SimpleGlobal::from_bound),
        compositor,
        layer_shell,
        shm,
        pool,
        fractional,
        output: None,
        surface: None,
        bar: None,
        cell,
        cell_timer: None,
        dock: None,
        popup: None,
        menu_ask: None,
        center: control::Center::default(),
        launcher: launcher::Launcher::default(),
        drawer: drawer::Drawer::default(),
        prompt: prompt::Prompt::default(),
        keyboard: keyboard::Keyboard::new(&globals, &qh),
        pointer: None,
        hovered: false,
        wheel: Wheel::default(),
        bar_wheel: Wheel::default(),
        tick: None,
        expiry: HashMap::new(),
        opening: Vec::new(),
    };
    // the outputs' names, before picking one
    queue.roundtrip(&mut app).map_err(|e| format!("Wayland: {e}"))?;
    WaylandSource::new(conn.clone(), queue).insert(handle.clone()).map_err(|e| format!("event loop: {e}"))?;
    handle
        .insert_source(rx, |e, (), app: &mut App| {
            if let channel::Event::Msg(m) = e {
                app.desk_msg(m);
            }
        })
        .map_err(|e| format!("event loop: {e}"))?;
    if demo {
        let mut n = 0;
        handle
            .insert_source(Timer::from_duration(DEMO), move |_, (), app: &mut App| {
                n += 1;
                app.ctl.demo(n);
                TimeoutAction::ToDuration(DEMO)
            })
            .map_err(|e| format!("event loop: {e}"))?;
    }
    app.place(None);
    loop {
        if let Err(e) = event_loop.dispatch(None, &mut app) {
            if let Some(p) = conn.protocol_error() {
                return Err(format!("Wayland protocol error: {} on {}@{}", p.message, p.object_interface, p.object_id));
            }
            eprintln!("rusty-island: the compositor went away: {e}");
            return Ok(0);
        }
    }
}

/// The main thread's state: the island, the desk it shows, and the layer surfaces on one output.
struct App {
    island: Island,
    desk: Desk,
    /// The last snapshot the island got.
    last: Snapshot,
    ctl: DeskCtl,
    start: Instant,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    /// Every surface's buffers.
    pool: SlotPool,
    fractional: Option<(WpFractionalScaleManagerV1, WpViewporter)>,
    cursor_shape: Option<CursorShapeManager>,
    activation: Option<XdgActivationV1>,
    /// For the tray menu's popup; None: no tray menus.
    xdg: Option<SimpleGlobal<XdgWmBase, 5>>,
    /// The output the surfaces are on; None while there are none.
    output: Option<wl_output::WlOutput>,
    /// The island's surface.
    surface: Option<IslandSurface>,
    /// The bar (`[bar] enabled`).
    bar: Option<Bar>,
    cell: Option<modem::View>,
    /// The modem's absolute expiry is one wakeup, not a reason to redraw every tick.
    cell_timer: Option<(u64, RegistrationToken)>,
    /// The dock (`[dock] enabled`).
    dock: Option<Dock>,
    /// The open popup (a tray item's menu, a dock app's menu).
    popup: Option<PopupMenu>,
    /// The tray menu a click asked for and waits for.
    menu_ask: Option<MenuAsk>,
    /// W2: the control center.
    center: control::Center,
    /// The exclusive keyboard surfaces and their shared seat.
    launcher: launcher::Launcher,
    drawer: drawer::Drawer,
    prompt: prompt::Prompt,
    keyboard: keyboard::Keyboard,
    pointer: Option<Pointer>,
    /// Whether the pointer is on the pill.
    hovered: bool,
    wheel: Wheel,
    /// The wheel over the bar's volume item.
    bar_wheel: Wheel,
    tick: Option<RegistrationToken>,
    /// Notifications' expiry timers, by id.
    expiry: HashMap<u64, RegistrationToken>,
    /// Clicked notifications waiting for their activation token; their closing waits too, so the app hears
    /// `ActivationToken` and `ActionInvoked` before `NotificationClosed`.
    opening: Vec<Opening>,
}

/// The island's layer surface.
struct IslandSurface {
    layer: LayerSurface,
    s: Surface,
}

/// Which of the surfaces an event is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Island,
    Bar,
    Dock,
    Popup,
    /// W2's surfaces.
    Control,
    /// W4's surfaces.
    Launcher,
    Drawer,
    Prompt,
}

struct Pointer {
    wl: WlPointer,
    seat: WlSeat,
    shape: Option<WpCursorShapeDeviceV1>,
    /// The serial of the last button press, for activation tokens.
    serial: u32,
}

struct Opening {
    id: u64,
    closes: Vec<Reason>,
}

impl App {
    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    /// The config's own scale for the notch (`[island] scale`).
    fn island_factor(&self) -> f32 {
        self.island.config.island.scale.unwrap_or(1.0).clamp(0.5, 3.0)
    }

    /// The scale the island draws at: the compositor's, times the config's own.
    fn draw_scale(&self, scale120: Scale120) -> f32 {
        scale120 as f32 / 120.0 * self.island_factor()
    }

    fn event(&mut self, e: AppEvent) {
        for fx in self.island.event(e) {
            self.effect(fx);
        }
        self.sync_cell_view();
        self.keep_ticking();
        self.animate();
    }

    /// W1 changed `self.island.activities`: tick while one waits for its deadline, and draw what it shows.
    fn activities_changed(&mut self) {
        self.sync_cell_view();
        self.keep_ticking();
        self.animate();
    }

    /// Keep the absolute close timer even when another activity covers the view. Poll only when it actually wins.
    fn sync_cell_view(&mut self) {
        let Some(cell) = &mut self.cell else { return };
        let deadline = self.island.activities.cell_deadline();
        if self.cell_timer.map(|(ms, _)| ms) != deadline {
            if let Some((_, timer)) = self.cell_timer.take() {
                self.handle.remove(timer);
            }
            if let Some(ms) = deadline {
                let timer = Timer::from_deadline(self.start + Duration::from_millis(ms));
                let token = self.handle.insert_source(timer, |_, (), app: &mut App| {
                    app.cell_timer = None;
                    app.event(AppEvent::Tick { now_ms: app.now() });
                    TimeoutAction::Drop
                });
                self.cell_timer = token.ok().map(|t| (ms, t));
            }
        }
        let shown = self.surface.as_ref().is_some_and(|s| s.s.configured) && matches!(self.island.activities.shown(&self.island.state), Some(Activity::Cell));
        cell.set_shown(shown);
    }

    /// Starts the `Tick` timer while the island waits for a deadline.
    fn keep_ticking(&mut self) {
        if self.island.waiting() && self.tick.is_none() {
            let tick = self.handle.insert_source(Timer::from_duration(TICK), |_, (), app: &mut App| {
                if app.island.waiting() {
                    let now_ms = app.now();
                    app.event(AppEvent::Tick { now_ms });
                }
                if app.island.waiting() {
                    TimeoutAction::ToDuration(TICK)
                } else {
                    app.tick = None;
                    TimeoutAction::Drop
                }
            });
            self.tick = tick.ok();
        }
    }

    fn effect(&mut self, fx: Effect) {
        match fx {
            Effect::DismissNotification { id, delay_ms, auto } => {
                // shown on the banner: it stays in the list (the history) unless configured, or it asked to be transient
                let transient = auto && self.ctl.is_transient(id);
                if auto && !transient && !self.island.config.island.dismiss_shown.unwrap_or(false) {
                    return;
                }
                let reason = if transient { Reason::Expired } else { Reason::Dismissed };
                if delay_ms == 0 {
                    self.dismiss(id, reason);
                } else {
                    let _ = self.handle.insert_source(Timer::from_duration(Duration::from_millis(delay_ms)), move |_, (), app: &mut App| {
                        app.dismiss(id, reason);
                        TimeoutAction::Drop
                    });
                }
            }
            Effect::OpenNotification { id } => match (&self.activation, &self.pointer, &self.surface) {
                (Some(activation), Some(p), Some(s)) => {
                    let token = activation.get_activation_token(&self.qh, Token(id));
                    if let Some(app_id) = self.ctl.desktop_entry(id) {
                        token.set_app_id(app_id);
                    }
                    token.set_serial(p.serial, &p.seat);
                    token.set_surface(s.layer.wl_surface());
                    token.commit();
                    self.opening.push(Opening { id, closes: Vec::new() });
                    // a compositor that never answers must not keep the note from opening (and closing)
                    let _ = self.handle.insert_source(Timer::from_duration(TOKEN_WAIT), move |_, (), app: &mut App| {
                        app.opened(id, None);
                        TimeoutAction::Drop
                    });
                }
                _ => self.ctl.open(id, None),
            },
            Effect::MediaToggle => self.ctl.media(MediaOp::PlayPause),
            Effect::MediaPrev => self.ctl.media(MediaOp::Previous),
            Effect::MediaNext => self.ctl.media(MediaOp::Next),
            Effect::WorkspaceUp | Effect::WorkspaceDown => {
                if let Some(action) = self.desk.workspace_step(fx == Effect::WorkspaceUp) {
                    self.ctl.workspace(action);
                }
            }
            // W2
            Effect::OpenControlCenter => self.toggle_center(),
        }
    }

    /// Closes notification `id` in the store, once a click on it has its activation token.
    fn dismiss(&mut self, id: u64, reason: Reason) {
        if let Some(o) = self.opening.iter_mut().find(|o| o.id == id) {
            o.closes.push(reason);
            return;
        }
        if let Some(t) = self.expiry.remove(&id) {
            self.handle.remove(t);
        }
        self.ctl.dismiss(id, reason);
    }

    fn desk_msg(&mut self, m: DeskMsg) {
        match m {
            DeskMsg::Expire { id, after_ms } => {
                if let Some(t) = self.expiry.remove(&id) {
                    self.handle.remove(t);
                }
                let timer = self.handle.insert_source(Timer::from_duration(Duration::from_millis(after_ms)), move |_, (), app: &mut App| {
                    app.expiry.remove(&id);
                    app.dismiss(id, Reason::Expired);
                    TimeoutAction::Drop
                });
                if let Ok(t) = timer {
                    self.expiry.insert(id, t);
                }
            }
            DeskMsg::Control(Control::Dismiss) => {
                if let Some(id) = self.island.state.notes.first().map(|n| n.id) {
                    self.event(AppEvent::NoteClosed { id });
                }
            }
            DeskMsg::Control(Control::Clear) => self.event(AppEvent::ClearNotes),
            DeskMsg::Control(Control::Launcher) => self.toggle_launcher(),
            DeskMsg::Control(Control::Apps) => self.toggle_drawer(),
            DeskMsg::Control(Control::Osd(kind)) => self.osd(kind),
            DeskMsg::TrayMenu(key, items) => self.open_menu(key, items),
            DeskMsg::Activity(m) => self.activity_msg(m),
            DeskMsg::Cell(cell) => {
                let bar = cell.as_ref().map(|c| c.bar(self.island.lang()));
                let was_shown = matches!(self.island.activities.shown(&self.island.state), Some(Activity::Cell));
                if self.island.activities.set_cell(cell) && was_shown {
                    self.activities_changed();
                }
                if self.desk.parts.cell != bar {
                    self.desk.parts.cell = bar;
                    self.draw_bar();
                }
            }
            DeskMsg::Center(m) => self.center_msg(m),
            DeskMsg::Dock(m) => self.dock_msg(m),
            DeskMsg::Launcher(m) => self.launcher_msg(m),
            DeskMsg::Drawer(m) => self.drawer_msg(m),
            DeskMsg::Password { ssid, psk } => self.wifi_password(ssid, psk),
            DeskMsg::Inject(n) => self.ctl.inject_note(n),
            // asked at a scale the dock has left: its reply may land after the one at the current scale
            DeskMsg::DockIcons(px, _) if !self.dock_wants(px) => {}
            part => {
                if let DeskMsg::Notes(notes) = &part {
                    // closed elsewhere (CloseNotification, the cap, replacement): their deadlines go with them
                    for id in stale(self.expiry.keys().copied(), notes) {
                        if let Some(t) = self.expiry.remove(&id) {
                            self.handle.remove(t);
                        }
                    }
                }
                // W1: the volume, brightness, input method and battery triggers see the old and the new value
                self.activity_part(&part);
                let c = self.desk.apply(part);
                if c.island {
                    self.publish();
                }
                if c.bar {
                    self.draw_bar();
                }
                if c.dock {
                    self.update_dock();
                }
                if c.control {
                    self.center_changed();
                }
            }
        }
    }

    /// Do not disturb on or off (the control center's button, the launcher's command): banners stop (critical ones
    /// still drop down), the bar shows the bell.
    fn set_dnd(&mut self, on: bool) {
        self.event(AppEvent::SetDnd(on));
        if self.desk.parts.dnd != on {
            self.desk.parts.dnd = on;
            self.draw_bar();
            self.center_changed();
        }
    }

    /// Carries out a launcher command through its owner.
    fn run_command(&mut self, c: Command) {
        match c {
            Command::UeLogs(start) => self.ctl.ue_logs(start),
            Command::UeDashboard => self.ctl.open_url(&format!("{}/", self.island.config.ue.url.trim_end_matches('/'))),
            Command::Lock => self.ctl.lock(),
            Command::Overview => self.ctl.overview(),
            Command::ToggleDnd => self.set_dnd(!self.island.state.dnd),
            Command::Profile(p) => self.ctl.set_profile(p),
        }
    }

    /// Hands the island the desk's snapshot when it changed. A clicked note waiting for its token is gone already
    /// for the island: back in a snapshot it would come again as news.
    fn publish(&mut self) {
        let mut snapshot = self.desk.snapshot();
        snapshot.notes.retain(|n| !self.opening.iter().any(|o| o.id == n.id));
        if snapshot != self.last {
            self.last = snapshot.clone();
            let now_ms = self.now();
            self.event(AppEvent::SnapshotUpdated { snapshot, now_ms });
        }
    }

    /// Puts the surfaces on the configured output, else where they are, else on the first one; never on `gone`.
    fn place(&mut self, gone: Option<&wl_output::WlOutput>) {
        let name = |o: &wl_output::WlOutput| self.outputs.info(o).and_then(|i| i.name);
        let all: Vec<_> = self.outputs.outputs().filter(|o| Some(o) != gone).collect();
        let configured = self.island.config.island.output.as_deref().and_then(|want| all.iter().find(|o| name(o).as_deref() == Some(want)));
        let here = self.output.as_ref().filter(|o| all.contains(o));
        let Some(output) = configured.or(here).or(all.first()).cloned() else {
            self.close();
            return;
        };
        if self.output.as_ref() == Some(&output) {
            return;
        }
        self.close();
        let info = self.outputs.info(&output);
        // until the compositor says better: the output's integer scale
        let scale120 = 120 * info.as_ref().map_or(1, |i| i.scale_factor.max(1)) as u32;
        // R1: niri stacks the layer surface made last on top of its layer, so the island comes after the bar (and
        // every time the bar is made again, the island is too)
        if self.island.config.bar.enabled {
            self.open_bar(&output, scale120);
        }
        if self.island.config.dock.enabled {
            self.open_dock(&output, scale120);
        }
        self.open_island(&output, scale120);
        self.output = Some(output);
        self.desk.output = info.and_then(|i| i.name);
        self.publish();
    }

    /// The island's layer surface on `output`. Over the bar it ignores the bar's exclusive zone and hangs from the
    /// output's top edge.
    fn open_island(&mut self, output: &wl_output::WlOutput, scale120: Scale120) {
        let over_bar = self.island.config.bar.enabled;
        let top = self.island.config.island.top;
        self.island.set_scale(self.draw_scale(scale120));
        let map = Map::new(self.island.size(), scale120);
        let qh = &self.qh;
        let layer = self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Top, Some("rusty-island"), Some(output));
        layer.set_anchor(Anchor::TOP);
        layer.set_exclusive_zone(if over_bar { -1 } else { 0 });
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_margin(if over_bar { top.max(0) } else { top }, 0, 0, 0);
        let mut s = Surface::new(layer.wl_surface(), self.fractional.as_ref(), scale120, qh);
        s.fit(map);
        layer.set_size(map.logical.0, map.logical.1);
        layer.commit();
        self.surface = Some(IslandSurface { layer, s });
    }

    /// Takes the surfaces down (their output went away), the popup first: it is the bar's or the dock's.
    fn close(&mut self) {
        self.close_popup();
        self.menu_ask = None;
        self.close_center();
        self.close_launcher();
        self.close_drawer();
        self.close_prompt();
        self.surface = None;
        self.sync_cell_view();
        self.dock = None;
        self.bar = None;
        self.output = None;
        self.island.set_pointer(None);
        if self.hovered {
            self.hovered = false;
            self.event(AppEvent::HoverChanged(false));
        }
    }

    /// Which of the surfaces `pick` takes.
    fn find(&self, pick: impl Fn(&Surface) -> bool) -> Option<On> {
        if self.surface.as_ref().is_some_and(|l| pick(&l.s)) {
            Some(On::Island)
        } else if self.bar.as_ref().is_some_and(|b| pick(&b.s)) {
            Some(On::Bar)
        } else if self.dock.as_ref().is_some_and(|d| pick(&d.s)) {
            Some(On::Dock)
        } else if self.popup.as_ref().is_some_and(|m| pick(&m.s)) {
            Some(On::Popup)
        } else if self.center.find(&pick) {
            Some(On::Control)
        } else if self.launcher.find(&pick) {
            Some(On::Launcher)
        } else if self.drawer.find(&pick) {
            Some(On::Drawer)
        } else if self.prompt.find(&pick) {
            Some(On::Prompt)
        } else {
            None
        }
    }

    /// The compositor's scale for surface `on` changed.
    fn rescale_on(&mut self, on: On, scale120: Scale120) {
        match on {
            On::Island => self.rescale(scale120),
            On::Bar => self.rescale_bar(scale120),
            On::Dock => self.rescale_dock(scale120),
            On::Popup => self.rescale_popup(scale120),
            On::Control => self.rescale_center(scale120),
            On::Launcher => self.rescale_launcher(scale120),
            On::Drawer => self.rescale_drawer(scale120),
            On::Prompt => self.rescale_prompt(scale120),
        }
    }

    /// The compositor's scale for the island changed.
    fn rescale(&mut self, scale120: Scale120) {
        let Some(l) = self.surface.as_mut().filter(|l| l.s.scale120 != scale120) else { return };
        l.s.scale120 = scale120;
        let configured = l.s.configured;
        self.island.set_scale(self.draw_scale(scale120));
        if configured {
            self.draw(16.0);
        }
    }

    /// Something changed: draw now, unless a frame callback is coming anyway.
    fn animate(&mut self) {
        if self.surface.as_ref().is_some_and(|l| l.s.configured && !l.s.frame_pending) {
            self.draw(16.0);
        }
    }

    fn draw(&mut self, dt_ms: f32) {
        let moving = self.island.frame(dt_ms);
        self.present(moving);
    }

    /// Copies the frame into a buffer at the surface's scale and commits it, with the pill as the input region.
    /// `moving`: ask for the next frame.
    fn present(&mut self, moving: bool) {
        let Some(l) = self.surface.as_mut().filter(|l| l.s.configured) else { return };
        let (cw, ch) = self.island.size();
        let map = Map::new((cw, ch), l.s.scale120);
        if l.s.fit(map) {
            l.layer.set_size(map.logical.0, map.logical.1);
        }
        l.s.set_input(&self.compositor, self.island.pill_rect().map(|r| map.region(r)));
        l.s.present(&mut self.pool, &self.qh, self.island.pixels(), cw as usize, moving);
    }

    /// The pointer is at `p` (buffer px) on the surface, or left it.
    fn motion(&mut self, p: Option<(f32, f32)>) {
        let on = p.is_some_and(|(x, y)| self.island.hit(x, y));
        if self.island.set_pointer(p) {
            self.animate(); // a card lit up or went dark
        }
        if on != self.hovered {
            self.hovered = on;
            self.event(AppEvent::HoverChanged(on));
        }
    }

    /// A clicked notification's token came, or the wait for it ended: open it (the store still has it), then close
    /// it as the reducer asked. Only the first of the two counts.
    fn opened(&mut self, id: u64, token: Option<String>) {
        let Some(i) = self.opening.iter().position(|o| o.id == id) else { return };
        let closes = self.opening.remove(i).closes;
        self.ctl.open(id, token);
        for reason in closes {
            self.dismiss(id, reason);
        }
    }
}

/// The wheel's travel, turned into workspace steps: 120 per notch of a high-resolution wheel, [`SMOOTH_STEP`] px
/// of touchpad travel (forgotten when the fingers lift).
#[derive(Debug, Default)]
struct Wheel {
    v120: i32,
    px: f64,
}

impl Wheel {
    /// Steps for one pointer frame's vertical axis: negative is up.
    fn steps(&mut self, a: &AxisScroll) -> i32 {
        let n = if a.value120 != 0 {
            self.v120 += a.value120;
            let n = self.v120 / 120;
            self.v120 -= n * 120;
            n
        } else if a.discrete != 0 {
            a.discrete
        } else {
            self.px += a.absolute;
            let n = (self.px / SMOOTH_STEP).trunc();
            self.px -= n * SMOOTH_STEP;
            n as i32
        };
        if a.stop {
            self.px = 0.0;
        }
        n
    }
}

/// The ids among `timers` that `notes` no longer has.
fn stale(timers: impl Iterator<Item = u64>, notes: &[Note]) -> Vec<u64> {
    timers.filter(|id| !notes.iter().any(|n| n.id == *id)).collect()
}

/// The user data of the protocol objects sctk has no helpers for: fractional scale, the viewporter, activation.
struct Own;

/// An activation token asked for on a click on notification `.0`.
struct Token(u64);

impl Dispatch2<XdgActivationV1, App> for Own {
    fn event(&self, _: &mut App, _: &XdgActivationV1, _: <XdgActivationV1 as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl Dispatch2<XdgActivationTokenV1, App> for Token {
    fn event(&self, app: &mut App, proxy: &XdgActivationTokenV1, e: xdg_activation_token_v1::Event, _: &Connection, _: &QueueHandle<App>) {
        if let xdg_activation_token_v1::Event::Done { token } = e {
            proxy.destroy();
            app.opened(self.0, Some(token));
        }
    }
}

impl Dispatch2<WpFractionalScaleV1, App> for Own {
    fn event(&self, app: &mut App, proxy: &WpFractionalScaleV1, e: wp_fractional_scale_v1::Event, _: &Connection, _: &QueueHandle<App>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = e
            && let Some(on) = app.find(|s| s.scaled_by(proxy))
        {
            app.rescale_on(on, scale);
        }
    }
}

impl Dispatch2<WpFractionalScaleManagerV1, App> for Own {
    fn event(&self, _: &mut App, _: &WpFractionalScaleManagerV1, _: <WpFractionalScaleManagerV1 as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl Dispatch2<WpViewporter, App> for Own {
    fn event(&self, _: &mut App, _: &WpViewporter, _: <WpViewporter as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl Dispatch2<WpViewport, App> for Own {
    fn event(&self, _: &mut App, _: &WpViewport, _: <WpViewport as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl Dispatch2<XdgPositioner, App> for Own {
    fn event(&self, _: &mut App, _: &XdgPositioner, _: <XdgPositioner as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, factor: i32) {
        if let Some(on) = self.find(|s| s.integer() && s.is(surface)) {
            self.rescale_on(on, 120 * factor.max(1) as u32);
        }
    }

    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, time: u32) {
        // W3: the dock's magnification moves on its own frame callbacks (V13)
        if self.dock.as_ref().is_some_and(|d| d.s.is(surface)) {
            self.dock_frame(time);
            return;
        }
        if self.drawer.find(&|s| s.is(surface)) {
            self.drawer_frame();
            return;
        }
        let Some(l) = self.surface.as_mut().filter(|l| l.s.is(surface)) else { return };
        let dt = l.s.last_time.map_or(16.0, |t| time.wrapping_sub(t) as f32).min(50.0);
        l.s.last_time = Some(time);
        self.draw(dt);
    }

    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &wl_output::WlOutput) {}

    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.place(None);
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.place(None);
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.place(Some(&output));
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        match self.find(|s| s.is(layer.wl_surface())) {
            // the passing ones just close
            Some(On::Control) => self.close_center(),
            Some(On::Launcher) => self.close_launcher(),
            Some(On::Drawer) => self.close_drawer(),
            Some(On::Prompt) => self.close_prompt(),
            Some(On::Popup) | None => {}
            // R1: any of the others made again means all of them, in order
            Some(On::Island | On::Bar | On::Dock) => {
                if let Some(output) = self.output.clone() {
                    self.close();
                    self.place(Some(&output));
                }
            }
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, config: LayerSurfaceConfigure, _: u32) {
        match self.find(|s| s.is(layer.wl_surface())) {
            Some(On::Island) => {
                if let Some(l) = self.surface.as_mut().filter(|l| !l.s.configured) {
                    l.s.configured = true;
                    self.sync_cell_view();
                    self.draw(16.0);
                }
            }
            Some(On::Bar) => self.bar_configured(config.new_size.0),
            Some(On::Dock) => self.dock_configured(),
            Some(On::Control) => self.center_configured(layer, config),
            Some(On::Launcher) => self.launcher_configured(layer, config),
            Some(On::Drawer) => self.drawer_configured(config),
            Some(On::Prompt) => self.prompt_configured(layer, config),
            Some(On::Popup) | None => {}
        }
    }
}

impl PopupHandler for App {
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup, _: PopupConfigure) {
        if let Some(m) = self.popup.as_mut().filter(|m| m.is(popup)) {
            m.s.configured = true;
            self.draw_popup();
        }
    }

    fn done(&mut self, conn: &Connection, qh: &QueueHandle<Self>, popup: &Popup) {
        if self.popup.as_ref().is_some_and(|m| m.is(popup)) {
            if self.drawer_popup_surface().is_some() {
                self.drawer.menu_dismissed(conn, qh);
            }
            self.close_popup();
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard {
            self.keyboard_seat(qh, &seat);
        }
        if capability == Capability::Pointer
            && self.pointer.is_none()
            && let Ok(wl) = self.seats.get_pointer(qh, &seat)
        {
            let shape = self.cursor_shape.as_ref().map(|m| m.get_shape_device(&wl, qh));
            self.pointer = Some(Pointer { wl, seat, shape, serial: 0 });
        }
    }

    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard {
            self.keyboard_gone(&seat);
        }
        if capability == Capability::Pointer
            && let Some(p) = self.pointer.take_if(|p| p.seat == seat)
        {
            if let Some(shape) = p.shape {
                shape.destroy();
            }
            p.wl.release();
            self.motion(None);
            self.dock_unhover();
            self.drawer_unhover();
            self.popup_unhover();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        for e in events {
            let Some(on) = self.find(|s| s.is(&e.surface)) else { continue };
            match e.kind {
                PointerEventKind::Enter { serial } => {
                    // the cursor the last window left is not ours to keep (an I-beam, a resize arrow)
                    if let Some(shape) = self.pointer.as_ref().and_then(|p| p.shape.as_ref()) {
                        shape.set_shape(serial, Shape::Default);
                    }
                }
                PointerEventKind::Press { .. } if on != On::Popup => {
                    // R2: a click anywhere else on ours closes the open popup, and does only that; a menu still on its
                    // way is not wanted any more either
                    self.menu_ask = None;
                    if self.popup.is_some() {
                        self.close_popup();
                        continue;
                    }
                    if on == On::Drawer && self.drawer.consume_menu_press() {
                        continue;
                    }
                }
                _ => {}
            }
            match on {
                On::Island => self.island_pointer(e),
                On::Bar => self.bar_pointer(e),
                On::Dock => self.dock_pointer(e),
                On::Popup => self.popup_pointer(e),
                On::Control => self.center_pointer(e),
                On::Launcher => self.launcher_pointer(e),
                On::Drawer => self.drawer_pointer(e),
                On::Prompt => self.prompt_pointer(e),
            }
        }
    }
}

impl App {
    /// A pointer event on the island.
    fn island_pointer(&mut self, e: &PointerEvent) {
        let Some(l) = self.surface.as_ref() else { return };
        let (x, y) = l.s.map.to_buffer(e.position.0, e.position.1);
        match e.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => self.motion(Some((x, y))),
            PointerEventKind::Leave { .. } => self.motion(None),
            PointerEventKind::Press { button: BTN_LEFT, serial, .. } => {
                if let Some(p) = &mut self.pointer {
                    p.serial = serial;
                }
                let e = self.island.click(x, y, self.now());
                self.event(e);
            }
            PointerEventKind::Axis { vertical, .. } => {
                let n = self.wheel.steps(&vertical);
                for _ in 0..n.unsigned_abs() {
                    let e = self.island.wheel(x, y, n < 0, self.now());
                    self.event(e);
                }
            }
            // W2: the right button opens the control center
            PointerEventKind::Press { button: BTN_RIGHT, .. } => self.island_secondary(),
            PointerEventKind::Press { .. } | PointerEventKind::Release { .. } => {}
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(App);
delegate_dispatch2!(App);

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(value120: i32, absolute: f64, stop: bool) -> AxisScroll {
        AxisScroll { absolute, value120, stop, ..AxisScroll::default() }
    }

    #[test]
    fn deadlines_of_notes_closed_elsewhere_are_dropped() {
        let note = |id| Note { id, app: "a".into(), title: "t".into(), ..Note::default() };
        let mut gone = stale([1, 2, 3, 4].into_iter(), &[note(2), note(4), note(9)]);
        gone.sort_unstable();
        assert_eq!(gone, [1, 3]);
        assert!(stale([5].into_iter(), &[note(5)]).is_empty());
    }

    #[test]
    fn high_resolution_wheels_step_once_per_notch() {
        let mut w = Wheel::default();
        assert_eq!(w.steps(&axis(60, 7.5, false)), 0);
        assert_eq!(w.steps(&axis(60, 7.5, false)), 1);
        assert_eq!(w.steps(&axis(-120, -15.0, false)), -1);
        assert_eq!(w.steps(&axis(-30, -3.75, false)), 0);
        assert_eq!(w.steps(&axis(30, 3.75, false)), 0, "back and forth cancels");
        assert_eq!(w.steps(&axis(360, 45.0, false)), 3);
    }

    #[test]
    fn touchpads_step_by_distance_and_forget_it_when_the_fingers_lift() {
        let mut w = Wheel::default();
        assert_eq!(w.steps(&axis(0, 25.0, false)), 0);
        assert_eq!(w.steps(&axis(0, 25.0, false)), 1);
        assert_eq!(w.steps(&axis(0, 20.0, true)), 0, "10 + 20 is not a step");
        assert_eq!(w.steps(&axis(0, 30.0, false)), 0, "the lift dropped the rest");
        assert_eq!(w.steps(&axis(0, -110.0, false)), -2, "30 back and 80 up");
    }
}
