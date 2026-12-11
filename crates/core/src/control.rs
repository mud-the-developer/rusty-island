//! The control center's state (milestone 4, W2 owns this file): Wi-Fi networks, Bluetooth, the brightness and volume
//! sliders, power profiles, do not disturb, lock. The panel is drawn by `island_draw::draw_control` and run by the
//! Linux backend's `linux/control.rs`.
//!
//! Frozen for the other slices: [`Profile`] (the launcher's power-mode commands carry it) and its methods. Everything
//! else here is W2's to shape. Do not disturb itself is the island's state (`AppState::dnd`, set through
//! `AppEvent::SetDnd`); the control center reads and toggles it.
//!
//! The readers fill [`Wifi`], [`Bluetooth`] and the profiles; the desk fills the sliders and do not disturb. A click
//! goes through [`ControlState::press`], which says what to do ([`ControlAction`]) and updates the look at once
//! (a device shows "connecting" before BlueZ says so). Slider writes go through a 20 Hz throttle in which the last
//! value wins ([`ControlState::drag_to`], [`ControlState::due`], [`ControlState::tick`]).

use crate::bar::Volume;

/// A power profile of `org.freedesktop.UPower.PowerProfiles` (served by tuned-ppd).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    PowerSaver,
    Balanced,
    Performance,
}

impl Profile {
    pub const ALL: [Self; 3] = [Self::PowerSaver, Self::Balanced, Self::Performance];

    /// The profile's name on the bus ("power-saver", "balanced", "performance").
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    /// The profile named `id` on the bus.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }
}

/// A radio's state (the Wi-Fi device, the Bluetooth adapter).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Radio {
    /// Not read yet (the panel just opened).
    #[default]
    Unknown,
    /// No daemon, or no device.
    Unavailable,
    /// Blocked by rfkill (a hardware switch for Wi-Fi; any block for Bluetooth, which `rfkill unblock` lifts).
    Blocked,
    Off,
    On,
}

impl Radio {
    /// Whether its switch can be flipped from the panel.
    #[must_use]
    pub fn switchable(self) -> bool {
        match self {
            Radio::Off | Radio::On => true,
            Radio::Unknown | Radio::Unavailable | Radio::Blocked => false,
        }
    }
}

/// A connection's state, for a Wi-Fi network or a Bluetooth device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    Off,
    Connecting,
    Connected,
    Disconnecting,
    /// The last attempt failed (until the next update says otherwise).
    Failed,
}

/// How a Wi-Fi network is secured, from NetworkManager's access point flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Open,
    /// Opportunistic wireless encryption: no password.
    Owe,
    /// WPA/WPA2 personal (also a WPA3 transition network).
    Psk,
    /// WPA3 personal only.
    Sae,
    /// WEP: joined through the connection editor.
    Wep,
    /// 802.1X: joined through the connection editor.
    Enterprise,
}

// NetworkManager's `NM80211ApFlags` and `NM80211ApSecurityFlags`.
const AP_PRIVACY: u32 = 0x1;
const KEY_PSK: u32 = 0x100;
const KEY_8021X: u32 = 0x200;
const KEY_SAE: u32 = 0x400;
const KEY_OWE: u32 = 0x800;
const KEY_SUITE_B: u32 = 0x2000;

impl Security {
    /// The security of an access point with `Flags`, `WpaFlags` and `RsnFlags`.
    #[must_use]
    pub fn classify(flags: u32, wpa: u32, rsn: u32) -> Self {
        let keys = wpa | rsn;
        if keys & (KEY_8021X | KEY_SUITE_B) != 0 {
            Security::Enterprise
        } else if keys & KEY_PSK != 0 {
            Security::Psk
        } else if keys & KEY_SAE != 0 {
            Security::Sae
        } else if keys & KEY_OWE != 0 {
            Security::Owe
        } else if flags & AP_PRIVACY != 0 {
            Security::Wep
        } else {
            Security::Open
        }
    }

    /// Whether it shows a lock.
    #[must_use]
    pub fn locked(self) -> bool {
        !matches!(self, Security::Open | Security::Owe)
    }

    /// The `802-11-wireless-security.key-mgmt` of a new connection (None: no security section).
    #[must_use]
    pub fn key_mgmt(self) -> Option<&'static str> {
        match self {
            Security::Open | Security::Wep | Security::Enterprise => None,
            Security::Owe => Some("owe"),
            Security::Psk => Some("wpa-psk"),
            Security::Sae => Some("sae"),
        }
    }
}

/// How a click on a network joins it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// A saved connection: `ActivateConnection`.
    Saved,
    /// Not saved and without a password: `AddAndActivateConnection` as it is.
    Open,
    /// Not saved, personal: ask for the password, then `AddAndActivateConnection` with it.
    Password,
    /// WEP or 802.1X: the connection editor (or nmtui).
    Editor,
}

/// One access point as NetworkManager lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawAp {
    /// Its object path.
    pub path: String,
    /// Lossy UTF-8; empty for a hidden network.
    pub ssid: String,
    /// 0..=100.
    pub strength: u8,
    pub flags: u32,
    pub wpa: u32,
    pub rsn: u32,
}

/// One network in the list: the strongest access point of an SSID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub ssid: String,
    /// The strongest access point's path (the `specific_object` of a join).
    pub ap: String,
    /// 0..=100.
    pub strength: u8,
    pub security: Security,
    /// The saved connection's path, when one has this SSID.
    pub saved: Option<String>,
    pub link: Link,
}

impl Network {
    /// How a click joins it.
    #[must_use]
    pub fn join(&self) -> Join {
        match (self.saved.is_some(), self.security) {
            (true, _) => Join::Saved,
            (false, Security::Open | Security::Owe) => Join::Open,
            (false, Security::Psk | Security::Sae) => Join::Password,
            (false, Security::Wep | Security::Enterprise) => Join::Editor,
        }
    }

    /// The signal in 0..=3 arcs above the dot (the bar's buckets, one fewer).
    #[must_use]
    pub fn bars(&self) -> u8 {
        match self.strength {
            75.. => 3,
            50..=74 => 2,
            25..=49 => 1,
            _ => 0,
        }
    }
}

/// The networks of `aps`: hidden ones out, one per SSID (its strongest access point), the connected or connecting
/// one first, then by strength (strongest first), then by name. `saved` pairs SSIDs with saved connections' paths;
/// `active` is the device's access point with its link.
#[must_use]
pub fn networks(aps: &[RawAp], saved: &[(String, String)], active: Option<(&str, Link)>) -> Vec<Network> {
    let mut out: Vec<Network> = Vec::new();
    for ap in aps.iter().filter(|a| !a.ssid.trim().is_empty()) {
        let security = Security::classify(ap.flags, ap.wpa, ap.rsn);
        match out.iter_mut().find(|n| n.ssid == ap.ssid) {
            Some(n) if n.strength >= ap.strength => {}
            Some(n) => {
                (n.ap, n.strength, n.security) = (ap.path.clone(), ap.strength, security);
            }
            None => out.push(Network {
                ssid: ap.ssid.clone(),
                ap: ap.path.clone(),
                strength: ap.strength,
                security,
                saved: saved.iter().find(|s| s.0 == ap.ssid).map(|s| s.1.clone()),
                link: Link::Off,
            }),
        }
    }
    if let Some((path, link)) = active {
        // the device's access point may not be the strongest of its SSID
        let ssid = aps.iter().find(|a| a.path == path).map(|a| a.ssid.as_str());
        if let Some(n) = out.iter_mut().find(|n| Some(n.ssid.as_str()) == ssid) {
            n.link = link;
        }
    }
    out.sort_by(|a, b| (b.link != Link::Off).cmp(&(a.link != Link::Off)).then(b.strength.cmp(&a.strength)).then_with(|| a.ssid.cmp(&b.ssid)));
    out
}

/// The link of NetworkManager's device `State`.
#[must_use]
pub fn device_link(state: u32) -> Link {
    match state {
        // prepare, config, need-auth, ip-config, ip-check, secondaries
        40..=90 => Link::Connecting,
        100 => Link::Connected,
        // deactivating
        110 => Link::Disconnecting,
        _ => Link::Off,
    }
}

/// The Wi-Fi side of the panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wifi {
    pub radio: Radio,
    /// The Wi-Fi device's path.
    pub device: Option<String>,
    /// Sorted by [`networks`].
    pub networks: Vec<Network>,
}

impl Wifi {
    /// The network the device is on or joining.
    #[must_use]
    pub fn current(&self) -> Option<&Network> {
        self.networks.iter().find(|n| matches!(n.link, Link::Connected | Link::Connecting))
    }
}

/// What kind of thing a Bluetooth device is (from BlueZ's `Icon`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DeviceKind {
    Headphones,
    Keyboard,
    Mouse,
    Phone,
    Computer,
    #[default]
    Other,
}

impl DeviceKind {
    /// The kind of BlueZ's `Icon` ("audio-headset", "input-mouse", …).
    #[must_use]
    pub fn of_icon(icon: &str) -> Self {
        match icon {
            i if i.starts_with("audio-") || i == "multimedia-player" => DeviceKind::Headphones,
            "input-keyboard" => DeviceKind::Keyboard,
            i if i.starts_with("input-") => DeviceKind::Mouse,
            "phone" => DeviceKind::Phone,
            "computer" => DeviceKind::Computer,
            _ => DeviceKind::Other,
        }
    }
}

/// A paired Bluetooth device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    /// Its object path.
    pub path: String,
    /// `Alias` (BlueZ falls back to the name, then the address).
    pub name: String,
    pub kind: DeviceKind,
    pub link: Link,
}

/// The Bluetooth side of the panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bluetooth {
    pub radio: Radio,
    /// The adapter's path.
    pub adapter: Option<String>,
    /// The paired devices, connected first, then by name.
    pub devices: Vec<Device>,
}

/// The radio of BlueZ's adapter `PowerState` ("on", "off", "off-enabling", "on-disabling", "off-blocked"), with
/// `Powered` for a BlueZ without `PowerState`.
#[must_use]
pub fn adapter_radio(power_state: Option<&str>, powered: bool) -> Radio {
    match power_state {
        Some("off-blocked") => Radio::Blocked,
        Some("on" | "on-disabling") => Radio::On,
        Some(_) => Radio::Off,
        None if powered => Radio::On,
        None => Radio::Off,
    }
}

/// Sorts devices: connected (or connecting) first, then by name.
pub fn sort_devices(devices: &mut [Device]) {
    let up = |d: &Device| matches!(d.link, Link::Connected | Link::Connecting | Link::Disconnecting);
    devices.sort_by(|a, b| up(b).cmp(&up(a)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
}

/// The part of the panel shown below the tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Wifi,
    Bluetooth,
    Power,
}

/// A slider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Brightness,
    Volume,
}

impl Slider {
    /// Its lowest value: the backlight never goes dark from the panel.
    #[must_use]
    pub fn min(self) -> u8 {
        match self {
            Slider::Brightness => 5,
            Slider::Volume => 0,
        }
    }
}

/// What a point of the panel is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlHit {
    /// A tile's round switch: the Wi-Fi radio, the Bluetooth adapter.
    Switch(Section),
    /// A tile's body: shows (or hides) its section.
    Expand(Section),
    Dnd,
    Lock,
    Slider(Slider),
    /// The speaker beside the volume slider: mute.
    Mute,
    /// A network, by SSID.
    Network(String),
    /// A Bluetooth device, by path.
    Device(String),
    Profile(Profile),
    /// The section's last row: the network settings, pairing a new device.
    More(Section),
}

/// What a click asks the platform to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlAction {
    /// The Wi-Fi radio on or off (`WirelessEnabled`).
    Wifi(bool),
    /// The Bluetooth adapter on or off (`Powered`); `unblock`: lift its rfkill block first.
    Bluetooth {
        on: bool,
        unblock: bool,
    },
    Dnd(bool),
    Lock,
    Mute,
    Profile(Profile),
    /// Join `network` as [`Network::join`] says.
    Join(Network, Join),
    /// Connect (true) or disconnect the device at `path`.
    Device {
        path: String,
        connect: bool,
    },
    /// The section's settings app: the connection editor, the pairing tool.
    More(Section),
}

/// How often a slider writes at most, in ms (20 Hz).
pub const SLIDER_MS: u64 = 50;
/// How long a released slider keeps showing its own value, after its last write, in ms (the desk's echo of the
/// earlier writes would make it jump back).
pub const HOLD_MS: u64 = 1_000;

/// A slider being dragged (or just released): its value, and the throttle of its writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drag {
    pub slider: Slider,
    /// The value shown.
    pub value: u8,
    /// The pointer still holds it.
    pub held: bool,
    /// When the last write went out (ms).
    pub sent_ms: u64,
    /// The value waits for its turn to be written.
    pub pending: bool,
}

/// What the control center shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ControlState {
    pub wifi: Wifi,
    pub bt: Bluetooth,
    /// The profiles the daemon offers (None: not read yet; empty: no daemon).
    pub profiles: Option<Vec<Profile>>,
    pub profile: Option<Profile>,
    pub dnd: bool,
    /// The backlight in % (None: no backlight).
    pub brightness: Option<u8>,
    pub volume: Option<Volume>,
    /// The section shown below the tiles.
    pub section: Option<Section>,
    /// Under the pointer.
    pub hover: Option<ControlHit>,
    pub drag: Option<Drag>,
}

impl ControlState {
    /// A fresh panel with the desk's values: everything else is read again on every open.
    #[must_use]
    pub fn open(dnd: bool, brightness: Option<u8>, volume: Option<Volume>, section: Option<Section>) -> Self {
        Self { dnd, brightness, volume, section, ..Self::default() }
    }

    /// The profiles as offered (none while unknown or absent).
    #[must_use]
    pub fn profile_list(&self) -> &[Profile] {
        self.profiles.as_deref().unwrap_or(&[])
    }

    /// What `hit` does: its action, if any, with the look updated at once.
    pub fn press(&mut self, hit: &ControlHit) -> Option<ControlAction> {
        match hit {
            ControlHit::Switch(Section::Wifi) => self.wifi.radio.switchable().then(|| ControlAction::Wifi(self.wifi.radio == Radio::Off)),
            ControlHit::Switch(Section::Bluetooth) => match self.bt.radio {
                Radio::Off | Radio::On => Some(ControlAction::Bluetooth { on: self.bt.radio == Radio::Off, unblock: false }),
                Radio::Blocked => Some(ControlAction::Bluetooth { on: true, unblock: true }),
                Radio::Unknown | Radio::Unavailable => None,
            },
            ControlHit::Switch(Section::Power) => None,
            ControlHit::Expand(s) => {
                self.section = if self.section == Some(*s) { None } else { Some(*s) };
                None
            }
            ControlHit::Dnd => {
                self.dnd = !self.dnd;
                Some(ControlAction::Dnd(self.dnd))
            }
            ControlHit::Lock => Some(ControlAction::Lock),
            ControlHit::Mute => self.volume.map(|_| ControlAction::Mute),
            ControlHit::Slider(_) => None,
            ControlHit::Network(ssid) => {
                let n = self.wifi.networks.iter_mut().find(|n| n.ssid == *ssid)?;
                if matches!(n.link, Link::Connected | Link::Connecting) {
                    return None;
                }
                let how = n.join();
                if matches!(how, Join::Saved | Join::Open) {
                    n.link = Link::Connecting;
                }
                Some(ControlAction::Join(n.clone(), how))
            }
            ControlHit::Device(path) => {
                let d = self.bt.devices.iter_mut().find(|d| d.path == *path)?;
                let connect = match d.link {
                    Link::Connected => false,
                    Link::Off | Link::Failed => true,
                    Link::Connecting | Link::Disconnecting => return None,
                };
                d.link = if connect { Link::Connecting } else { Link::Disconnecting };
                Some(ControlAction::Device { path: path.clone(), connect })
            }
            ControlHit::Profile(p) => {
                if self.profile == Some(*p) || !self.profile_list().contains(p) {
                    return None;
                }
                self.profile = Some(*p);
                Some(ControlAction::Profile(*p))
            }
            ControlHit::More(s) => Some(ControlAction::More(*s)),
        }
    }

    /// A slider's value from the desk.
    #[must_use]
    pub fn desk_value(&self, s: Slider) -> Option<u8> {
        match s {
            Slider::Brightness => self.brightness,
            Slider::Volume => self.volume.map(|v| v.pct.min(100)),
        }
    }

    /// The value a slider shows: its own while dragged or just released, else the desk's.
    #[must_use]
    pub fn slider_value(&self, s: Slider) -> Option<u8> {
        match &self.drag {
            Some(d) if d.slider == s => Some(d.value),
            _ => self.desk_value(s),
        }
    }

    /// The pointer moved slider `s` to `value` at `now_ms` (a press, a drag, a wheel step). Returns the value to
    /// write now; else it waits for [`ControlState::due`] (20 Hz, the last value wins).
    pub fn drag_to(&mut self, s: Slider, value: u8, now_ms: u64, held: bool) -> Option<u8> {
        self.desk_value(s)?;
        let value = value.clamp(s.min(), 100);
        let d = match &mut self.drag {
            Some(d) if d.slider == s => d,
            other => other.insert(Drag { slider: s, value, held, sent_ms: 0, pending: false }),
        };
        d.held = held;
        if d.value == value && !d.pending && d.sent_ms != 0 {
            return None;
        }
        d.value = value;
        if d.sent_ms == 0 || now_ms >= d.sent_ms + SLIDER_MS {
            d.sent_ms = now_ms.max(1);
            d.pending = false;
            Some(value)
        } else {
            d.pending = true;
            None
        }
    }

    /// The pointer let go of the slider: its value shows until [`HOLD_MS`] after its last write.
    pub fn release(&mut self) {
        if let Some(d) = &mut self.drag {
            d.held = false;
        }
    }

    /// When [`ControlState::tick`] has something to do (ms): a waiting write, or the end of the hold.
    #[must_use]
    pub fn due(&self) -> Option<u64> {
        let d = self.drag.as_ref()?;
        if d.pending {
            Some(d.sent_ms + SLIDER_MS)
        } else if !d.held {
            Some(d.sent_ms + HOLD_MS)
        } else {
            None
        }
    }

    /// At `now_ms`: the waiting write when its turn came (slider and value), and the hold dropped when it is over.
    pub fn tick(&mut self, now_ms: u64) -> Option<(Slider, u8)> {
        let d = self.drag.as_mut()?;
        if d.pending && now_ms >= d.sent_ms + SLIDER_MS {
            d.pending = false;
            d.sent_ms = now_ms.max(1);
            return Some((d.slider, d.value));
        }
        if !d.pending && !d.held && now_ms >= d.sent_ms + HOLD_MS {
            self.drag = None;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ap(path: &str, ssid: &str, strength: u8, rsn: u32) -> RawAp {
        RawAp { path: path.into(), ssid: ssid.into(), strength, flags: if rsn != 0 { AP_PRIVACY } else { 0 }, wpa: 0, rsn }
    }

    #[test]
    fn profiles_round_trip_their_bus_names() {
        for p in Profile::ALL {
            assert_eq!(Profile::from_id(p.id()), Some(p));
        }
        assert_eq!(Profile::from_id("low-power"), None);
    }

    #[test]
    fn access_points_are_classified_from_their_flags() {
        assert_eq!(Security::classify(0, 0, 0), Security::Open);
        assert_eq!(Security::classify(AP_PRIVACY, 0, 0), Security::Wep);
        assert_eq!(Security::classify(AP_PRIVACY, 0, KEY_PSK | 0x88), Security::Psk);
        assert_eq!(Security::classify(AP_PRIVACY, KEY_PSK, 0), Security::Psk, "WPA1");
        assert_eq!(Security::classify(AP_PRIVACY, 0, KEY_PSK | KEY_SAE), Security::Psk, "WPA3 transition joins as PSK");
        assert_eq!(Security::classify(AP_PRIVACY, 0, KEY_SAE), Security::Sae);
        assert_eq!(Security::classify(AP_PRIVACY, 0, KEY_8021X), Security::Enterprise);
        assert_eq!(Security::classify(AP_PRIVACY, 0, KEY_SUITE_B), Security::Enterprise);
        assert_eq!(Security::classify(AP_PRIVACY, 0, KEY_OWE), Security::Owe);
        assert_eq!(Security::classify(0, 0, 0x1000), Security::Open, "the open side of an OWE transition pair");
        assert!(!Security::Owe.locked() && Security::Sae.locked() && Security::Wep.locked());
        assert_eq!(Security::Sae.key_mgmt(), Some("sae"));
    }

    #[test]
    fn saved_unsaved_and_enterprise_networks_join_their_own_way() {
        let aps =
            [ap("/1", "home", 70, KEY_PSK), ap("/2", "cafe", 60, KEY_PSK), ap("/3", "eduroam", 80, KEY_8021X), ap("/4", "free", 30, 0), ap("/5", "old", 20, 0)];
        let mut aps = aps.to_vec();
        aps[4].flags = AP_PRIVACY;
        let saved = [("home".to_string(), "/Settings/7".to_string()), ("eduroam".to_string(), "/Settings/8".to_string())];
        let n = networks(&aps, &saved, None);
        let how = |ssid: &str| n.iter().find(|n| n.ssid == ssid).unwrap().join();
        assert_eq!(how("home"), Join::Saved);
        assert_eq!(how("eduroam"), Join::Saved, "a saved 802.1X network activates as saved");
        assert_eq!(how("cafe"), Join::Password);
        assert_eq!(how("free"), Join::Open);
        assert_eq!(how("old"), Join::Editor, "WEP");
        let n = networks(&[ap("/3", "eduroam", 80, KEY_8021X)], &[], None);
        assert_eq!(n[0].join(), Join::Editor);
        assert_eq!(n[0].saved, None);
    }

    #[test]
    fn access_points_group_by_ssid_strongest_first_with_the_current_one_on_top() {
        let aps = [
            ap("/a1", "lab", 40, KEY_PSK),
            ap("/b", "zeta", 90, KEY_PSK),
            ap("/a2", "lab", 85, KEY_PSK),
            ap("/h", "", 99, 0),
            ap("/c", "alpha", 90, 0),
            ap("/d", "mid", 55, KEY_PSK),
        ];
        let n = networks(&aps, &[], None);
        let order: Vec<(&str, &str, u8)> = n.iter().map(|n| (n.ssid.as_str(), n.ap.as_str(), n.strength)).collect();
        assert_eq!(order, [("alpha", "/c", 90), ("zeta", "/b", 90), ("lab", "/a2", 85), ("mid", "/d", 55)], "hidden out, one per SSID");
        // connected through the weaker access point of its SSID: still the SSID's row, first
        let n = networks(&aps, &[], Some(("/a1", Link::Connected)));
        assert_eq!((n[0].ssid.as_str(), n[0].link, n[0].strength), ("lab", Link::Connected, 85));
        assert!(n[1..].iter().all(|n| n.link == Link::Off));
        let wifi = Wifi { radio: Radio::On, device: Some("/dev".into()), networks: n };
        assert_eq!(wifi.current().map(|n| n.ssid.as_str()), Some("lab"));
        assert_eq!(device_link(70), Link::Connecting);
        assert_eq!(device_link(100), Link::Connected);
        assert_eq!(device_link(30), Link::Off);
    }

    #[test]
    fn signal_bars() {
        let n = |strength| Network { ssid: "x".into(), ap: "/".into(), strength, security: Security::Open, saved: None, link: Link::Off };
        assert_eq!([0, 24, 25, 49, 50, 74, 75, 100].map(|s| n(s).bars()), [0, 0, 1, 1, 2, 2, 3, 3]);
    }

    #[test]
    fn bluetooth_states_include_blocked() {
        assert_eq!(adapter_radio(Some("off-blocked"), false), Radio::Blocked);
        assert_eq!(adapter_radio(Some("on"), true), Radio::On);
        assert_eq!(adapter_radio(Some("off-enabling"), false), Radio::Off);
        assert_eq!(adapter_radio(Some("on-disabling"), true), Radio::On);
        assert_eq!(adapter_radio(None, true), Radio::On);
        assert_eq!(adapter_radio(None, false), Radio::Off);
        let mut st = ControlState::default();
        assert_eq!(st.press(&ControlHit::Switch(Section::Bluetooth)), None, "unknown: nothing to switch");
        st.bt.radio = Radio::Blocked;
        assert_eq!(st.press(&ControlHit::Switch(Section::Bluetooth)), Some(ControlAction::Bluetooth { on: true, unblock: true }));
        st.bt.radio = Radio::On;
        assert_eq!(st.press(&ControlHit::Switch(Section::Bluetooth)), Some(ControlAction::Bluetooth { on: false, unblock: false }));
        st.wifi.radio = Radio::Blocked;
        assert_eq!(st.press(&ControlHit::Switch(Section::Wifi)), None, "a hardware switch is not ours");
        st.wifi.radio = Radio::Off;
        assert_eq!(st.press(&ControlHit::Switch(Section::Wifi)), Some(ControlAction::Wifi(true)));
        assert_eq!(DeviceKind::of_icon("audio-headset"), DeviceKind::Headphones);
        assert_eq!(DeviceKind::of_icon("input-mouse"), DeviceKind::Mouse);
        assert_eq!(DeviceKind::of_icon("input-keyboard"), DeviceKind::Keyboard);
        assert_eq!(DeviceKind::of_icon(""), DeviceKind::Other);
    }

    #[test]
    fn devices_connect_and_disconnect_once_at_a_time() {
        let dev = |path: &str, name: &str, link| Device { path: path.into(), name: name.into(), kind: DeviceKind::Other, link };
        let mut devices = vec![dev("/b", "beta", Link::Off), dev("/a", "Alpha", Link::Off), dev("/z", "zed", Link::Connected)];
        sort_devices(&mut devices);
        assert_eq!(devices.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(), ["/z", "/a", "/b"]);
        let mut st = ControlState { bt: Bluetooth { radio: Radio::On, adapter: None, devices }, ..ControlState::default() };
        assert_eq!(st.press(&ControlHit::Device("/a".into())), Some(ControlAction::Device { path: "/a".into(), connect: true }));
        assert_eq!(st.bt.devices[1].link, Link::Connecting);
        assert_eq!(st.press(&ControlHit::Device("/a".into())), None, "not twice");
        assert_eq!(st.press(&ControlHit::Device("/z".into())), Some(ControlAction::Device { path: "/z".into(), connect: false }));
        assert_eq!(st.bt.devices[0].link, Link::Disconnecting);
        st.bt.devices[2].link = Link::Failed;
        assert_eq!(st.press(&ControlHit::Device("/b".into())), Some(ControlAction::Device { path: "/b".into(), connect: true }), "a failure can be retried");
        assert_eq!(st.press(&ControlHit::Device("/gone".into())), None);
    }

    #[test]
    fn presses_toggle_sections_dnd_and_profiles() {
        let mut st = ControlState::open(false, Some(50), Some(Volume { pct: 40, muted: false }), None);
        assert_eq!(st.press(&ControlHit::Expand(Section::Wifi)), None);
        assert_eq!(st.section, Some(Section::Wifi));
        st.press(&ControlHit::Expand(Section::Power));
        assert_eq!(st.section, Some(Section::Power), "one section at a time");
        st.press(&ControlHit::Expand(Section::Power));
        assert_eq!(st.section, None);
        assert_eq!(st.press(&ControlHit::Dnd), Some(ControlAction::Dnd(true)));
        assert!(st.dnd);
        assert_eq!(st.press(&ControlHit::Profile(Profile::PowerSaver)), None, "no profiles read yet");
        st.profiles = Some(Profile::ALL.to_vec());
        st.profile = Some(Profile::Balanced);
        assert_eq!(st.press(&ControlHit::Profile(Profile::PowerSaver)), Some(ControlAction::Profile(Profile::PowerSaver)));
        assert_eq!(st.profile, Some(Profile::PowerSaver));
        assert_eq!(st.press(&ControlHit::Profile(Profile::PowerSaver)), None, "already on");
        assert_eq!(st.press(&ControlHit::Lock), Some(ControlAction::Lock));
        assert_eq!(st.press(&ControlHit::Mute), Some(ControlAction::Mute));
        st.volume = None;
        assert_eq!(st.press(&ControlHit::Mute), None);
        // a fresh open keeps the section and nothing else of the last one
        let again = ControlState::open(true, None, None, st.section);
        assert_eq!((again.wifi.radio, again.profiles.is_none(), again.dnd), (Radio::Unknown, true, true));
    }

    #[test]
    fn joining_marks_the_network_and_asks_once() {
        let mut aps = vec![ap("/1", "home", 70, KEY_PSK), ap("/2", "cafe", 60, KEY_PSK)];
        aps.push(ap("/3", "lab", 90, KEY_PSK));
        let saved = [("home".to_string(), "/S/1".to_string())];
        let mut st = ControlState {
            wifi: Wifi { radio: Radio::On, device: Some("/d".into()), networks: networks(&aps, &saved, Some(("/3", Link::Connected))) },
            ..ControlState::default()
        };
        assert_eq!(st.press(&ControlHit::Network("lab".into())), None, "already on it");
        let Some(ControlAction::Join(n, Join::Saved)) = st.press(&ControlHit::Network("home".into())) else { panic!("saved") };
        assert_eq!((n.ap.as_str(), n.saved.as_deref()), ("/1", Some("/S/1")));
        assert_eq!(st.wifi.networks.iter().find(|n| n.ssid == "home").unwrap().link, Link::Connecting);
        assert!(matches!(st.press(&ControlHit::Network("cafe".into())), Some(ControlAction::Join(_, Join::Password))));
        assert_eq!(st.wifi.networks.iter().find(|n| n.ssid == "cafe").unwrap().link, Link::Off, "not before the password");
    }

    #[test]
    fn sliders_write_at_20_hz_and_the_last_value_wins() {
        let mut st = ControlState::open(false, Some(50), Some(Volume { pct: 140, muted: false }), None);
        assert_eq!(st.slider_value(Slider::Volume), Some(100), "past 100 % shows full");
        assert_eq!(st.drag_to(Slider::Brightness, 60, 1_000, true), Some(60), "the press writes at once");
        assert_eq!(st.drag_to(Slider::Brightness, 61, 1_010, true), None);
        assert_eq!(st.drag_to(Slider::Brightness, 64, 1_030, true), None);
        assert_eq!(st.slider_value(Slider::Brightness), Some(64), "shows the pointer's value");
        assert_eq!(st.due(), Some(1_050));
        assert_eq!(st.tick(1_049), None);
        assert_eq!(st.tick(1_050), Some((Slider::Brightness, 64)), "the last value of the window");
        assert_eq!(st.due(), None, "held, nothing waits");
        assert_eq!(st.drag_to(Slider::Brightness, 64, 1_200, true), None, "the same value is not written twice");
        assert_eq!(st.drag_to(Slider::Brightness, 2, 1_300, true), Some(5), "the backlight's floor");
        st.release();
        assert_eq!(st.due(), Some(1_300 + HOLD_MS));
        st.brightness = Some(30); // an echo of an earlier write
        assert_eq!(st.slider_value(Slider::Brightness), Some(5), "held after the release");
        assert_eq!(st.tick(1_300 + HOLD_MS), None);
        assert_eq!(st.drag, None);
        assert_eq!(st.slider_value(Slider::Brightness), Some(30), "the desk's again");
        // the other slider takes over; a missing one does nothing
        assert_eq!(st.drag_to(Slider::Volume, 20, 3_000, false), Some(20));
        assert_eq!(st.drag_to(Slider::Volume, 25, 3_010, false), None);
        assert_eq!(st.tick(3_060), Some((Slider::Volume, 25)));
        st.volume = None;
        st.drag = None;
        assert_eq!(st.drag_to(Slider::Volume, 20, 4_000, true), None);
        assert_eq!(st.drag, None);
    }
}
