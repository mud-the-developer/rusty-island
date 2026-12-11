//! Wi-Fi for the control center (milestone 4, W2 owns this file): NetworkManager on the system bus — scan, the list
//! of access points (strongest per SSID; saved, secured, 802.1X), activate a saved connection, and
//! `AddAndActivateConnection` with the PSK from the password prompt in the settings, never on an argv (V9). 802.1X
//! networks open `nm-connection-editor` if installed, else `nmtui` in kitty. Hidden SSIDs are out.
//!
//! The reader runs only while the panel is open, on the panel's own connection (closed with it): one scan request
//! when it starts, then NetworkManager's signals.

use super::{
    control::{CenterMsg, Note, get_all, installed, set_prop, short, val_bool, val_path, val_paths, val_ssid, val_u8, val_u32},
    desk::DeskMsg,
    prompt::Secret,
};
use island_core::control::{Join, Link, Network, Radio, RawAp, Wifi, device_link, networks};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type as MsgType,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

const NAME: &str = "org.freedesktop.NetworkManager";
const MANAGER: &str = "/org/freedesktop/NetworkManager";
const SETTINGS: &str = "/org/freedesktop/NetworkManager/Settings";
const SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
/// NetworkManager's `NM_DEVICE_TYPE_WIFI`.
const TYPE_WIFI: u32 = 2;
/// `NM_ACTIVE_CONNECTION_STATE_ACTIVATED` / `_DEACTIVATED`.
const ACTIVATED: u32 = 2;
const DEACTIVATED: u32 = 4;
/// How long a join may take to come up before it counts as failed, and how often its state is read meanwhile.
const JOIN_DEADLINE: Duration = Duration::from_secs(90);
const JOIN_POLL: Duration = Duration::from_millis(500);

/// Starts the `wifi` reader of open panel `epoch` on `conn` (the panel's own connection: closing it ends the reader).
pub(super) fn follow(conn: Connection, tx: Sender<DeskMsg>, epoch: u64) {
    short("wifi", move || {
        let r = run(&conn, &tx, epoch);
        // the panel closed its connection: that is how the reader ends
        if let Err(e) = &r
            && !conn.is_closed()
        {
            eprintln!("rusty-island: Wi-Fi: {e}");
        }
    });
}

fn run(conn: &Connection, tx: &Sender<DeskMsg>, epoch: u64) -> zbus::Result<()> {
    let rule = MatchRule::builder().msg_type(MsgType::Signal).sender(NAME)?.build();
    // subscribed before the first read: no change falls in between
    let signals = MessageIterator::for_match_rule(rule, conn, Some(256))?;
    let mut nm = Nm::default();
    nm.read(conn);
    if nm.radio() == Radio::On
        && let Some(d) = &nm.device
    {
        // once per open; NetworkManager refuses one too soon after the last, which is fine
        let _ = conn.call_method(Some(NAME), d.as_str(), Some(WIRELESS), "RequestScan", &(HashMap::<&str, Value>::new(),));
    }
    let mut last = nm.view();
    if tx.send(DeskMsg::Center(CenterMsg::Wifi(epoch, last.clone()))).is_err() {
        return Ok(());
    }
    for m in signals {
        let m = m?;
        let h = m.header();
        let (Some(path), Some(member)) = (h.path().map(|p| p.to_string()), h.member().map(|m| m.to_string())) else { continue };
        let iface = h.interface().map(|i| i.to_string()).unwrap_or_default();
        nm.signal(conn, &path, &iface, &member, &m);
        let now = nm.view();
        if now != last {
            if tx.send(DeskMsg::Center(CenterMsg::Wifi(epoch, now.clone()))).is_err() {
                return Ok(());
            }
            last = now;
        }
    }
    Ok(())
}

/// The reader's view of NetworkManager.
#[derive(Debug, Default)]
struct Nm {
    there: bool,
    enabled: bool,
    hardware: bool,
    device: Option<String>,
    /// The device's `State`.
    state: u32,
    active_ap: Option<String>,
    aps: HashMap<String, RawAp>,
    /// SSID → saved connection path.
    saved: Vec<(String, String)>,
}

impl Nm {
    fn read(&mut self, conn: &Connection) {
        let manager = get_all(conn, NAME, MANAGER, NAME);
        self.there = manager.is_some();
        let manager = manager.unwrap_or_default();
        self.enabled = manager.get("WirelessEnabled").and_then(|v| val_bool(v)).unwrap_or(false);
        self.hardware = manager.get("WirelessHardwareEnabled").and_then(|v| val_bool(v)).unwrap_or(true);
        self.read_device(conn);
        self.read_saved(conn);
    }

    /// The first Wi-Fi device, its state and its access points.
    fn read_device(&mut self, conn: &Connection) {
        let devices: Vec<OwnedObjectPath> =
            conn.call_method(Some(NAME), MANAGER, Some(NAME), "GetDevices", &()).and_then(|r| r.body().deserialize()).unwrap_or_default();
        self.device = devices
            .into_iter()
            .map(|p| p.to_string())
            .find(|d| get_all(conn, NAME, d, DEVICE).and_then(|p| p.get("DeviceType").and_then(|v| val_u32(v))) == Some(TYPE_WIFI));
        self.aps.clear();
        (self.state, self.active_ap) = (0, None);
        let Some(d) = self.device.clone() else { return };
        self.state = get_all(conn, NAME, &d, DEVICE).and_then(|p| p.get("State").and_then(|v| val_u32(v))).unwrap_or(0);
        let wireless = get_all(conn, NAME, &d, WIRELESS).unwrap_or_default();
        self.active_ap = wireless.get("ActiveAccessPoint").and_then(|v| val_path(v)).filter(|p| p != "/");
        for ap in wireless.get("AccessPoints").and_then(|v| val_paths(v)).unwrap_or_default() {
            self.add_ap(conn, &ap);
        }
    }

    fn add_ap(&mut self, conn: &Connection, path: &str) {
        let Some(p) = get_all(conn, NAME, path, AP) else { return };
        let u = |k: &str| p.get(k).and_then(|v| val_u32(v)).unwrap_or(0);
        let ap = RawAp {
            path: path.to_string(),
            ssid: p.get("Ssid").and_then(|v| val_ssid(v)).unwrap_or_default(),
            strength: p.get("Strength").and_then(|v| val_u8(v)).unwrap_or(0),
            flags: u("Flags"),
            wpa: u("WpaFlags"),
            rsn: u("RsnFlags"),
        };
        self.aps.insert(path.to_string(), ap);
    }

    /// The saved Wi-Fi connections' SSIDs (their secrets are not read).
    fn read_saved(&mut self, conn: &Connection) {
        self.saved.clear();
        let paths: Vec<OwnedObjectPath> =
            conn.call_method(Some(NAME), SETTINGS, Some(SETTINGS_IFACE), "ListConnections", &()).and_then(|r| r.body().deserialize()).unwrap_or_default();
        for p in paths {
            let Ok(reply) = conn.call_method(Some(NAME), p.as_str(), Some(CONNECTION), "GetSettings", &()) else { continue };
            let Ok(settings) = reply.body().deserialize::<HashMap<String, HashMap<String, OwnedValue>>>() else { continue };
            let wifi = settings.get("connection").and_then(|c| c.get("type")).is_some_and(|t| matches!(&**t, Value::Str(s) if s.as_str() == "802-11-wireless"));
            if let (true, Some(ssid)) = (wifi, settings.get("802-11-wireless").and_then(|w| w.get("ssid")).and_then(|v| val_ssid(v))) {
                self.saved.push((ssid, p.to_string()));
            }
        }
    }

    fn radio(&self) -> Radio {
        match (self.there, &self.device) {
            (false, _) | (_, None) => Radio::Unavailable,
            _ if !self.hardware => Radio::Blocked,
            _ if !self.enabled => Radio::Off,
            _ => Radio::On,
        }
    }

    fn view(&self) -> Wifi {
        let radio = self.radio();
        let list = if radio == Radio::On {
            let mut aps: Vec<RawAp> = self.aps.values().cloned().collect();
            aps.sort_by(|a, b| a.path.cmp(&b.path));
            networks(&aps, &self.saved, self.active_ap.as_deref().map(|ap| (ap, device_link(self.state))))
        } else {
            Vec::new()
        };
        Wifi { radio, device: self.device.clone(), networks: list }
    }

    /// Takes in one of NetworkManager's signals.
    fn signal(&mut self, conn: &Connection, path: &str, iface: &str, member: &str, m: &zbus::Message) {
        match (iface, member) {
            ("org.freedesktop.DBus.Properties", "PropertiesChanged") => {
                let Ok((_, changed, _)) = m.body().deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>() else { return };
                self.changed(conn, path, &changed);
            }
            (WIRELESS, "AccessPointAdded") if self.device.as_deref() == Some(path) => {
                if let Ok(ap) = m.body().deserialize::<OwnedObjectPath>() {
                    self.add_ap(conn, ap.as_str());
                }
            }
            (WIRELESS, "AccessPointRemoved") if self.device.as_deref() == Some(path) => {
                if let Ok(ap) = m.body().deserialize::<OwnedObjectPath>() {
                    self.aps.remove(ap.as_str());
                }
            }
            (SETTINGS_IFACE, "NewConnection" | "ConnectionRemoved") => self.read_saved(conn),
            (CONNECTION, "Updated") => self.read_saved(conn),
            _ => {}
        }
    }

    fn changed(&mut self, conn: &Connection, path: &str, changed: &HashMap<String, OwnedValue>) {
        if path == MANAGER {
            if let Some(v) = changed.get("WirelessEnabled").and_then(|v| val_bool(v)) {
                self.enabled = v;
            }
            if let Some(v) = changed.get("WirelessHardwareEnabled").and_then(|v| val_bool(v)) {
                self.hardware = v;
            }
            if changed.contains_key("Devices") || !self.there {
                self.there = true;
                self.read_device(conn);
            }
        } else if self.device.as_deref() == Some(path) {
            if let Some(s) = changed.get("State").and_then(|v| val_u32(v)) {
                self.state = s;
            }
            if let Some(ap) = changed.get("ActiveAccessPoint") {
                self.active_ap = val_path(ap).filter(|p| p != "/");
            }
        } else if let Some(ap) = self.aps.get_mut(path) {
            if let Some(s) = changed.get("Strength").and_then(|v| val_u8(v)) {
                ap.strength = s;
            }
            if let Some(s) = changed.get("Ssid").and_then(|v| val_ssid(v)) {
                ap.ssid = s;
            }
            for (k, slot) in [("Flags", &mut ap.flags), ("WpaFlags", &mut ap.wpa), ("RsnFlags", &mut ap.rsn)] {
                if let Some(v) = changed.get(k).and_then(|v| val_u32(v)) {
                    *slot = v;
                }
            }
        }
    }
}

/// Turns the Wi-Fi radio on or off (`WirelessEnabled`), off the main thread.
pub(super) fn set_radio(sys: Option<Connection>, on: bool) {
    let Some(sys) = sys else { return };
    short("wifi-radio", move || {
        if let Err(e) = set_prop(&sys, NAME, MANAGER, NAME, "WirelessEnabled", Value::from(on)) {
            eprintln!("rusty-island: Wi-Fi on/off: {e}");
        }
    });
}

/// Joins `n` on `device` as `how` says (a saved connection, or a new one, with `psk` for a personal network), off
/// the main thread, and follows the activation to its end: the outcome comes back as [`CenterMsg::Joined`]. A
/// connection added here that does not come up (a wrong password) is deleted again, so it is not kept as saved.
pub(super) fn join(sys: Option<Connection>, device: String, n: Network, how: Join, psk: Option<Secret>, tx: Sender<DeskMsg>) {
    let Some(sys) = sys else { return };
    short("wifi-join", move || {
        let ssid = n.ssid.clone();
        let error = activate(&sys, &device, &n, how, psk).err();
        let _ = tx.send(DeskMsg::Center(CenterMsg::Joined { ssid, error }));
    });
}

/// `psk` is overwritten when it drops, once the settings carrying it went out (they borrow it: no copy).
fn activate(sys: &Connection, device: &str, n: &Network, how: Join, psk: Option<Secret>) -> Result<(), String> {
    let path = |p: &str| ObjectPath::try_from(p.to_string()).map_err(|e| e.to_string());
    let (dev, ap) = (path(device)?, path(&n.ap)?);
    let (active, added) = match (how, &n.saved) {
        (Join::Saved, Some(saved)) => {
            let reply = sys.call_method(Some(NAME), MANAGER, Some(NAME), "ActivateConnection", &(path(saved)?, dev, path("/")?)).map_err(|e| e.to_string())?;
            (reply.body().deserialize::<OwnedObjectPath>().map_err(|e| e.to_string())?, None)
        }
        (Join::Open | Join::Password, _) => {
            let mut security: HashMap<&str, Value> = HashMap::new();
            if let Some(km) = n.security.key_mgmt() {
                security.insert("key-mgmt", Value::from(km));
            }
            if let Some(psk) = &psk {
                security.insert("psk", Value::from(psk.as_str()));
            }
            let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
            if !security.is_empty() {
                settings.insert("802-11-wireless-security", security);
            }
            let reply = sys.call_method(Some(NAME), MANAGER, Some(NAME), "AddAndActivateConnection", &(settings, dev, ap)).map_err(|e| e.to_string())?;
            let (conn, active) = reply.body().deserialize::<(OwnedObjectPath, OwnedObjectPath)>().map_err(|e| e.to_string())?;
            (active, Some(conn))
        }
        _ => return Err("not joinable from here".into()),
    };
    // the settings went out: wipe the password now rather than after the wait
    drop(psk);
    if !came_up(sys, active.as_str()) {
        if let Some(conn) = added {
            let _ = sys.call_method(Some(NAME), conn.as_str(), Some(CONNECTION), "Delete", &());
        }
        return Err("the network did not come up".into());
    }
    Ok(())
}

/// Whether the active connection at `path` reaches `ACTIVATED` within [`JOIN_DEADLINE`]: its state is read every
/// [`JOIN_POLL`] while the join lasts (a wait on its signals could hang for good if NetworkManager restarts).
/// `DEACTIVATED`, gone (a deactivated connection goes away), unreadable or out of time: false.
fn came_up(sys: &Connection, path: &str) -> bool {
    let deadline = Instant::now() + JOIN_DEADLINE;
    loop {
        let Some(p) = get_all(sys, NAME, path, ACTIVE) else { return false };
        match p.get("State").and_then(|v| val_u32(v)) {
            Some(ACTIVATED) => return true,
            Some(DEACTIVATED) => return false,
            _ if Instant::now() >= deadline => return false,
            _ => std::thread::sleep(JOIN_POLL),
        }
    }
}

/// Opens the network settings: `nm-connection-editor` if installed, else `nmtui` in kitty (through niri).
pub(super) fn editor() {
    let argv = if installed("nm-connection-editor") { vec!["nm-connection-editor".into()] } else { vec!["kitty".into(), "nmtui".into()] };
    super::niri::spawn_command(argv);
}

/// How a join that failed reads in its note.
pub(super) fn failed_note(ssid: &str, error: &str, ko: bool) -> Note {
    let title = if ko { format!("“{ssid}”에 연결하지 못함") } else { format!("Couldn’t join “{ssid}”") };
    let body = if error.contains("did not come up") {
        if ko { "암호를 확인하세요.".to_string() } else { "Check the password.".to_string() }
    } else {
        error.to_string()
    };
    Note { slot: "control-wifi", app: "Wi-Fi", title, body }
}

/// The view's link for the network the panel is joining: shown as `link` until NetworkManager says better.
pub(super) fn overlay(w: &mut Wifi, pending: Option<&(String, Link)>) {
    if let Some((ssid, link)) = pending
        && let Some(n) = w.networks.iter_mut().find(|n| n.ssid == *ssid && n.link == Link::Off)
    {
        n.link = *link;
    }
}
