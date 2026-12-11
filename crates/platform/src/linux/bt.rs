//! Bluetooth for the control center (milestone 4, W2 owns this file): BlueZ on its own system-bus connection, off the
//! main thread with a 30 s timeout (V8): the adapter's power (rfkill-blocked is its own state), paired devices and
//! their Connect / Disconnect. Pairing is out: "pair…" runs `blueman-manager` if installed, else `bluetoothctl` in
//! kitty.
//!
//! The reader runs only while the panel is open, on the panel's own connection (closed with it): BlueZ's objects
//! once, then its `InterfacesAdded` / `InterfacesRemoved` / `PropertiesChanged`.

use super::{
    control::{CenterMsg, Note, installed, set_prop, short, val_bool, val_path, val_str},
    desk::DeskMsg,
};
use island_core::control::{Bluetooth, Device, DeviceKind, Link, Radio, adapter_radio, sort_devices};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{collections::HashMap, time::Duration};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type as MsgType,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const NAME: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
/// How long a Connect or Disconnect may take (a headset out of range takes its time to fail).
const OP_TIMEOUT: Duration = Duration::from_secs(30);

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<String, HashMap<String, Props>>;

/// Starts the `bluetooth` reader of open panel `epoch` on `conn` (the panel's own connection: closing it ends the
/// reader).
pub(super) fn follow(conn: Connection, tx: Sender<DeskMsg>, epoch: u64) {
    short("bluetooth", move || {
        if let Err(e) = run(&conn, &tx, epoch)
            && !conn.is_closed()
        {
            eprintln!("rusty-island: Bluetooth: {e}");
        }
    });
}

fn run(conn: &Connection, tx: &Sender<DeskMsg>, epoch: u64) -> zbus::Result<()> {
    let rule = MatchRule::builder().msg_type(MsgType::Signal).sender(NAME)?.build();
    let signals = MessageIterator::for_match_rule(rule, conn, Some(128))?;
    let mut objects = managed(conn);
    let mut last = view(objects.as_ref());
    if tx.send(DeskMsg::Center(CenterMsg::Bt(epoch, last.clone()))).is_err() {
        return Ok(());
    }
    for m in signals {
        let m = m?;
        let h = m.header();
        let member = h.member().map(|m| m.to_string()).unwrap_or_default();
        let path = h.path().map(|p| p.to_string()).unwrap_or_default();
        let objs = objects.get_or_insert_with(HashMap::new);
        match member.as_str() {
            "InterfacesAdded" => {
                if let Ok((p, ifaces)) = m.body().deserialize::<(OwnedObjectPath, HashMap<String, Props>)>() {
                    objs.entry(p.to_string()).or_default().extend(ifaces);
                }
            }
            "InterfacesRemoved" => {
                if let Ok((p, ifaces)) = m.body().deserialize::<(OwnedObjectPath, Vec<String>)>()
                    && let Some(o) = objs.get_mut(p.as_str())
                {
                    for i in ifaces {
                        o.remove(&i);
                    }
                    if o.is_empty() {
                        objs.remove(p.as_str());
                    }
                }
            }
            "PropertiesChanged" => {
                if let Ok((iface, changed, invalidated)) = m.body().deserialize::<(String, Props, Vec<String>)>()
                    && let Some(props) = objs.get_mut(&path).and_then(|o| o.get_mut(&iface))
                {
                    for k in invalidated {
                        props.remove(&k);
                    }
                    props.extend(changed);
                }
            }
            _ => continue,
        }
        let now = view(objects.as_ref());
        if now != last {
            if tx.send(DeskMsg::Center(CenterMsg::Bt(epoch, now.clone()))).is_err() {
                return Ok(());
            }
            last = now;
        }
    }
    Ok(())
}

/// BlueZ's objects (None: BlueZ is not there).
fn managed(conn: &Connection) -> Option<Objects> {
    let reply = conn.call_method(Some(NAME), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &()).ok()?;
    let objs: HashMap<OwnedObjectPath, HashMap<String, Props>> = reply.body().deserialize().ok()?;
    Some(objs.into_iter().map(|(p, i)| (p.to_string(), i)).collect())
}

/// The panel's view of `objects`: the first adapter (by path) and its paired devices.
fn view(objects: Option<&Objects>) -> Bluetooth {
    let Some(objects) = objects else { return Bluetooth { radio: Radio::Unavailable, ..Bluetooth::default() } };
    let mut adapters: Vec<(&String, &Props)> = objects.iter().filter_map(|(p, i)| i.get(ADAPTER).map(|a| (p, a))).collect();
    adapters.sort_by(|a, b| a.0.cmp(b.0));
    let Some((adapter, props)) = adapters.first() else { return Bluetooth { radio: Radio::Unavailable, ..Bluetooth::default() } };
    let powered = props.get("Powered").and_then(|v| val_bool(v)).unwrap_or(false);
    let radio = adapter_radio(props.get("PowerState").and_then(|v| val_str(v)).as_deref(), powered);
    let mut devices: Vec<Device> = objects
        .iter()
        .filter_map(|(path, i)| {
            let d = i.get(DEVICE)?;
            let paired = d.get("Paired").and_then(|v| val_bool(v)).unwrap_or(false) || d.get("Bonded").and_then(|v| val_bool(v)).unwrap_or(false);
            let mine = d.get("Adapter").and_then(|v| val_path(v)).is_none_or(|a| a == **adapter);
            (paired && mine).then(|| {
                let s = |k: &str| d.get(k).and_then(|v| val_str(v)).filter(|s| !s.trim().is_empty());
                Device {
                    path: path.clone(),
                    name: s("Alias").or_else(|| s("Name")).or_else(|| s("Address")).unwrap_or_default(),
                    kind: DeviceKind::of_icon(&s("Icon").unwrap_or_default()),
                    link: if radio == Radio::On && d.get("Connected").and_then(|v| val_bool(v)).unwrap_or(false) { Link::Connected } else { Link::Off },
                }
            })
        })
        .collect();
    sort_devices(&mut devices);
    Bluetooth { radio, adapter: Some((*adapter).clone()), devices }
}

/// Powers the adapter at `adapter` on or off, off the main thread; `unblock` lifts its rfkill block first
/// (`rfkill unblock bluetooth`, which the active session may do), then retries the power while BlueZ catches up.
pub(super) fn set_power(sys: Option<Connection>, adapter: Option<String>, on: bool, unblock: bool, tx: Sender<DeskMsg>) {
    let (Some(sys), Some(adapter)) = (sys, adapter) else { return };
    short("bt-power", move || {
        if unblock {
            let status = std::process::Command::new("rfkill").args(["unblock", "bluetooth"]).stdin(std::process::Stdio::null()).status();
            if !status.as_ref().is_ok_and(|s| s.success()) {
                let why = match status {
                    Ok(s) => format!("rfkill unblock bluetooth: {s}"),
                    Err(e) => format!("rfkill: {e}"),
                };
                let _ = tx.send(DeskMsg::Center(CenterMsg::Note(Note { slot: "control-bt", app: "Bluetooth", title: "Bluetooth".into(), body: why })));
                return;
            }
        }
        let mut last = None;
        for _ in 0..if unblock { 10 } else { 1 } {
            match set_prop(&sys, NAME, &adapter, ADAPTER, "Powered", Value::from(on)) {
                Ok(()) => return,
                Err(e) => last = Some(e),
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        if let Some(e) = last {
            eprintln!("rusty-island: Bluetooth power: {e}");
        }
    });
}

/// Connects (or disconnects) the device at `path` on a connection of its own with a 30 s timeout, off the main
/// thread; the outcome comes back as [`CenterMsg::Device`].
pub(super) fn device(path: String, connect: bool, tx: Sender<DeskMsg>) {
    short("bt-device", move || {
        let run = || -> zbus::Result<()> {
            let conn = zbus::blocking::connection::Builder::system()?.method_timeout(OP_TIMEOUT).build()?;
            conn.call_method(Some(NAME), path.as_str(), Some(DEVICE), if connect { "Connect" } else { "Disconnect" }, &())?;
            Ok(())
        };
        let error = run().err().map(|e| match e {
            zbus::Error::MethodError(_, Some(msg), _) => msg,
            e => e.to_string(),
        });
        let _ = tx.send(DeskMsg::Center(CenterMsg::Device { path, connect, error }));
    });
}

/// Opens a pairing tool: `blueman-manager` if installed, else `bluetoothctl` in kitty (through niri).
pub(super) fn pair_tool() {
    let argv = if installed("blueman-manager") { vec!["blueman-manager".into()] } else { vec!["kitty".into(), "bluetoothctl".into()] };
    super::niri::spawn_command(argv);
}

/// Shows the panel's own operations over BlueZ's view: `pending` (device path → connecting, disconnecting, failed)
/// counts while BlueZ still shows the device as it was.
pub(super) fn overlay(b: &mut Bluetooth, pending: &HashMap<String, Link>) {
    for d in &mut b.devices {
        match (pending.get(&d.path), d.link) {
            (Some(l @ (Link::Connecting | Link::Failed)), Link::Off) | (Some(l @ Link::Disconnecting), Link::Connected) => d.link = *l,
            _ => {}
        }
    }
    sort_devices(&mut b.devices);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, Value)]) -> Props {
        pairs.iter().map(|(k, v)| ((*k).to_string(), OwnedValue::try_from(v.try_clone().unwrap()).unwrap())).collect()
    }

    #[test]
    fn the_view_has_the_first_adapter_and_its_paired_devices() {
        assert_eq!(view(None).radio, Radio::Unavailable);
        assert_eq!(view(Some(&Objects::new())).radio, Radio::Unavailable, "no adapter");
        let mut objs = Objects::new();
        objs.insert(
            "/org/bluez/hci0".into(),
            HashMap::from([(ADAPTER.to_string(), props(&[("Powered", Value::from(false)), ("PowerState", Value::from("off-blocked"))]))]),
        );
        let dev = |name: &str, paired: bool, connected: bool, icon: &str| {
            HashMap::from([(
                DEVICE.to_string(),
                props(&[
                    ("Alias", Value::from(name)),
                    ("Paired", Value::from(paired)),
                    ("Connected", Value::from(connected)),
                    ("Icon", Value::from(icon)),
                    ("Adapter", Value::from(zbus::zvariant::ObjectPath::try_from("/org/bluez/hci0").unwrap())),
                ]),
            )])
        };
        objs.insert("/org/bluez/hci0/dev_1".into(), dev("Keys", true, false, "input-keyboard"));
        objs.insert("/org/bluez/hci0/dev_2".into(), dev("Buds", true, true, "audio-headset"));
        objs.insert("/org/bluez/hci0/dev_3".into(), dev("Stranger", false, false, "phone"));
        let v = view(Some(&objs));
        assert_eq!(v.radio, Radio::Blocked);
        assert_eq!(v.adapter.as_deref(), Some("/org/bluez/hci0"));
        assert_eq!(v.devices.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Buds", "Keys"], "unpaired out");
        assert!(v.devices.iter().all(|d| d.link == Link::Off), "nothing shows connected while the adapter is off");
        objs.get_mut("/org/bluez/hci0").unwrap().insert(ADAPTER.into(), props(&[("Powered", Value::from(true)), ("PowerState", Value::from("on"))]));
        let mut v = view(Some(&objs));
        assert_eq!((v.radio, v.devices[0].name.as_str(), v.devices[0].link, v.devices[0].kind), (Radio::On, "Buds", Link::Connected, DeviceKind::Headphones));
        let pending = HashMap::from([("/org/bluez/hci0/dev_1".to_string(), Link::Connecting), ("/org/bluez/hci0/dev_2".to_string(), Link::Connecting)]);
        overlay(&mut v, &pending);
        assert_eq!(v.devices.iter().map(|d| d.link).collect::<Vec<_>>(), [Link::Connected, Link::Connecting], "BlueZ's connected wins");
    }
}
