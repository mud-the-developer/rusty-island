//! The notification server: `org.freedesktop.Notifications` (spec 1.3) and the island's own control interface
//! `dev.mud.RustyIsland`, both on one session-bus connection.
//!
//! Actions other than `default` are kept by their senders but not shown: the island has no button row; a click on a
//! card invokes `default`. Notifications stay in the list until they are closed, cleared or expire (a positive
//! `expire_timeout`, not for critical ones); transient ones leave after their banner.

use super::{
    desk::{Control, DeskMsg, InjectNote, OsdKind, Reason, StartError},
    desktop,
    icons::{self, ImageData},
    notes::{self, Incoming, Store},
};
use island_core::Urgency;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    time::Instant,
};
use zbus::{
    blocking::{Connection, fdo::DBusProxy},
    export::serde::{self, Deserialize, de},
    fdo::{RequestNameFlags, RequestNameReply},
    object_server::SignalEmitter,
    zvariant::{Signature, Type},
};

pub const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
pub const CONTROL: &str = "dev.mud.RustyIsland";
const CONTROL_PATH: &str = "/dev/mud/RustyIsland";

/// Who owns `org.freedesktop.Notifications` now (unique name and pid when known), for `doctor` and `install`.
pub fn owner() -> Result<Option<String>, String> {
    let conn = Connection::session().map_err(|e| e.to_string())?;
    owner_on(&conn, NAME).map_err(|e| e.to_string())
}

/// The owner of `name` as "`:1.42` (pid 1234, mako)", or None when nobody owns it.
fn owner_on(conn: &Connection, name: &str) -> zbus::Result<Option<String>> {
    let dbus = DBusProxy::new(conn)?;
    let unique = match dbus.get_name_owner(name.try_into()?) {
        Ok(u) => u,
        Err(zbus::fdo::Error::NameHasNoOwner(_)) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let pid = dbus.get_connection_unix_process_id(unique.as_ref().into()).ok();
    let comm = pid.and_then(|p| std::fs::read_to_string(format!("/proc/{p}/comm")).ok());
    Ok(Some(match (pid, comm) {
        (Some(p), Some(c)) => format!("{unique} (pid {p}, {})", c.trim()),
        (Some(p), None) => format!("{unique} (pid {p})"),
        _ => unique.to_string(),
    }))
}

/// Sends the command-line control request to the running shell, rather than starting another instance.
pub fn control(c: Control) -> Result<(), String> {
    let conn = Connection::session().map_err(|e| e.to_string())?;
    let reply = match c {
        Control::Dismiss => conn.call_method(Some(CONTROL), CONTROL_PATH, Some(CONTROL), "Dismiss", &()),
        Control::Clear => conn.call_method(Some(CONTROL), CONTROL_PATH, Some(CONTROL), "Clear", &()),
        Control::Launcher => conn.call_method(Some(CONTROL), CONTROL_PATH, Some(CONTROL), "Launcher", &()),
        Control::Apps => conn.call_method(Some(CONTROL), CONTROL_PATH, Some(CONTROL), "Apps", &()),
        Control::Osd(kind) => conn.call_method(Some(CONTROL), CONTROL_PATH, Some(CONTROL), "Osd", &(kind.name(),)),
    };
    match reply {
        Ok(_) => Ok(()),
        Err(zbus::Error::MethodError(name, ..)) if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" => Err("rusty-island is not running".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// A signal to emit, in order, from the signal thread.
enum Signal {
    Closed(u32, Reason),
    Invoked(u32),
    Token(u32, String),
}

/// What the bus methods and the main thread share.
struct Shared {
    store: Mutex<Store>,
    /// The ids of the island's own notes, by [`InjectNote::slot`] (each replaces the last of its slot).
    injected: Mutex<HashMap<&'static str, u32>>,
    tx: Sender<DeskMsg>,
    signals: mpsc::Sender<Signal>,
    epoch: Instant,
}

impl Shared {
    /// The store's clock, in ms.
    fn now(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    /// Runs `f` on the store and sends the list it leaves. The list goes out under the lock, so lists from two
    /// threads arrive in the order they were made.
    fn change<R>(&self, f: impl FnOnce(&mut Store) -> R) -> R {
        let mut store = self.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let r = f(&mut store);
        let _ = self.tx.send(DeskMsg::Notes(store.view()));
        r
    }

    fn read<R>(&self, f: impl FnOnce(&Store) -> R) -> R {
        f(&self.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// Closes `id` for `reason`; signalled when it was there.
    fn close(&self, id: u32, reason: Reason) {
        let now = self.now();
        let mut store = self.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if store.close(id, reason, now).is_some() {
            let _ = self.tx.send(DeskMsg::Notes(store.view()));
            drop(store);
            let _ = self.signals.send(Signal::Closed(id, reason));
        }
    }
}

/// The running server, as the effects see it.
pub(super) struct Server {
    shared: Arc<Shared>,
}

impl Server {
    /// Serves both interfaces on `conn` and takes both names. [`StartError::NameTaken`] when another process owns
    /// either.
    pub(super) fn start(conn: &Connection, tx: Sender<DeskMsg>) -> Result<Self, StartError> {
        let bus = |e: zbus::Error| StartError::Bus(e.to_string());
        let (stx, srx) = mpsc::channel();
        let shared =
            Arc::new(Shared { store: Mutex::new(Store::default()), injected: Mutex::new(HashMap::new()), tx: tx.clone(), signals: stx, epoch: Instant::now() });
        conn.object_server().at(PATH, Notifications { shared: shared.clone() }).map_err(bus)?;
        conn.object_server().at(CONTROL_PATH, Island { tx }).map_err(bus)?;
        for name in [NAME, CONTROL] {
            match conn.request_name_with_flags(name, RequestNameFlags::DoNotQueue.into()) {
                Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {}
                // zbus reports "exists" as NameTaken; "in queue" cannot happen without queueing
                Ok(_) | Err(zbus::Error::NameTaken) => {
                    let owner = owner_on(conn, name).ok().flatten().unwrap_or_else(|| "another process".into());
                    return Err(StartError::NameTaken { owner: format!("{name}: {owner}") });
                }
                Err(e) => return Err(bus(e)),
            }
        }
        let emitter = SignalEmitter::new(conn.inner(), PATH).map_err(bus)?.into_owned();
        let run = move || {
            for s in srx {
                let r = match s {
                    Signal::Closed(id, reason) => zbus::block_on(Notifications::notification_closed(&emitter, id, reason as u32)),
                    Signal::Invoked(id) => zbus::block_on(Notifications::action_invoked(&emitter, id, "default")),
                    Signal::Token(id, token) => zbus::block_on(Notifications::activation_token(&emitter, id, &token)),
                };
                if let Err(e) = r {
                    eprintln!("rusty-island: notification signal: {e}");
                }
            }
        };
        std::thread::Builder::new().name("notify-signals".into()).spawn(run).map_err(|e| StartError::Bus(e.to_string()))?;
        Ok(Self { shared })
    }

    /// A card was clicked: the token, the default action, and niri focusing a window of the note's app.
    pub(super) fn open(&self, id: u64, token: Option<String>) {
        let Ok(id) = u32::try_from(id) else { return };
        let Some((default, names)) =
            self.shared.read(|s| s.get(id).map(|e| (e.default_action, [e.note.desktop_entry.clone().unwrap_or_default(), e.note.app.clone()].to_vec())))
        else {
            return;
        };
        if let Some(t) = token {
            let _ = self.shared.signals.send(Signal::Token(id, t));
        }
        if default {
            let _ = self.shared.signals.send(Signal::Invoked(id));
        }
        super::niri::focus_app(names);
    }

    pub(super) fn dismiss(&self, id: u64, reason: Reason) {
        if let Ok(id) = u32::try_from(id) {
            self.shared.close(id, reason);
        }
    }

    pub(super) fn is_transient(&self, id: u64) -> bool {
        u32::try_from(id).is_ok_and(|id| self.shared.read(|s| s.get(id).is_some_and(|e| e.transient)))
    }

    pub(super) fn desktop_entry(&self, id: u64) -> Option<String> {
        let id = u32::try_from(id).ok()?;
        self.shared.read(|s| s.get(id).and_then(|e| e.note.desktop_entry.clone()))
    }

    /// Puts the island's own note into the store, replacing the last one of its slot (it keeps that id while it is
    /// still there). No client hears of it: it has no sender.
    pub(super) fn inject(&self, n: InjectNote) {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let incoming = Incoming {
            app: notes::app(&n.app),
            title: notes::title(&n.title),
            body: notes::body(&n.body),
            transient: n.transient,
            urgency: n.urgency,
            expire_timeout: -1,
            at,
            ..Incoming::default()
        };
        let mut injected = self.shared.injected.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let replaces = injected.get(n.slot).copied().unwrap_or(0);
        let now = self.shared.now();
        let added = self.shared.change(|s| s.notify(replaces, incoming, now));
        injected.insert(n.slot, added.id);
        drop(injected);
        for id in added.dropped {
            let _ = self.shared.signals.send(Signal::Closed(id, Reason::Expired));
        }
    }
}

/// `org.freedesktop.Notifications`.
struct Notifications {
    shared: Arc<Shared>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["body", "body-markup", "actions", "icon-static", "persistence"]
    }

    #[zbus(out_args("name", "vendor", "version", "spec_version"))]
    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("rusty-island", "mud-the-developer", env!("CARGO_PKG_VERSION"), "1.3")
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, Hint>,
        expire_timeout: i32,
    ) -> u32 {
        // decoded before the store is locked: pictures may take a moment
        let n = incoming(app_name, &app_icon, summary, body, &actions, hints, expire_timeout);
        let now = self.shared.now();
        let added = self.shared.change(|s| {
            let added = s.notify(replaces_id, n, now);
            if let Some(after_ms) = added.expire_after_ms {
                let _ = self.shared.tx.send(DeskMsg::Expire { id: u64::from(added.id), after_ms });
            }
            added
        });
        for id in added.dropped {
            let _ = self.shared.signals.send(Signal::Closed(id, Reason::Expired));
        }
        added.id
    }

    fn close_notification(&self, id: u32) {
        self.shared.close(id, Reason::Closed);
    }

    #[zbus(signal)]
    async fn notification_closed(emitter: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action_key: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(emitter: &SignalEmitter<'_>, id: u32, activation_token: &str) -> zbus::Result<()>;
}

/// `dev.mud.RustyIsland`: shell controls carried out by the main thread.
struct Island {
    tx: Sender<DeskMsg>,
}

#[zbus::interface(name = "dev.mud.RustyIsland")]
impl Island {
    /// Closes the newest notification.
    fn dismiss(&self) {
        let _ = self.tx.send(DeskMsg::Control(Control::Dismiss));
    }

    /// Closes every notification.
    fn clear(&self) {
        let _ = self.tx.send(DeskMsg::Control(Control::Clear));
    }

    /// Opens or closes the launcher (`rusty-island launcher`, the niri bind).
    fn launcher(&self) {
        let _ = self.tx.send(DeskMsg::Control(Control::Launcher));
    }

    /// Opens or closes the app drawer (`rusty-island apps`).
    fn apps(&self) {
        let _ = self.tx.send(DeskMsg::Control(Control::Apps));
    }

    /// Shows the OSD of `kind` ("volume" or "brightness") with the level read again (`rusty-island osd`).
    fn osd(&self, kind: &str) -> zbus::fdo::Result<()> {
        let kind = OsdKind::parse(kind).ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("no OSD {kind:?}: volume or brightness")))?;
        let _ = self.tx.send(DeskMsg::Control(Control::Osd(kind)));
        Ok(())
    }
}

/// A `Notify` call made into a note: hints read, the picture decoded, the app named.
fn incoming(
    app_name: String,
    app_icon: &str,
    summary: String,
    body: String,
    actions: &[String],
    mut hints: HashMap<String, Hint>,
    expire_timeout: i32,
) -> Incoming {
    // a desktop id is a file name: anything longer than one, or with a slash, is no desktop id
    let desktop_entry = hints
        .get("desktop-entry")
        .and_then(Hint::text)
        .map(|d| d.trim_end_matches(".desktop"))
        .filter(|d| !d.is_empty() && d.len() <= 255 && !d.contains('/'))
        .map(str::to_string);
    let entry = desktop_entry.as_deref().and_then(desktop::entry);
    let image = ["image-data", "image_data", "icon_data"].iter().find_map(|k| match hints.remove(*k) {
        Some(Hint::Image(d)) => Some(d),
        _ => None,
    });
    let path = ["image-path", "image_path"].iter().find_map(|k| hints.get(*k).and_then(Hint::text)).filter(|p| !p.is_empty());
    let icon = match (image, path) {
        (Some(d), _) => icons::from_image_data(&d, icons::NOTE),
        (None, Some(p)) => icons::lookup(p, icons::NOTE),
        (None, None) => None,
    }
    .or_else(|| icons::lookup(app_icon, icons::NOTE))
    .or_else(|| entry.as_ref().and_then(|e| e.icon.as_deref()).and_then(|i| icons::lookup(i, icons::NOTE)));
    let app =
        if app_name.trim().is_empty() { entry.as_ref().and_then(|e| e.name.clone()).or_else(|| desktop_entry.clone()).unwrap_or_default() } else { app_name };
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    Incoming {
        app: notes::app(&app),
        title: notes::title(&summary),
        body: notes::body(&body),
        icon,
        desktop_entry,
        default_action: actions.iter().step_by(2).any(|k| k == "default"),
        transient: hints.get("transient").is_some_and(Hint::truthy),
        urgency: match hints.get("urgency") {
            Some(Hint::Int(0)) => Urgency::Low,
            Some(Hint::Int(2)) => Urgency::Critical,
            _ => Urgency::Normal,
        },
        expire_timeout,
        at,
    }
}

/// A hint's value: only the kinds the island reads are kept; anything else is skipped without being decoded.
#[derive(Debug)]
enum Hint {
    Image(ImageData),
    Text(String),
    Bool(bool),
    Int(i64),
    Other,
}

impl Hint {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s),
            _ => None,
        }
    }

    fn truthy(&self) -> bool {
        matches!(self, Self::Bool(true)) || matches!(self, Self::Int(n) if *n != 0)
    }
}

impl Type for Hint {
    const SIGNATURE: &'static Signature = &Signature::Variant;
}

impl<'de> Deserialize<'de> for Hint {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(HintVisitor)
    }
}

/// Reads a variant as its signature, then its value as the matching Rust type: `image-data` straight into bytes
/// instead of a tree of D-Bus values.
struct HintVisitor;

impl<'de> de::Visitor<'de> for HintVisitor {
    type Value = Hint;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a notification hint (a variant)")
    }

    fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Hint, A::Error> {
        let sig: Signature = seq.next_element()?.ok_or_else(|| de::Error::custom("no signature"))?;
        let missing = || de::Error::custom("no value");
        Ok(match sig {
            Signature::Str => Hint::Text(seq.next_element()?.ok_or_else(missing)?),
            Signature::Bool => Hint::Bool(seq.next_element()?.ok_or_else(missing)?),
            Signature::U8 => Hint::Int(seq.next_element::<u8>()?.ok_or_else(missing)?.into()),
            Signature::I32 => Hint::Int(seq.next_element::<i32>()?.ok_or_else(missing)?.into()),
            Signature::U32 => Hint::Int(seq.next_element::<u32>()?.ok_or_else(missing)?.into()),
            Signature::I64 => Hint::Int(seq.next_element::<i64>()?.ok_or_else(missing)?),
            _ if sig == *IMAGE => {
                let (w, h, rowstride, alpha, bits, channels, data): (i32, i32, i32, bool, i32, i32, Vec<u8>) = seq.next_element()?.ok_or_else(missing)?;
                Hint::Image(ImageData { w, h, rowstride, alpha, bits, channels, data })
            }
            _ => {
                seq.next_element::<de::IgnoredAny>()?;
                Hint::Other
            }
        })
    }
}

/// `(iiibiiay)`.
static IMAGE: std::sync::LazyLock<Signature> = std::sync::LazyLock::new(|| <(i32, i32, i32, bool, i32, i32, Vec<u8>) as Type>::SIGNATURE.clone());

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{self, Value, serialized::Context, to_bytes};

    #[test]
    fn apps_control_dispatches_the_drawer_toggle_to_the_main_thread() {
        let (tx, rx) = smithay_client_toolkit::reexports::calloop::channel::channel();
        let interface = Island { tx };
        interface.apps();
        assert!(matches!(rx.try_recv(), Ok(DeskMsg::Control(Control::Apps))));
    }

    /// `hints` sent through D-Bus wire encoding and read back as the server reads them.
    fn wire(hints: HashMap<&str, Value>) -> HashMap<String, Hint> {
        let ctxt = Context::new_dbus(zvariant::LE, 0);
        let bytes = to_bytes(ctxt, &hints).unwrap();
        bytes.deserialize::<HashMap<String, Hint>>().unwrap().0
    }

    #[test]
    fn hints_are_read_from_the_wire() {
        let mut h: HashMap<&str, Value> = HashMap::new();
        h.insert("image-data", Value::from((2i32, 1i32, 8i32, true, 8i32, 4i32, vec![255u8, 0, 0, 255, 0, 0, 255, 128])));
        h.insert("desktop-entry", Value::from("ri-no-such-app.desktop"));
        h.insert("urgency", Value::from(2u8));
        h.insert("transient", Value::from(true));
        h.insert("x-other", Value::from(vec![1u32, 2, 3]));
        h.insert("sender-pid", Value::from(42i64));
        let hints = wire(h);
        let Some(Hint::Image(img)) = hints.get("image-data") else { panic!("{hints:?}") };
        assert_eq!((img.w, img.h, img.rowstride, img.alpha, img.channels, img.data.len()), (2, 1, 8, true, 4, 8));
        assert!(matches!(hints.get("x-other"), Some(Hint::Other)));
        assert!(matches!(hints.get("sender-pid"), Some(Hint::Int(42))));
        let n = incoming(String::new(), "", "s".into(), "<b>b</b>".into(), &["default".into(), "Open".into()], hints, 3_000);
        assert_eq!(n.desktop_entry.as_deref(), Some("ri-no-such-app"));
        assert_eq!(n.app, "ri-no-such-app", "no app name and no .desktop file: the entry's id");
        assert!(n.default_action && n.transient);
        assert_eq!(n.urgency, Urgency::Critical);
        assert_eq!(n.icon.map(|i| (i.w, i.h)), Some((2, 1)));
    }

    #[test]
    fn a_default_action_is_a_key_not_a_label() {
        let n = incoming("app".into(), "", "s".into(), String::new(), &["open".into(), "default".into()], HashMap::new(), -1);
        assert!(!n.default_action);
        assert!(!n.transient);
        assert_eq!(n.urgency, Urgency::Normal);
        assert_eq!(n.app, "app");
    }

    #[test]
    fn client_strings_are_bounded_and_odd_desktop_ids_dropped() {
        let entry = |id: String| {
            let hints = HashMap::from([("desktop-entry".to_string(), Hint::Text(id))]);
            incoming("a".repeat(10_000), "", "<b>s</b>".into(), "<i>b</i> &amp; c".into(), &[], hints, -1)
        };
        let n = entry("../../etc/x".into());
        assert_eq!(n.desktop_entry, None, "a slash is no desktop id");
        assert_eq!((n.app.chars().count(), n.title.as_str(), n.body.as_str()), (101, "<b>s</b>", "b & c"), "the summary is not markup");
        assert_eq!(entry("x".repeat(256)).desktop_entry, None, "longer than a file name");
        assert_eq!(entry("x".repeat(255)).desktop_entry.map(|d| d.len()), Some(255));
    }
}
