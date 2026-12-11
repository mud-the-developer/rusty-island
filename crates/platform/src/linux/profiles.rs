//! Power profiles for the control center and the launcher (milestone 4, W2 owns this file):
//! `org.freedesktop.UPower.PowerProfiles` (served by tuned-ppd): the `Profiles` and `ActiveProfile` properties (V8).
//! The reader runs only while the panel is open, on the panel's own connection; setting a profile uses the desk's.

use super::{
    control::{CenterMsg, get_all, set_prop, short, val_str},
    desk::DeskMsg,
};
use island_core::control::Profile;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type as MsgType,
    zvariant::{OwnedValue, Value},
};

const NAME: &str = "org.freedesktop.UPower.PowerProfiles";
const PATH: &str = "/org/freedesktop/UPower/PowerProfiles";
const IFACE: &str = "org.freedesktop.UPower.PowerProfiles";

/// Sets `ActiveProfile` to `p` on the system bus `sys`, off the main thread.
pub(super) fn set(sys: Option<zbus::blocking::Connection>, p: Profile) {
    let Some(sys) = sys else { return };
    short("power-profile", move || {
        if let Err(e) = set_prop(&sys, NAME, PATH, IFACE, "ActiveProfile", Value::from(p.id())) {
            eprintln!("rusty-island: power profile {}: {e}", p.id());
        }
    });
}

/// Starts the `profiles` reader of open panel `epoch` on `conn` (the panel's own connection: closing it ends the
/// reader). It sends the offered profiles (none: no daemon) and the active one, then every change.
pub(super) fn follow(conn: Connection, tx: Sender<DeskMsg>, epoch: u64) {
    short("profiles", move || {
        if let Err(e) = run(&conn, &tx, epoch)
            && !conn.is_closed()
        {
            eprintln!("rusty-island: power profiles: {e}");
        }
    });
}

fn run(conn: &Connection, tx: &Sender<DeskMsg>, epoch: u64) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(MsgType::Signal)
        .sender(NAME)?
        .path(PATH)?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .arg(0, IFACE)?
        .build();
    let signals = MessageIterator::for_match_rule(rule, conn, Some(16))?;
    let mut props = get_all(conn, NAME, PATH, IFACE).unwrap_or_default();
    let mut last = read(&props);
    if tx.send(DeskMsg::Center(CenterMsg::Profiles(epoch, last.0.clone(), last.1))).is_err() {
        return Ok(());
    }
    for m in signals {
        let Ok((_, changed, invalidated)) = m?.body().deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>() else { continue };
        if invalidated.is_empty() && !props.is_empty() {
            props.extend(changed);
        } else {
            props = get_all(conn, NAME, PATH, IFACE).unwrap_or_default();
        }
        let now = read(&props);
        if now != last {
            if tx.send(DeskMsg::Center(CenterMsg::Profiles(epoch, now.0.clone(), now.1))).is_err() {
                return Ok(());
            }
            last = now;
        }
    }
    Ok(())
}

/// The offered profiles in the panel's order (the ones this island knows), and the active one.
fn read(props: &HashMap<String, OwnedValue>) -> (Vec<Profile>, Option<Profile>) {
    let offered: Vec<String> = match props.get("Profiles").map(|v| &**v) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|p| match p {
                Value::Dict(d) => d.get::<&str, Value>(&"Profile").ok().flatten().and_then(|v| val_str(&v)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let list = Profile::ALL.into_iter().filter(|p| offered.iter().any(|o| o == p.id())).collect();
    let active = props.get("ActiveProfile").and_then(|v| val_str(v)).and_then(|s| Profile::from_id(&s));
    (list, active)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{Array, Dict, Signature};

    #[test]
    fn offered_profiles_come_in_the_panels_order() {
        let sig = Signature::try_from("a{sv}").unwrap();
        let mut arr = Array::new(&sig);
        for id in ["performance", "balanced", "power-saver", "turbo"] {
            let mut d = Dict::new(&Signature::Str, &Signature::Variant);
            d.add("Profile", Value::from(id)).unwrap();
            d.add("Driver", Value::from("tuned")).unwrap();
            arr.append(Value::Dict(d)).unwrap();
        }
        let props = HashMap::from([
            ("Profiles".to_string(), OwnedValue::try_from(Value::Array(arr)).unwrap()),
            ("ActiveProfile".to_string(), OwnedValue::try_from(Value::from("balanced")).unwrap()),
        ]);
        assert_eq!(read(&props), (Profile::ALL.to_vec(), Some(Profile::Balanced)));
        assert_eq!(read(&HashMap::new()), (vec![], None), "no daemon");
    }
}
