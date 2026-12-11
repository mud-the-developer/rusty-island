//! The Linux backend (niri and other wlroots-style compositors): one layer-shell surface at the top centre of an
//! output, frames drawn only while the pill moves, and reader threads for niri, notifications and MPRIS (`desk`).

pub mod audio;
pub mod cli;
pub mod clock;
pub mod desk;
pub mod desktop;
pub mod fonts;
pub mod icons;
pub mod ime;
pub mod mpris;
pub mod net;
pub mod niri;
pub mod notes;
pub mod notify;
pub mod power;
pub mod scale;
pub mod svgicon;
pub mod tray;
pub mod ue;

use self::{
    desk::{Control, Desk, DeskCtl, DeskMsg, MediaOp, Reason, StartError},
    scale::{Map, Scale120},
};
use crate::Island;
use island_core::{
    Note, Snapshot,
    island::{AppEvent, Effect},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_dispatch2, delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle, RegistrationToken, channel,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{AxisScroll, BTN_LEFT, PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm, wl_surface::WlSurface},
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::XdgActivationV1,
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

    // an empty desk first: whatever the readers find from now on is news, the notification that started us too
    let desk = Desk::default();
    let last = desk.snapshot();
    island.event(AppEvent::SnapshotUpdated { snapshot: last.clone(), now_ms: 0 });
    let (tx, rx) = channel::channel();
    // E: also start the bar's readers (with `[bar] enabled`); their parts land in `desk` and `apply` says so
    let ctl = match DeskCtl::start(tx, &island.config) {
        Ok(ctl) => ctl,
        Err(StartError::NameTaken { owner }) => {
            eprintln!("rusty-island: the bus name is taken ({owner}); stop the other notification server (mako?) or island first");
            return Ok(3);
        }
        Err(StartError::Bus(e)) => return Err(format!("the session bus: {e}")),
    };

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
        compositor,
        layer_shell,
        shm,
        pool,
        fractional,
        surface: None,
        pointer: None,
        hovered: false,
        wheel: Wheel::default(),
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

/// The main thread's state: the island, the desk it shows, and the one layer surface.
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
    pool: SlotPool,
    fractional: Option<(WpFractionalScaleManagerV1, WpViewporter)>,
    cursor_shape: Option<CursorShapeManager>,
    activation: Option<XdgActivationV1>,
    surface: Option<Surface>,
    pointer: Option<Pointer>,
    /// Whether the pointer is on the pill.
    hovered: bool,
    wheel: Wheel,
    tick: Option<RegistrationToken>,
    /// Notifications' expiry timers, by id.
    expiry: HashMap<u64, RegistrationToken>,
    /// Clicked notifications waiting for their activation token; their closing waits too, so the app hears
    /// `ActivationToken` and `ActionInvoked` before `NotificationClosed`.
    opening: Vec<Opening>,
}

/// The island's layer surface on one output.
struct Surface {
    layer: LayerSurface,
    output: wl_output::WlOutput,
    fractional: Option<(WpFractionalScaleV1, WpViewport)>,
    /// The compositor's scale for this surface; 120 × the buffer scale without fractional scaling.
    scale120: Scale120,
    /// The surface and buffer sizes last committed (zero before the first).
    map: Map,
    /// The frame's buffers: one the compositor may still read, one to draw into while the pill moves.
    buffers: Vec<Buffer>,
    /// The input region last set, in logical px (the outer None: never set).
    region: Option<Option<(i32, i32, i32, i32)>>,
    configured: bool,
    /// A frame callback is on its way: the next frame draws then.
    frame_pending: bool,
    /// The last frame callback's time (ms), while the pill moves.
    last_time: Option<u32>,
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

    /// The scale the island draws at: the compositor's, times the config's own.
    fn draw_scale(&self, scale120: Scale120) -> f32 {
        scale120 as f32 / 120.0 * self.island.config.island.scale.unwrap_or(1.0).clamp(0.5, 3.0)
    }

    fn event(&mut self, e: AppEvent) {
        for fx in self.island.event(e) {
            self.effect(fx);
        }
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
        self.animate();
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
            // the control center (palette) arrives in milestone 2
            Effect::OpenControlCenter => {}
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
            part => {
                if let DeskMsg::Notes(notes) = &part {
                    // closed elsewhere (CloseNotification, the cap, replacement): their deadlines go with them
                    for id in stale(self.expiry.keys().copied(), notes) {
                        if let Some(t) = self.expiry.remove(&id) {
                            self.handle.remove(t);
                        }
                    }
                }
                // E: redraw the bar / dock on `.bar` / `.dock`; take `TrayMenu` above for the popup
                if self.desk.apply(part).island {
                    self.publish();
                }
            }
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

    /// Puts the surface on the configured output, else where it is, else on the first one; never on `gone`.
    fn place(&mut self, gone: Option<&wl_output::WlOutput>) {
        let name = |o: &wl_output::WlOutput| self.outputs.info(o).and_then(|i| i.name);
        let all: Vec<_> = self.outputs.outputs().filter(|o| Some(o) != gone).collect();
        let configured = self.island.config.island.output.as_deref().and_then(|want| all.iter().find(|o| name(o).as_deref() == Some(want)));
        let here = self.surface.as_ref().map(|s| &s.output).filter(|o| all.contains(o));
        let Some(output) = configured.or(here).or(all.first()).cloned() else {
            self.close();
            return;
        };
        if self.surface.as_ref().is_some_and(|s| s.output == output) {
            return;
        }
        self.close();
        let info = self.outputs.info(&output);
        let qh = &self.qh;
        let layer = self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Top, Some("rusty-island"), Some(&output));
        layer.set_anchor(Anchor::TOP);
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_margin(self.island.config.island.top, 0, 0, 0);
        let fractional =
            self.fractional.as_ref().map(|(f, v)| (f.get_fractional_scale(layer.wl_surface(), qh, Own), v.get_viewport(layer.wl_surface(), qh, Own)));
        // until the compositor says better: the output's integer scale
        let scale120 = 120 * info.as_ref().map_or(1, |i| i.scale_factor.max(1)) as u32;
        self.island.set_scale(self.draw_scale(scale120));
        let map = Map::new(self.island.size(), scale120);
        layer.set_size(map.logical.0, map.logical.1);
        match &fractional {
            Some((_, viewport)) => viewport.set_destination(map.logical.0 as i32, map.logical.1 as i32),
            None => layer.wl_surface().set_buffer_scale((scale120 / 120) as i32),
        }
        layer.commit();
        self.surface = Some(Surface {
            layer,
            output,
            fractional,
            scale120,
            map,
            buffers: Vec::new(),
            region: None,
            configured: false,
            frame_pending: false,
            last_time: None,
        });
        self.desk.output = info.and_then(|i| i.name);
        self.publish();
    }

    /// Takes the surface down (its output went away).
    fn close(&mut self) {
        if let Some(s) = self.surface.take()
            && let Some((fractional, viewport)) = s.fractional
        {
            fractional.destroy();
            viewport.destroy();
        }
        self.island.set_pointer(None);
        if self.hovered {
            self.hovered = false;
            self.event(AppEvent::HoverChanged(false));
        }
    }

    /// The compositor's scale for the surface changed.
    fn rescale(&mut self, scale120: Scale120) {
        let Some(s) = self.surface.as_mut().filter(|s| s.scale120 != scale120) else { return };
        s.scale120 = scale120;
        let configured = s.configured;
        self.island.set_scale(self.draw_scale(scale120));
        if configured {
            self.draw(16.0);
        }
    }

    /// Something changed: draw now, unless a frame callback is coming anyway.
    fn animate(&mut self) {
        if self.surface.as_ref().is_some_and(|s| s.configured && !s.frame_pending) {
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
        let Some(s) = self.surface.as_mut().filter(|s| s.configured) else { return };
        let (cw, ch) = self.island.size();
        let map = Map::new((cw, ch), s.scale120);
        let wl = s.layer.wl_surface();
        if map != s.map {
            if map.logical != s.map.logical {
                s.layer.set_size(map.logical.0, map.logical.1);
            }
            match &s.fractional {
                Some((_, viewport)) => viewport.set_destination(map.logical.0 as i32, map.logical.1 as i32),
                None => wl.set_buffer_scale((s.scale120 / 120) as i32),
            }
            s.map = map;
        }
        let (bw, bh) = (map.buffer.0 as i32, map.buffer.1 as i32);
        s.buffers.retain(|b| b.stride() == bw * 4 && b.height() == bh);
        let free = s.buffers.iter().position(|b| b.canvas(&mut self.pool).is_some());
        let buffer = match free {
            Some(i) => &s.buffers[i],
            None => match self.pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888) {
                Ok((b, _)) => {
                    if s.buffers.len() >= 2 {
                        s.buffers.remove(0); // held by the compositor for long: it goes once released
                    }
                    s.buffers.push(b);
                    &s.buffers[s.buffers.len() - 1]
                }
                Err(e) => {
                    eprintln!("rusty-island: no buffer for a frame: {e}");
                    return;
                }
            },
        };
        let Some(canvas) = buffer.canvas(&mut self.pool) else { return };
        scale::blit(canvas, bw as usize, self.island.pixels(), cw as usize);
        let region = self.island.pill_rect().map(|r| map.region(r));
        if s.region != Some(region)
            && let Ok(r) = Region::new(&self.compositor)
        {
            if let Some((x, y, w, h)) = region {
                r.add(x, y, w, h);
            }
            wl.set_input_region(Some(r.wl_region()));
            s.region = Some(region);
        }
        wl.damage_buffer(0, 0, bw, bh);
        if moving {
            wl.frame(&self.qh, FrameCallbackData(wl.clone()));
        } else {
            s.last_time = None;
        }
        s.frame_pending = moving;
        if buffer.attach_to(wl).is_ok() {
            s.layer.commit();
        }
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
            && app.surface.as_ref().and_then(|s| s.fractional.as_ref()).is_some_and(|(f, _)| f == proxy)
        {
            app.rescale(scale);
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

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, factor: i32) {
        if self.surface.as_ref().is_some_and(|s| s.fractional.is_none() && s.layer.wl_surface() == surface) {
            self.rescale(120 * factor.max(1) as u32);
        }
    }

    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, time: u32) {
        let Some(s) = self.surface.as_mut().filter(|s| s.layer.wl_surface() == surface) else { return };
        let dt = s.last_time.map_or(16.0, |t| time.wrapping_sub(t) as f32).min(50.0);
        s.last_time = Some(time);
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
        if let Some(output) = self.surface.as_ref().filter(|s| s.layer.wl_surface() == layer.wl_surface()).map(|s| s.output.clone()) {
            self.close();
            self.place(Some(&output));
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, _: LayerSurfaceConfigure, _: u32) {
        if let Some(s) = self.surface.as_mut().filter(|s| !s.configured && s.layer.wl_surface() == layer.wl_surface()) {
            s.configured = true;
            self.draw(16.0);
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if capability == Capability::Pointer
            && self.pointer.is_none()
            && let Ok(wl) = self.seats.get_pointer(qh, &seat)
        {
            let shape = self.cursor_shape.as_ref().map(|m| m.get_shape_device(&wl, qh));
            self.pointer = Some(Pointer { wl, seat, shape, serial: 0 });
        }
    }

    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if capability == Capability::Pointer
            && let Some(p) = self.pointer.take_if(|p| p.seat == seat)
        {
            if let Some(shape) = p.shape {
                shape.destroy();
            }
            p.wl.release();
            self.motion(None);
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        for e in events {
            let Some(s) = self.surface.as_ref().filter(|s| s.layer.wl_surface() == &e.surface) else { continue };
            let (x, y) = s.map.to_buffer(e.position.0, e.position.1);
            match e.kind {
                PointerEventKind::Enter { serial } => {
                    // the cursor the last window left is not ours to keep (an I-beam, a resize arrow)
                    if let Some(shape) = self.pointer.as_ref().and_then(|p| p.shape.as_ref()) {
                        shape.set_shape(serial, Shape::Default);
                    }
                    self.motion(Some((x, y)));
                }
                PointerEventKind::Leave { .. } => self.motion(None),
                PointerEventKind::Motion { .. } => self.motion(Some((x, y))),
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
                // the right button waits for the control center (milestone 2)
                PointerEventKind::Press { .. } | PointerEventKind::Release { .. } => {}
            }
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
        let note = |id| Note { id, app: "a".into(), title: "t".into(), body: String::new(), at: 0, icon: None };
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
