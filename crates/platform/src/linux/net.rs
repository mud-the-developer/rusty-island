//! The bar's Wi-Fi: NetworkManager on the system bus. Signal-driven, never polled.

use super::desk::DeskMsg;
use island_core::bar::Net;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type as MsgType,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const NAME: &str = "org.freedesktop.NetworkManager";
const MANAGER: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const PROPS: &str = "org.freedesktop.DBus.Properties";
/// NetworkManager's `NM_DEVICE_TYPE_WIFI`.
const TYPE_WIFI: u32 = 2;
/// The SSID's longest (32 bytes by 802.11, a little room for lossy decoding).
const SSID_MAX: usize = 64;

/// Starts the `net` thread: finds the device with `DeviceType` 2 (Wi-Fi) and its `ActiveAccessPoint` (`Ssid` as lossy
/// UTF-8, `Strength`), follows one `PropertiesChanged` match rule on NetworkManager's sender filtered by path, and
/// sends [`DeskMsg::Net`] when the SSID or the strength bucket (4 bars) changes. [`island_core::bar::Net::Offline`]
/// only when there is no access point; None when NetworkManager or the Wi-Fi device is absent. `sys` is shared with
/// the UPower reader.
pub(super) fn spawn(sys: Connection, tx: Sender<DeskMsg>) {
    let run = move || {
        if let Err(e) = follow(&sys, &tx) {
            eprintln!("rusty-island: NetworkManager: {e}");
        }
    };
    if let Err(e) = std::thread::Builder::new().name("net".into()).spawn(run) {
        eprintln!("rusty-island: no net thread: {e}");
    }
}

/// Reads the Wi-Fi link, then follows NetworkManager's changes until the main loop is gone.
fn follow(sys: &Connection, tx: &Sender<DeskMsg>) -> zbus::Result<()> {
    let rule = MatchRule::builder().msg_type(MsgType::Signal).sender(NAME)?.interface(PROPS)?.member("PropertiesChanged")?.build();
    // subscribed before the first read: no change falls in between
    let signals = MessageIterator::for_match_rule(rule, sys, Some(64))?;
    let bus = Dbus(sys);
    let mut nm = Nm::default();
    nm.refresh(&bus);
    let mut last = nm.net();
    if tx.send(DeskMsg::Net(last.clone())).is_err() {
        return Ok(());
    }
    for m in signals {
        let m = m?;
        let Some(path) = m.header().path().map(|p| p.to_string()) else { continue };
        if !nm.follows(&path) {
            continue;
        }
        let Ok((_, changed, _)) = m.body().deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>() else { continue };
        nm.changed(&bus, &path, &changed);
        let now = nm.net();
        if now != last {
            if tx.send(DeskMsg::Net(now.clone())).is_err() {
                return Ok(());
            }
            last = now;
        }
    }
    Ok(())
}

/// The reads the reader makes; [`Dbus`] on the bus, a table in the tests.
trait Bus {
    /// The manager's `Devices` (None: NetworkManager absent).
    fn devices(&self) -> Option<Vec<String>>;
    /// A property of the object at `path`.
    fn get(&self, path: &str, iface: &str, name: &str) -> Option<OwnedValue>;
}

struct Dbus<'a>(&'a Connection);

impl Bus for Dbus<'_> {
    fn devices(&self) -> Option<Vec<String>> {
        let reply = self.0.call_method(Some(NAME), MANAGER, Some("org.freedesktop.NetworkManager"), "GetDevices", &()).ok()?;
        let paths: Vec<OwnedObjectPath> = reply.body().deserialize().ok()?;
        Some(paths.into_iter().map(|p| p.to_string()).collect())
    }

    fn get(&self, path: &str, iface: &str, name: &str) -> Option<OwnedValue> {
        self.0.call_method(Some(NAME), path, Some(PROPS), "Get", &(iface, name)).ok()?.body().deserialize().ok()
    }
}

/// The reader's view: the Wi-Fi device and its access point.
#[derive(Debug, Default)]
struct Nm {
    /// NetworkManager answered.
    there: bool,
    /// The Wi-Fi device's path.
    device: Option<String>,
    /// Its active access point's path.
    ap: Option<String>,
    ssid: String,
    /// 0..=100.
    strength: u8,
}

impl Nm {
    /// Reads everything again: the first Wi-Fi device of the manager's devices (`PrimaryConnection` plays no part:
    /// an ethernet primary leaves the Wi-Fi link shown), then its access point.
    fn refresh(&mut self, bus: &impl Bus) {
        let devices = bus.devices();
        self.there = devices.is_some();
        self.device = devices.unwrap_or_default().into_iter().find(|d| bus.get(d, DEVICE, "DeviceType").and_then(|v| u32_of(&v)) == Some(TYPE_WIFI));
        let ap = self.device.as_deref().and_then(|d| bus.get(d, WIRELESS, "ActiveAccessPoint")).and_then(|v| path_of(&v));
        self.access_point(bus, ap);
    }

    /// The device's access point is now `ap` (None or "/": none): read it.
    fn access_point(&mut self, bus: &impl Bus, ap: Option<String>) {
        self.ap = ap.filter(|p| p != "/");
        (self.ssid, self.strength) = Default::default();
        if let Some(ap) = &self.ap {
            self.ssid = bus.get(ap, AP, "Ssid").and_then(|v| ssid_of(&v)).unwrap_or_default();
            self.strength = bus.get(ap, AP, "Strength").and_then(|v| u8_of(&v)).unwrap_or(0);
        }
    }

    /// Whether a `PropertiesChanged` at `path` is one the reader follows.
    fn follows(&self, path: &str) -> bool {
        path == MANAGER || self.device.as_deref() == Some(path) || self.ap.as_deref() == Some(path)
    }

    /// Takes in a `PropertiesChanged` at `path`.
    fn changed(&mut self, bus: &impl Bus, path: &str, changed: &HashMap<String, OwnedValue>) {
        if path == MANAGER {
            if changed.contains_key("Devices") || changed.contains_key("AllDevices") || !self.there {
                self.refresh(bus);
            }
        } else if self.device.as_deref() == Some(path) {
            if let Some(ap) = changed.get("ActiveAccessPoint") {
                self.access_point(bus, path_of(ap));
            }
        } else if self.ap.as_deref() == Some(path) {
            if let Some(s) = changed.get("Ssid").and_then(|v| ssid_of(v)) {
                self.ssid = s;
            }
            if let Some(s) = changed.get("Strength").and_then(|v| u8_of(v)) {
                self.strength = s;
            }
        }
    }

    /// The bar's Wi-Fi item.
    fn net(&self) -> Option<Net> {
        self.device.as_ref()?;
        Some(if self.ap.is_some() { Net::Wifi { ssid: self.ssid.clone(), bars: bars(self.strength) } } else { Net::Offline })
    }
}

/// `Strength` (0..=100) in bars, as `nmcli` draws them.
fn bars(strength: u8) -> u8 {
    match strength {
        81.. => 4,
        56..=80 => 3,
        31..=55 => 2,
        6..=30 => 1,
        _ => 0,
    }
}

fn u32_of(v: &Value) -> Option<u32> {
    match v {
        Value::U32(n) => Some(*n),
        Value::Value(v) => u32_of(v),
        _ => None,
    }
}

fn u8_of(v: &Value) -> Option<u8> {
    match v {
        Value::U8(n) => Some(*n),
        Value::Value(v) => u8_of(v),
        _ => None,
    }
}

fn path_of(v: &Value) -> Option<String> {
    match v {
        Value::ObjectPath(p) => Some(p.to_string()),
        Value::Value(v) => path_of(v),
        _ => None,
    }
}

/// `Ssid` (`ay`) as lossy UTF-8, clipped.
fn ssid_of(v: &Value) -> Option<String> {
    match v {
        Value::Array(a) => {
            let bytes: Vec<u8> = a.iter().take(SSID_MAX).filter_map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect();
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        Value::Value(v) => ssid_of(v),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ETH: &str = "/org/freedesktop/NetworkManager/Devices/2";
    const WLAN: &str = "/org/freedesktop/NetworkManager/Devices/3";
    const AP1: &str = "/org/freedesktop/NetworkManager/AccessPoint/7";
    const AP2: &str = "/org/freedesktop/NetworkManager/AccessPoint/9";

    /// NetworkManager as a table: (path, interface, property) → value.
    #[derive(Default)]
    struct Fake {
        devices: Option<Vec<String>>,
        props: HashMap<(String, String, String), OwnedValue>,
    }

    impl Fake {
        fn set(&mut self, path: &str, iface: &str, name: &str, v: Value<'_>) {
            self.props.insert((path.into(), iface.into(), name.into()), v.try_into().unwrap());
        }
    }

    impl Bus for Fake {
        fn devices(&self) -> Option<Vec<String>> {
            self.devices.clone()
        }

        fn get(&self, path: &str, iface: &str, name: &str) -> Option<OwnedValue> {
            self.props.get(&(path.into(), iface.into(), name.into())).and_then(|v| v.try_clone().ok())
        }
    }

    fn path(p: &str) -> Value<'static> {
        Value::ObjectPath(zbus::zvariant::ObjectPath::try_from(p.to_string()).unwrap())
    }

    fn ssid(s: &[u8]) -> Value<'static> {
        Value::from(s.to_vec())
    }

    /// Ethernet first (and NetworkManager's primary connection), then Wi-Fi on `AP1` ("집 Wi-Fi", 72 %).
    fn laptop() -> Fake {
        let mut f = Fake { devices: Some(vec![ETH.into(), WLAN.into()]), ..Fake::default() };
        f.set(MANAGER, "org.freedesktop.NetworkManager", "PrimaryConnection", path("/org/freedesktop/NetworkManager/ActiveConnection/1"));
        f.set(ETH, DEVICE, "DeviceType", Value::U32(1));
        f.set(WLAN, DEVICE, "DeviceType", Value::U32(TYPE_WIFI));
        f.set(WLAN, WIRELESS, "ActiveAccessPoint", path(AP1));
        f.set(AP1, AP, "Ssid", ssid("집 Wi-Fi".as_bytes()));
        f.set(AP1, AP, "Strength", Value::U8(72));
        f.set(AP2, AP, "Ssid", ssid(b"cafe\xff"));
        f.set(AP2, AP, "Strength", Value::U8(20));
        f
    }

    fn changes(kv: &[(&str, Value<'static>)]) -> HashMap<String, OwnedValue> {
        kv.iter().map(|(k, v)| ((*k).to_string(), v.try_clone().unwrap().try_into().unwrap())).collect()
    }

    #[test]
    fn the_wifi_device_is_shown_beside_an_ethernet_primary() {
        let bus = laptop();
        let mut nm = Nm::default();
        nm.refresh(&bus);
        assert_eq!(nm.device.as_deref(), Some(WLAN));
        assert_eq!(nm.net(), Some(Net::Wifi { ssid: "집 Wi-Fi".into(), bars: 3 }));
        assert!(nm.follows(MANAGER) && nm.follows(WLAN) && nm.follows(AP1));
        assert!(!nm.follows(ETH) && !nm.follows(AP2) && !nm.follows("/org/freedesktop/UPower/devices/DisplayDevice"));
    }

    #[test]
    fn the_link_follows_the_device_and_the_access_point() {
        let bus = laptop();
        let mut nm = Nm::default();
        nm.refresh(&bus);
        nm.changed(&bus, AP1, &changes(&[("Strength", Value::U8(85))]));
        assert_eq!(nm.net(), Some(Net::Wifi { ssid: "집 Wi-Fi".into(), bars: 4 }));
        nm.changed(&bus, AP1, &changes(&[("Strength", Value::U8(90))]));
        assert_eq!(nm.net(), Some(Net::Wifi { ssid: "집 Wi-Fi".into(), bars: 4 }), "the same bucket: the same item");
        nm.changed(&bus, WLAN, &changes(&[("ActiveAccessPoint", path(AP2))]));
        assert_eq!(nm.net(), Some(Net::Wifi { ssid: "cafe\u{fffd}".into(), bars: 1 }), "roamed; SSID bytes decoded lossy");
        nm.changed(&bus, WLAN, &changes(&[("ActiveAccessPoint", path("/"))]));
        assert_eq!(nm.net(), Some(Net::Offline), "no access point");
        assert!(!nm.follows(AP2));
    }

    #[test]
    fn no_wifi_device_or_no_networkmanager_hides_the_item() {
        let mut bus = laptop();
        bus.devices = Some(vec![ETH.into()]);
        let mut nm = Nm::default();
        nm.refresh(&bus);
        assert_eq!(nm.net(), None);
        bus.devices = Some(vec![ETH.into(), WLAN.into()]);
        nm.changed(&bus, MANAGER, &changes(&[("Devices", Value::from(Vec::<String>::new()))]));
        assert!(matches!(nm.net(), Some(Net::Wifi { .. })), "the Wi-Fi device came");
        bus.devices = None;
        nm.refresh(&bus);
        assert_eq!(nm.net(), None);
    }

    #[test]
    fn strength_buckets_into_four_bars() {
        let b: Vec<u8> = [0, 5, 6, 30, 31, 55, 56, 80, 81, 100].into_iter().map(bars).collect();
        assert_eq!(b, [0, 0, 1, 1, 2, 2, 3, 3, 4, 4]);
    }
}
