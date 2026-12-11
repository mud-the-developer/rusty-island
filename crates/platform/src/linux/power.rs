//! The bar's battery: UPower's `DisplayDevice` on the system bus. Signal-driven, never polled.

use super::desk::DeskMsg;
use island_core::bar::Battery;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type as MsgType,
    zvariant::{OwnedValue, Value},
};

const NAME: &str = "org.freedesktop.UPower";
const PATH: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const DEVICE: &str = "org.freedesktop.UPower.Device";
const PROPS: &str = "org.freedesktop.DBus.Properties";

/// Starts the `power` thread: reads `/org/freedesktop/UPower/devices/DisplayDevice` (`Percentage`, `State`,
/// `IsPresent`) on `sys` and follows its `PropertiesChanged`, sending [`DeskMsg::Power`] when the battery changes
/// (None: no battery, or UPower absent). `sys` is shared with the NetworkManager reader.
pub(super) fn spawn(sys: Connection, tx: Sender<DeskMsg>) {
    let run = move || {
        if let Err(e) = follow(&sys, &tx) {
            eprintln!("rusty-island: UPower: {e}");
        }
    };
    if let Err(e) = std::thread::Builder::new().name("power".into()).spawn(run) {
        eprintln!("rusty-island: no power thread: {e}");
    }
}

/// Reads the device, then follows its changes until the main loop is gone.
fn follow(sys: &Connection, tx: &Sender<DeskMsg>) -> zbus::Result<()> {
    let rule = MatchRule::builder().msg_type(MsgType::Signal).sender(NAME)?.path(PATH)?.interface(PROPS)?.member("PropertiesChanged")?.arg(0, DEVICE)?.build();
    // subscribed before the first read: no change falls in between
    let signals = MessageIterator::for_match_rule(rule, sys, Some(16))?;
    let mut props = get_all(sys).unwrap_or_default();
    let mut last = battery(&props);
    if tx.send(DeskMsg::Power(last)).is_err() {
        return Ok(());
    }
    for m in signals {
        let Ok((_, changed, invalidated)) = m?.body().deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>() else { continue };
        // a partial change on top of nothing (UPower came after the first read): read it whole
        if invalidated.is_empty() && !props.is_empty() {
            props.extend(changed);
        } else {
            props = get_all(sys).unwrap_or_default();
        }
        let now = battery(&props);
        if now != last {
            if tx.send(DeskMsg::Power(now)).is_err() {
                return Ok(());
            }
            last = now;
        }
    }
    Ok(())
}

/// Every property of the display device (an error: UPower absent).
fn get_all(sys: &Connection) -> zbus::Result<HashMap<String, OwnedValue>> {
    sys.call_method(Some(NAME), PATH, Some(PROPS), "GetAll", &DEVICE)?.body().deserialize()
}

/// The battery the properties describe; None when there is none (`IsPresent` false or missing).
fn battery(props: &HashMap<String, OwnedValue>) -> Option<Battery> {
    let present = matches!(props.get("IsPresent").map(|v| &**v), Some(Value::Bool(true)));
    let pct = match props.get("Percentage").map(|v| &**v) {
        Some(Value::F64(p)) => *p,
        _ => 0.0,
    };
    let state = match props.get("State").map(|v| &**v) {
        Some(Value::U32(s)) => *s,
        _ => 0,
    };
    map(present, pct, state)
}

/// UPower's `IsPresent`, `Percentage` and `State` (1 charging, 4 fully charged, 5 pending charge) as the bar's battery.
fn map(present: bool, pct: f64, state: u32) -> Option<Battery> {
    if !present {
        return None;
    }
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=100 first")]
    let pct = if pct.is_finite() { pct.round().clamp(0.0, 100.0) as u8 } else { 0 };
    Some(Battery { pct, charging: state == 1, full: state == 4, plugged: matches!(state, 1 | 4 | 5) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upower_states_map_to_the_battery() {
        assert_eq!(map(true, 57.4, 2), Some(Battery { pct: 57, charging: false, full: false, plugged: false }), "discharging");
        assert_eq!(map(true, 80.5, 1), Some(Battery { pct: 81, charging: true, full: false, plugged: true }), "charging");
        assert_eq!(map(true, 100.0, 4), Some(Battery { pct: 100, charging: false, full: true, plugged: true }), "fully charged");
        assert_eq!(map(true, 99.0, 5).map(|b| (b.charging, b.full, b.plugged)), Some((false, false, true)), "pending charge: on the charger");
        assert_eq!(map(true, 99.0, 6).map(|b| b.plugged), Some(false), "pending discharge");
        assert_eq!(map(true, 140.0, 0).map(|b| b.pct), Some(100));
        assert_eq!(map(true, f64::NAN, 0).map(|b| b.pct), Some(0));
        assert_eq!(map(false, 50.0, 2), None, "no battery");
    }

    #[test]
    fn properties_are_read_by_their_types() {
        let mut p: HashMap<String, OwnedValue> = HashMap::new();
        assert_eq!(battery(&p), None, "UPower absent");
        p.insert("IsPresent".into(), Value::Bool(true).try_into().unwrap());
        p.insert("Percentage".into(), Value::F64(42.0).try_into().unwrap());
        p.insert("State".into(), Value::U32(1).try_into().unwrap());
        assert_eq!(battery(&p), Some(Battery { pct: 42, charging: true, full: false, plugged: true }));
    }
}
