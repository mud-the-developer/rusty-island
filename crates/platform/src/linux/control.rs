//! The control center (milestone 4, W2 owns this file): a layer surface under the bar's right end with Wi-Fi,
//! Bluetooth, the brightness and volume sliders, power profiles, do not disturb and lock, plus a transparent
//! full-output backdrop (a 1 × 1 buffer scaled by the viewporter) whose click closes it (V8). Both are
//! `KeyboardInteractivity::None`; sliders are pointer-driven and throttled to 20 Hz (last value wins). Its buffer
//! pool is its own and dropped on close (V15).
//!
//! While it is open, the Wi-Fi, Bluetooth and power-profile readers (`wifi.rs`, `bt.rs`, `profiles.rs`) follow their
//! daemons' signals on a system-bus connection of the panel's own; closing the panel closes that connection, which
//! ends them. Nothing of it runs while it is closed. Each open has its own number (`epoch`): a late message of an
//! earlier open is dropped.
//!
//! Frozen hooks (called from `mod.rs`, `panels.rs`): [`Center::find`], [`App::toggle_center`], [`App::close_center`],
//! [`App::rescale_center`], [`App::center_configured`], [`App::center_pointer`], [`App::center_msg`],
//! [`App::center_changed`], [`App::wifi_password`], [`App::island_secondary`].

use super::{
    App, Wheel,
    desk::{DeskMsg, InjectNote, VolumeOp},
    panels::{pixmap, scale_of},
    prompt::Secret,
    scale::{Map, Scale120},
    surface::Surface,
};
use island_core::{
    Urgency,
    control::{Bluetooth, ControlAction, ControlHit, ControlState, Join, Link, Network, Profile, Radio, Section, Slider, Wifi},
    island::AppEvent,
};
use island_draw::{ControlDrawn, ControlLayout, Pixmap, control_size, draw_control};
use smithay_client_toolkit::{
    reexports::calloop::{
        RegistrationToken,
        channel::Sender,
        timer::{TimeoutAction, Timer},
    },
    seat::pointer::{BTN_LEFT, PointerEvent, PointerEventKind},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceConfigure},
    },
    shm::slot::SlotPool,
};
use std::{collections::HashMap, time::Duration};
use zbus::{
    blocking::Connection,
    zvariant::{OwnedValue, Value},
};

/// Logical px between the bar (or the output's top edge) and the panel, and between the panel and the right edge.
const MARGIN_TOP: i32 = 6;
const MARGIN_RIGHT: i32 = 8;
/// The system bus calls' timeout on the panel's connection (as the desk's).
const BUS_TIMEOUT: Duration = Duration::from_secs(3);

/// W2's readers' messages ([`super::desk::DeskMsg::Center`]).
#[derive(Debug, Clone)]
pub enum CenterMsg {
    /// The system-bus connection of open `.0`: closing it ends that open's readers.
    Bus(u64, Connection),
    /// The Wi-Fi device and its networks, for open `.0`.
    Wifi(u64, Wifi),
    /// The adapter and its paired devices, for open `.0`.
    Bt(u64, Bluetooth),
    /// The offered power profiles (none: no daemon) and the active one, for open `.0`.
    Profiles(u64, Vec<Profile>, Option<Profile>),
    /// A join of network `ssid` ended (`error`: why it failed).
    Joined { ssid: String, error: Option<String> },
    /// A Bluetooth Connect (or Disconnect) of the device at `path` ended.
    Device { path: String, connect: bool, error: Option<String> },
    /// Something went wrong that the user should hear about.
    Note(Note),
}

/// A failure note of the panel's own (an island notification, transient).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub slot: &'static str,
    pub app: &'static str,
    pub title: String,
    pub body: String,
}

/// The control center; closed while `open` is None. What outlives an open: the section shown last, and the joins
/// and Bluetooth operations under way.
#[derive(Default)]
pub(super) struct Center {
    open: Option<Open>,
    /// The number of the last open.
    epoch: u64,
    section: Option<Section>,
    /// The network whose password the prompt asks for, with the Wi-Fi device.
    asking: Option<(Network, String)>,
    /// The network being joined (connecting) or whose join failed, by SSID.
    joining: Option<(String, Link)>,
    /// Bluetooth devices being connected or disconnected, or whose connect failed, by path.
    devices: HashMap<String, Link>,
}

/// The open panel.
struct Open {
    epoch: u64,
    panel: LayerSurface,
    s: Surface,
    /// The full-output click catcher (None without the viewporter).
    backdrop: Option<(LayerSurface, Surface)>,
    pool: SlotPool,
    pm: Option<Pixmap>,
    drawn: ControlDrawn,
    state: ControlState,
    /// The readers' views, before the panel's own operations are shown over them.
    wifi: Wifi,
    bt: Bluetooth,
    /// The readers' connection, once it came.
    bus: Option<Connection>,
    /// The slider throttle's timer.
    timer: Option<RegistrationToken>,
    /// The slider the pointer holds.
    dragging: Option<Slider>,
    wheel: Wheel,
}

impl Center {
    /// Whether one of its surfaces (the panel, the backdrop) is the one `pick` takes.
    pub(super) fn find(&self, pick: &dyn Fn(&Surface) -> bool) -> bool {
        self.open.as_ref().is_some_and(|o| pick(&o.s) || o.backdrop.as_ref().is_some_and(|b| pick(&b.1)))
    }
}

impl App {
    /// Opens the control center, or closes it when open (the bar's glyph or bell, `Effect::OpenControlCenter`).
    pub(super) fn toggle_center(&mut self) {
        if self.center.open.is_some() {
            self.close_center();
        } else {
            self.open_center();
        }
    }

    /// Makes the backdrop and the panel on the island's output (the panel last: niri stacks it on top) and starts
    /// the readers.
    fn open_center(&mut self) {
        let Some(output) = self.output.clone() else { return };
        let scale120 = self.bar.as_ref().map(|b| b.s.scale120).or(self.surface.as_ref().map(|l| l.s.scale120)).unwrap_or(120);
        let pool = match SlotPool::new(64 * 1024, &self.shm) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("rusty-island: the control center's buffers: {e}");
                return;
            }
        };
        let qh = &self.qh;
        // a 1 × 1 buffer stretched over the output needs the viewporter; without it only the glyph closes the panel
        let backdrop = self.fractional.is_some().then(|| {
            let layer =
                self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Top, Some("rusty-island-center-backdrop"), Some(&output));
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_size(0, 0);
            let s = Surface::new(layer.wl_surface(), self.fractional.as_ref(), scale120, qh);
            layer.commit();
            (layer, s)
        });
        let state = ControlState::open(self.island.state.dnd, self.desk.brightness, self.desk.parts.volume, self.center.section);
        let layout = ControlLayout { scale: scale_of(scale120), lang: self.island.lang() };
        let map = Map::new(control_size(self.island.fonts_mut(), &state, &layout), scale120);
        let qh = &self.qh;
        let panel = self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Top, Some("rusty-island-center"), Some(&output));
        panel.set_anchor(Anchor::TOP | Anchor::RIGHT);
        panel.set_margin(MARGIN_TOP, MARGIN_RIGHT, 0, 0);
        panel.set_exclusive_zone(0);
        panel.set_keyboard_interactivity(KeyboardInteractivity::None);
        let mut s = Surface::new(panel.wl_surface(), self.fractional.as_ref(), scale120, qh);
        s.fit(map);
        panel.set_size(map.logical.0, map.logical.1);
        panel.commit();
        self.center.epoch += 1;
        let epoch = self.center.epoch;
        // what failed last time is forgotten; what is under way still shows
        self.center.joining.take_if(|j| j.1 == Link::Failed);
        self.center.devices.retain(|_, l| *l != Link::Failed);
        start_readers(epoch, self.ctl.sender());
        self.center.open = Some(Open {
            epoch,
            panel,
            s,
            backdrop,
            pool,
            pm: None,
            drawn: ControlDrawn::default(),
            state,
            wifi: Wifi::default(),
            bt: Bluetooth::default(),
            bus: None,
            timer: None,
            dragging: None,
            wheel: Wheel::default(),
        });
        self.desk.parts.center_open = true;
        self.draw_bar();
    }

    /// Closes the control center, if open (its output went away, the compositor closed a surface, an action).
    pub(super) fn close_center(&mut self) {
        let Some(mut o) = self.center.open.take() else { return };
        if let Some(t) = o.timer.take() {
            self.handle.remove(t);
        }
        // the slider's last value still goes out
        if let Some(d) = o.state.drag.as_ref().filter(|d| d.pending) {
            self.slider_write(d.slider, d.value);
        }
        if let Some(bus) = o.bus.take() {
            close_bus(bus);
        }
        self.center.section = o.state.section;
        drop(o);
        self.desk.parts.center_open = false;
        self.draw_bar();
    }

    /// The scale of one of its surfaces changed.
    pub(super) fn rescale_center(&mut self, scale120: Scale120) {
        let Some(o) = self.center.open.as_mut().filter(|o| o.s.scale120 != scale120) else { return };
        o.s.scale120 = scale120;
        self.draw_center();
    }

    /// A configure of one of its layer surfaces: the panel draws; the backdrop gets its 1 × 1 transparent buffer
    /// stretched to the output's size.
    pub(super) fn center_configured(&mut self, layer: &LayerSurface, config: LayerSurfaceConfigure) {
        let Some(o) = self.center.open.as_mut() else { return };
        if o.panel.wl_surface() == layer.wl_surface() {
            o.s.configured = true;
            self.draw_center();
            return;
        }
        let Some((_, s)) = o.backdrop.as_mut().filter(|b| b.0.wl_surface() == layer.wl_surface()) else { return };
        let (w, h) = config.new_size;
        if w == 0 || h == 0 {
            return;
        }
        s.configured = true;
        s.fit(Map { logical: (w, h), buffer: (1, 1) });
        s.present(&mut o.pool, &self.qh, &[0, 0, 0, 0], 1, false);
    }

    /// Draws the panel and commits it, resized when its section changed.
    fn draw_center(&mut self) {
        let lang = self.island.lang();
        let Some(o) = self.center.open.as_mut().filter(|o| o.s.configured) else { return };
        let layout = ControlLayout { scale: scale_of(o.s.scale120), lang };
        let fonts = self.island.fonts_mut();
        let (w, h) = control_size(fonts, &o.state, &layout);
        let map = Map::new((w, h), o.s.scale120);
        if o.s.fit(map) {
            o.panel.set_size(map.logical.0, map.logical.1);
        }
        let Some(pm) = pixmap(&mut o.pm, w, h) else { return };
        o.drawn = draw_control(pm, fonts, &o.state, &layout);
        o.s.present(&mut o.pool, &self.qh, pm.data(), w as usize, false);
    }

    /// A pointer event on one of its surfaces: a press on the backdrop closes the panel; on the panel, hover, clicks,
    /// slider drags and the wheel over a slider.
    pub(super) fn center_pointer(&mut self, e: &PointerEvent) {
        let Some(o) = self.center.open.as_mut() else { return };
        if !o.s.is(&e.surface) {
            if matches!(e.kind, PointerEventKind::Press { .. }) {
                self.close_center();
            }
            return;
        }
        let (x, y) = o.s.map.to_buffer(e.position.0, e.position.1);
        match &e.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                if let Some(sl) = o.dragging {
                    if let Some(v) = o.drawn.value_at(sl, x) {
                        self.slide(sl, v, true);
                    }
                    return;
                }
                let hover = o.drawn.at(x, y).filter(|h| !matches!(h, ControlHit::Slider(_))).cloned();
                if hover != o.state.hover {
                    o.state.hover = hover;
                    self.draw_center();
                }
            }
            PointerEventKind::Leave { .. } => {
                if o.dragging.is_none() && o.state.hover.take().is_some() {
                    self.draw_center();
                }
            }
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                let Some(hit) = o.drawn.at(x, y).cloned() else { return };
                if let ControlHit::Slider(sl) = hit {
                    o.dragging = Some(sl);
                    let value = o.drawn.value_at(sl, x);
                    // moving a muted volume unmutes it, as the keys do
                    if sl == Slider::Volume && o.state.volume.is_some_and(|v| v.muted) {
                        self.ctl.volume(VolumeOp::ToggleMute);
                    }
                    if let Some(v) = value {
                        self.slide(sl, v, true);
                    }
                    return;
                }
                let action = o.state.press(&hit);
                self.draw_center();
                if let Some(a) = action {
                    self.center_action(a);
                }
            }
            PointerEventKind::Release { button: BTN_LEFT, .. } => {
                if o.dragging.take().is_some() {
                    o.state.release();
                    self.center_arm();
                }
            }
            PointerEventKind::Axis { vertical, .. } => {
                let Some(ControlHit::Slider(sl)) = o.drawn.at(x, y).cloned() else { return };
                let n = o.wheel.steps(vertical);
                if let (true, Some(cur)) = (n != 0, o.state.slider_value(sl)) {
                    let v = (i32::from(cur) - 5 * n).clamp(0, 100) as u8;
                    self.slide(sl, v, false);
                }
            }
            PointerEventKind::Press { .. } | PointerEventKind::Release { .. } => {}
        }
    }

    /// Slider `sl` moved to `v` (`held`: the pointer holds it): shown at once, written at most at 20 Hz.
    fn slide(&mut self, sl: Slider, v: u8, held: bool) {
        let now = self.now();
        let Some(o) = self.center.open.as_mut() else { return };
        let shown = o.state.slider_value(sl);
        let write = o.state.drag_to(sl, v, now, held);
        if o.state.slider_value(sl) != shown {
            self.draw_center();
        }
        if let Some(v) = write {
            self.slider_write(sl, v);
        }
        self.center_arm();
    }

    fn slider_write(&self, sl: Slider, v: u8) {
        match sl {
            Slider::Brightness => self.ctl.set_brightness(v),
            Slider::Volume => self.ctl.volume(VolumeOp::Set(v)),
        }
    }

    /// (Re)arms the throttle's timer for the state's next deadline.
    fn center_arm(&mut self) {
        let now = self.now();
        let Some(o) = self.center.open.as_mut() else { return };
        if let Some(t) = o.timer.take() {
            self.handle.remove(t);
        }
        let Some(due) = o.state.due() else { return };
        let wait = Duration::from_millis(due.saturating_sub(now).max(1));
        o.timer = self
            .handle
            .insert_source(Timer::from_duration(wait), |_, (), app: &mut App| {
                app.center_tick();
                TimeoutAction::Drop
            })
            .ok();
    }

    /// The throttle's timer: the waiting value goes out, or the slider goes back to the desk's value.
    fn center_tick(&mut self) {
        let now = self.now();
        let Some(o) = self.center.open.as_mut() else { return };
        o.timer = None;
        let held = o.state.drag.is_some();
        let write = o.state.tick(now);
        let released = held && o.state.drag.is_none();
        if let Some((sl, v)) = write {
            self.slider_write(sl, v);
        }
        if released {
            self.draw_center();
        }
        self.center_arm();
    }

    /// Carries out what a click asked for.
    fn center_action(&mut self, a: ControlAction) {
        let sys = self.ctl.system_bus().cloned();
        match a {
            ControlAction::Wifi(on) => super::wifi::set_radio(sys, on),
            ControlAction::Bluetooth { on, unblock } => {
                let adapter = self.center.open.as_ref().and_then(|o| o.bt.adapter.clone());
                super::bt::set_power(sys, adapter, on, unblock, self.ctl.sender());
            }
            ControlAction::Dnd(on) => self.set_dnd(on),
            ControlAction::Lock => {
                self.close_center();
                self.ctl.lock();
            }
            ControlAction::Mute => self.ctl.volume(VolumeOp::ToggleMute),
            ControlAction::Profile(p) => self.ctl.set_profile(p),
            ControlAction::Join(n, how) => {
                let Some(device) = self.center.open.as_ref().and_then(|o| o.wifi.device.clone()) else { return };
                match how {
                    Join::Saved | Join::Open => {
                        self.center.joining = Some((n.ssid.clone(), Link::Connecting));
                        super::wifi::join(sys, device, n, how, None, self.ctl.sender());
                    }
                    Join::Password => {
                        // cancel a prompt already open first: its `psk: None` answer would take the request stored next
                        self.close_prompt();
                        let ssid = n.ssid.clone();
                        self.center.asking = Some((n, device));
                        self.ask_password(ssid);
                    }
                    Join::Editor => {
                        self.close_center();
                        super::wifi::editor();
                    }
                }
            }
            ControlAction::Device { path, connect } => {
                self.center.devices.insert(path.clone(), if connect { Link::Connecting } else { Link::Disconnecting });
                super::bt::device(path, connect, self.ctl.sender());
            }
            ControlAction::More(section) => {
                self.close_center();
                match section {
                    Section::Bluetooth => super::bt::pair_tool(),
                    Section::Wifi | Section::Power => super::wifi::editor(),
                }
            }
        }
    }

    /// One of W2's own messages.
    pub(super) fn center_msg(&mut self, m: CenterMsg) {
        let open_epoch = self.center.open.as_ref().map(|o| o.epoch);
        match m {
            CenterMsg::Bus(epoch, conn) => match self.center.open.as_mut().filter(|o| o.epoch == epoch) {
                Some(o) => o.bus = Some(conn),
                None => close_bus(conn),
            },
            CenterMsg::Wifi(epoch, w) if open_epoch == Some(epoch) => {
                if let Some(o) = self.center.open.as_mut() {
                    o.wifi = w;
                }
                self.center_views();
            }
            CenterMsg::Bt(epoch, b) if open_epoch == Some(epoch) => {
                if let Some(o) = self.center.open.as_mut() {
                    o.bt = b;
                }
                self.center_views();
            }
            CenterMsg::Profiles(epoch, list, active) if open_epoch == Some(epoch) => {
                if let Some(o) = self.center.open.as_mut() {
                    o.state.profiles = Some(list);
                    o.state.profile = active;
                }
                self.draw_center();
            }
            CenterMsg::Wifi(..) | CenterMsg::Bt(..) | CenterMsg::Profiles(..) => {}
            CenterMsg::Joined { ssid, error } => {
                if self.center.joining.as_ref().is_some_and(|j| j.0 == ssid) {
                    self.center.joining = error.is_some().then(|| (ssid.clone(), Link::Failed));
                }
                if let Some(e) = error {
                    self.center_note(super::wifi::failed_note(&ssid, &e, self.island.lang() == island_core::i18n::Lang::Ko));
                }
                self.center_views();
            }
            CenterMsg::Device { path, connect, error } => {
                match &error {
                    Some(_) if connect => self.center.devices.insert(path.clone(), Link::Failed),
                    _ => self.center.devices.remove(&path),
                };
                if let Some(e) = error {
                    let name = self.center.open.as_ref().and_then(|o| o.bt.devices.iter().find(|d| d.path == path).map(|d| d.name.clone())).unwrap_or_default();
                    let ko = self.island.lang() == island_core::i18n::Lang::Ko;
                    let title = match (connect, ko) {
                        (true, true) => format!("“{name}”에 연결하지 못함"),
                        (true, false) => format!("Couldn’t connect “{name}”"),
                        (false, true) => format!("“{name}” 연결을 끊지 못함"),
                        (false, false) => format!("Couldn’t disconnect “{name}”"),
                    };
                    self.center_note(Note { slot: "control-bt", app: "Bluetooth", title, body: e });
                }
                self.center_views();
            }
            CenterMsg::Note(n) => self.center_note(n),
        }
    }

    fn center_note(&self, n: Note) {
        self.ctl.inject_note(InjectNote { slot: n.slot, app: n.app.into(), title: n.title, body: n.body, urgency: Urgency::Normal, transient: true });
    }

    /// The readers' views with the panel's own operations over them, then a redraw.
    fn center_views(&mut self) {
        let Some(o) = self.center.open.as_mut() else { return };
        let mut w = o.wifi.clone();
        super::wifi::overlay(&mut w, self.center.joining.as_ref());
        let mut b = o.bt.clone();
        super::bt::overlay(&mut b, &self.center.devices);
        (o.state.wifi, o.state.bt) = (w, b);
        self.draw_center();
    }

    /// The desk's volume, brightness or Wi-Fi link changed (`Changed::control`), or do not disturb did.
    pub(super) fn center_changed(&mut self) {
        let (dnd, brightness, volume) = (self.island.state.dnd, self.desk.brightness, self.desk.parts.volume);
        let Some(o) = self.center.open.as_mut() else { return };
        if (o.state.dnd, o.state.brightness, o.state.volume) != (dnd, brightness, volume) {
            (o.state.dnd, o.state.brightness, o.state.volume) = (dnd, brightness, volume);
            self.draw_center();
        }
    }

    /// The password prompt's answer for `ssid` (None: cancelled).
    pub(super) fn wifi_password(&mut self, ssid: String, psk: Option<Secret>) {
        let Some((n, device)) = self.center.asking.take_if(|a| a.0.ssid == ssid) else { return };
        let Some(psk) = psk.filter(|p| !p.as_str().is_empty()) else { return };
        self.center.joining = Some((ssid, Link::Connecting));
        super::wifi::join(self.ctl.system_bus().cloned(), device, n, Join::Password, Some(psk), self.ctl.sender());
        self.center_views();
    }

    /// A right click on the island (the reducer's `SecondaryClick` opens the control center through
    /// `Effect::OpenControlCenter`).
    pub(super) fn island_secondary(&mut self) {
        let now_ms = self.now();
        self.event(AppEvent::SecondaryClick { now_ms });
    }
}

/// Makes open `epoch`'s system-bus connection off the main thread and starts the readers on it; without a system
/// bus the panel shows everything unavailable.
fn start_readers(epoch: u64, tx: Sender<DeskMsg>) {
    short("center-bus", move || match zbus::blocking::connection::Builder::system().and_then(|b| b.method_timeout(BUS_TIMEOUT).build()) {
        Ok(conn) => {
            if tx.send(DeskMsg::Center(CenterMsg::Bus(epoch, conn.clone()))).is_ok() {
                super::wifi::follow(conn.clone(), tx.clone(), epoch);
                super::bt::follow(conn.clone(), tx.clone(), epoch);
                super::profiles::follow(conn, tx, epoch);
            }
        }
        Err(e) => {
            eprintln!("rusty-island: the control center's system bus: {e}");
            let _ = tx.send(DeskMsg::Center(CenterMsg::Wifi(epoch, Wifi { radio: Radio::Unavailable, ..Wifi::default() })));
            let _ = tx.send(DeskMsg::Center(CenterMsg::Bt(epoch, Bluetooth { radio: Radio::Unavailable, ..Bluetooth::default() })));
            let _ = tx.send(DeskMsg::Center(CenterMsg::Profiles(epoch, Vec::new(), None)));
        }
    });
}

/// Closes a panel's connection off the main thread: its readers end.
fn close_bus(bus: Connection) {
    short("center-close", move || {
        let _ = bus.close();
    });
}

/// Runs `f` on a short thread named `name`.
pub(super) fn short(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
        eprintln!("rusty-island: no {name} thread: {e}");
    }
}

/// Whether `bin` is an executable file on `$PATH`.
pub(super) fn installed(bin: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|d| std::fs::metadata(d.join(bin)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
    })
}

/// Every property of `iface` at `path` on `dest` (None: not there).
pub(super) fn get_all(conn: &Connection, dest: &str, path: &str, iface: &str) -> Option<HashMap<String, OwnedValue>> {
    conn.call_method(Some(dest), path, Some("org.freedesktop.DBus.Properties"), "GetAll", &(iface,)).ok()?.body().deserialize().ok()
}

/// Sets property `name` of `iface` at `path` on `dest`.
pub(super) fn set_prop(conn: &Connection, dest: &str, path: &str, iface: &str, name: &str, v: Value) -> zbus::Result<()> {
    conn.call_method(Some(dest), path, Some("org.freedesktop.DBus.Properties"), "Set", &(iface, name, v))?;
    Ok(())
}

/// `v` without the variant boxes around it.
fn inner<'a>(v: &'a Value<'a>) -> &'a Value<'a> {
    match v {
        Value::Value(b) => inner(b),
        v => v,
    }
}

pub(super) fn val_bool(v: &Value) -> Option<bool> {
    if let Value::Bool(b) = inner(v) { Some(*b) } else { None }
}

pub(super) fn val_u32(v: &Value) -> Option<u32> {
    if let Value::U32(n) = inner(v) { Some(*n) } else { None }
}

pub(super) fn val_u8(v: &Value) -> Option<u8> {
    if let Value::U8(n) = inner(v) { Some(*n) } else { None }
}

pub(super) fn val_str(v: &Value) -> Option<String> {
    if let Value::Str(s) = inner(v) { Some(s.to_string()) } else { None }
}

pub(super) fn val_path(v: &Value) -> Option<String> {
    if let Value::ObjectPath(p) = inner(v) { Some(p.to_string()) } else { None }
}

pub(super) fn val_paths(v: &Value) -> Option<Vec<String>> {
    let Value::Array(a) = inner(v) else { return None };
    Some(a.iter().filter_map(val_path).collect())
}

/// An SSID (`ay`) as lossy UTF-8 (32 bytes by 802.11; a little room).
pub(super) fn val_ssid(v: &Value) -> Option<String> {
    let Value::Array(a) = inner(v) else { return None };
    let bytes: Vec<u8> = a.iter().take(64).filter_map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect();
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_out_of_their_variants() {
        let boxed = Value::Value(Box::new(Value::Value(Box::new(Value::U32(7)))));
        assert_eq!(val_u32(&boxed), Some(7));
        assert_eq!(val_bool(&Value::Bool(true)), Some(true));
        assert_eq!(val_u32(&Value::Bool(true)), None);
        assert_eq!(val_ssid(&Value::from(vec![b'l', b'a', b'b', 0xff])), Some("lab\u{fffd}".into()));
        assert_eq!(val_str(&Value::from("on")), Some("on".into()));
        assert!(installed("sh"));
        assert!(!installed("rusty-island-no-such-tool"));
    }
}
