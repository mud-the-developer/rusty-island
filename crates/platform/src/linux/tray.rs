//! The bar's tray: owns `org.kde.StatusNotifierWatcher` (and is its only host), follows the registered
//! StatusNotifierItems and reads their `com.canonical.dbusmenu` menus.
//!
//! Signals only, no polling: the items' `New*` signals and `NameOwnerChanged` of names leaving the bus. Item
//! properties are read one by one (`Get`), so the pixmaps come typed and never as a tree of variants.

use super::{
    desk::{DeskMsg, ImeHint, TrayClick, TrayEvent},
    icons,
};
use island_core::{
    Icon,
    bar::{TrayItem, TrayKey},
    menu::{MenuItem, Toggle},
};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError, mpsc},
};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, fdo::DBusProxy},
    fdo::{RequestNameFlags, RequestNameReply},
    message::{Header, Type as MsgType},
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedObjectPath, Structure, Type, Value, as_value},
};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
/// Where an item registered by its bus name lives.
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const PROPS: &str = "org.freedesktop.DBus.Properties";
/// The fcitx5 item's `Id`: its icon changes with the input method (R4).
const FCITX: &str = "Fcitx";
/// At most this many items are followed; later ones are refused.
const MAX_ITEMS: usize = 32;
/// Tray icons are kept at most this big (px).
const ICON_PX: u32 = 64;
/// Pixmaps wider or taller than this are not converted at all.
const MAX_PIXMAP_SIDE: i32 = 1024;
/// Titles and menu labels are clipped to this many characters.
const TITLE_CHARS: usize = 64;
const LABEL_CHARS: usize = 80;
/// A menu keeps at most this many entries, nested at most this deep.
const MAX_MENU: usize = 256;
const MAX_DEPTH: usize = 4;
/// The properties a menu is read with.
const MENU_PROPS: [&str; 7] = ["type", "label", "enabled", "visible", "toggle-type", "toggle-state", "children-display"];

/// The menu paths of the items followed (None: the item has no menu), shared with the actions.
type Menus = Arc<Mutex<HashMap<TrayKey, Option<String>>>>;

/// A call on an item, run on the tray's call thread.
type Job = Box<dyn FnOnce() -> Result<(), String> + Send>;

/// The tray reader: the watcher and the items' calls.
#[derive(Debug)]
pub struct Tray {
    conn: Connection,
    tx: Sender<DeskMsg>,
    menus: Menus,
    /// The calls go out one by one, in order: a menu's `clicked` before its `closed`.
    jobs: mpsc::Sender<Job>,
}

/// Starts the tray on the session bus `conn`: takes `org.kde.StatusNotifierWatcher` (`RegisterStatusNotifierItem`,
/// `RegisterStatusNotifierHost`, `RegisteredStatusNotifierItems`, `IsStatusNotifierHostRegistered` = true,
/// `ProtocolVersion` = 0 and the signals), keys items by (sender, path) (R5), follows `NewIcon` / `NewTitle` /
/// `NewStatus` / `NewToolTip` and `NameOwnerChanged`, and sends [`DeskMsg::Tray`] (at most 32 items; `Passive` ones
/// removed). The Fcitx item's registration and its `NewIcon` / `NewToolTip` go to `ime` as [`ImeHint`]s (R4).
/// None when another process owns the watcher name (logged).
pub(super) fn start(conn: &zbus::blocking::Connection, tx: Sender<DeskMsg>, ime: mpsc::Sender<ImeHint>) -> Option<Tray> {
    let (etx, erx) = mpsc::channel();
    let registered = Arc::new(Mutex::new(Vec::new()));
    let watcher = Watcher { ev: etx.clone(), registered: registered.clone() };
    if let Err(e) = conn.object_server().at(WATCHER_PATH, watcher) {
        eprintln!("rusty-island: the tray watcher: {e}; no tray");
        return None;
    }
    let taken = match conn.request_name_with_flags(WATCHER, RequestNameFlags::DoNotQueue.into()) {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => None,
        Ok(_) | Err(zbus::Error::NameTaken) => {
            let owner = DBusProxy::new(conn).and_then(|d| Ok(d.get_name_owner(WATCHER.try_into()?)?.to_string()));
            Some(format!("{WATCHER} is owned by {}", owner.unwrap_or_else(|_| "another process".into())))
        }
        Err(e) => Some(format!("{WATCHER}: {e}")),
    };
    if let Some(why) = taken {
        eprintln!("rusty-island: {why}; no tray");
        let _ = conn.object_server().remove::<Watcher, _>(WATCHER_PATH);
        return None;
    }
    let emitter = match SignalEmitter::new(conn.inner(), WATCHER_PATH) {
        Ok(e) => e.into_owned(),
        Err(e) => {
            eprintln!("rusty-island: the tray watcher: {e}; no tray");
            return None;
        }
    };
    if let Err(e) = forward(conn, &etx) {
        eprintln!("rusty-island: tray signals: {e}; no tray");
        return None;
    }
    // items that started before the watcher register when a host appears; their calls wait in the channel
    if let Err(e) = zbus::block_on(Watcher::status_notifier_host_registered(&emitter)) {
        eprintln!("rusty-island: tray host signal: {e}");
    }
    let menus = Menus::default();
    let mut r = Reader { conn: conn.clone(), tx: tx.clone(), ime, emitter, registered, menus: menus.clone(), items: Vec::new(), full: false };
    if let Err(e) = std::thread::Builder::new().name("tray".into()).spawn(move || r.run(&erx)) {
        eprintln!("rusty-island: no tray thread: {e}");
        return None;
    }
    let (jobs, jrx) = mpsc::channel::<Job>();
    let calls = move || {
        for job in jrx {
            if let Err(e) = job() {
                eprintln!("rusty-island: tray: {e}");
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("tray-calls".into()).spawn(calls) {
        eprintln!("rusty-island: no tray thread: {e}");
        return None;
    }
    Some(Tray { conn: conn.clone(), tx, menus, jobs })
}

impl Tray {
    /// `Activate(x, y)` or `SecondaryActivate(x, y)` on item `key`, on the tray's call thread.
    pub fn activate(&self, key: &TrayKey, kind: TrayClick, x: i32, y: i32) {
        if self.menu_of(key).is_none() {
            return;
        }
        let method = match kind {
            TrayClick::Primary => "Activate",
            TrayClick::Secondary => "SecondaryActivate",
        };
        let (conn, key) = (self.conn.clone(), key.clone());
        self.queue(move || call(&conn, &key.service, &key.path, ITEM, method, &(x, y)));
    }

    /// Item `key`'s menu, on the tray's call thread: `AboutToShow(0)`, `Event(0, "opened")`, `GetLayout(0, -1, …)`
    /// (R15), sent as [`DeskMsg::TrayMenu`]; `ContextMenu(x, y)` instead when the item has no `Menu`.
    pub fn menu(&self, key: &TrayKey, x: i32, y: i32) {
        let Some(menu) = self.menu_of(key) else { return };
        let (conn, tx, key) = (self.conn.clone(), self.tx.clone(), key.clone());
        let Some(path) = menu else {
            self.queue(move || call(&conn, &key.service, &key.path, ITEM, "ContextMenu", &(x, y)));
            return;
        };
        self.queue(move || {
            let dest = key.service.as_str();
            // whether it wants an update is moot: the layout is read right after
            let _ = conn.call_method(Some(dest), path.as_str(), Some(MENU), "AboutToShow", &0i32);
            let _ = conn.call_method(Some(dest), path.as_str(), Some(MENU), "Event", &(0i32, "opened", Value::from(0i32), now()));
            let layout = || -> zbus::Result<Vec<MenuItem>> {
                let reply = conn.call_method(Some(dest), path.as_str(), Some(MENU), "GetLayout", &(0i32, -1i32, MENU_PROPS.as_slice()))?;
                let body = reply.body();
                let layout: Structure = body.deserialize()?;
                Ok(layout.fields().get(1).map(menu_items).unwrap_or_default())
            };
            // unread, the menu still comes back empty: the main thread then sends the "closed" that "opened" wants
            let (items, res) = match layout() {
                Ok(items) => (items, Ok(())),
                Err(e) => (Vec::new(), Err(format!("GetLayout on {dest}{path}: {e}"))),
            };
            let _ = tx.send(DeskMsg::TrayMenu(key, items));
            res
        });
    }

    /// `Event(id, "clicked")` on item `key`'s menu, on the tray's call thread.
    pub fn menu_event(&self, key: &TrayKey, id: i32) {
        self.menu_signal(key, id, "clicked");
    }

    /// `Event(0, "closed")` on item `key`'s menu (the popup closed), on the tray's call thread.
    pub fn menu_closed(&self, key: &TrayKey) {
        self.menu_signal(key, 0, "closed");
    }

    fn menu_signal(&self, key: &TrayKey, id: i32, event: &'static str) {
        let Some(Some(path)) = self.menu_of(key) else { return };
        let (conn, key) = (self.conn.clone(), key.clone());
        self.queue(move || call(&conn, &key.service, &path, MENU, "Event", &(id, event, Value::from(0i32), now())));
    }

    fn queue(&self, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    /// Item `key`'s menu path: None for an item not followed, Some(None) for one without a menu.
    fn menu_of(&self, key: &TrayKey) -> Option<Option<String>> {
        self.menus.lock().unwrap_or_else(PoisonError::into_inner).get(key).cloned()
    }
}

/// What the tray thread hears.
#[derive(Debug, PartialEq, Eq)]
enum Ev {
    /// `RegisterStatusNotifierItem`, already parsed (R5).
    Register(TrayKey),
    /// A signal of `org.kde.StatusNotifierItem`: its sender, path and member.
    Signal(String, String, String),
    /// A unique name left the bus.
    Gone(String),
}

/// `org.kde.StatusNotifierWatcher`.
struct Watcher {
    ev: mpsc::Sender<Ev>,
    /// `RegisteredStatusNotifierItems`: `<service><path>` of each item followed, kept by the tray thread.
    registered: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: &str, #[zbus(header)] header: Header<'_>) -> zbus::fdo::Result<()> {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let key = registration(&sender, service).ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("not a bus name or object path: {service:.64}")))?;
        let _ = self.ev.send(Ev::Register(key));
        Ok(())
    }

    /// The island is the only host; another one is acknowledged and otherwise ignored.
    async fn register_status_notifier_host(&self, service: &str, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let _ = service;
        let _ = Self::status_notifier_host_registered(&emitter).await;
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.registered.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(emitter: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(emitter: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// The item a `RegisterStatusNotifierItem(arg)` from `sender` names (R5): an object path is the sender's object; a
/// bus name is `/StatusNotifierItem` of that name (the sender itself for a well-known name, which it owns, so the item
/// is keyed by a unique name that `NameOwnerChanged` reports leaving). None when either part is malformed.
fn registration(sender: &str, arg: &str) -> Option<TrayKey> {
    let arg = arg.trim();
    let (service, path) = match arg {
        a if a.starts_with('/') => (sender, a),
        a if a.starts_with(':') => (a, ITEM_PATH),
        _ => (sender, ITEM_PATH),
    };
    zbus::names::UniqueName::try_from(service).ok()?;
    if arg.is_empty() || ObjectPath::try_from(path).is_err() || (!arg.starts_with('/') && zbus::names::BusName::try_from(arg).is_err()) {
        return None;
    }
    Some(TrayKey { service: service.to_string(), path: path.to_string() })
}

/// Two threads that hand the tray thread the items' signals and the names leaving the bus.
fn forward(conn: &Connection, etx: &mpsc::Sender<Ev>) -> zbus::Result<()> {
    let items = MatchRule::builder().msg_type(MsgType::Signal).interface(ITEM)?.build();
    let gone = MatchRule::builder()
        .msg_type(MsgType::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(2, "")?
        .build();
    let items = MessageIterator::for_match_rule(items, conn, Some(64))?;
    let gone = MessageIterator::for_match_rule(gone, conn, Some(64))?;
    let tx = etx.clone();
    std::thread::Builder::new().name("tray-signals".into()).spawn(move || {
        for m in items.flatten() {
            let h = m.header();
            let (Some(sender), Some(path), Some(member)) = (h.sender(), h.path(), h.member()) else { continue };
            if tx.send(Ev::Signal(sender.to_string(), path.to_string(), member.to_string())).is_err() {
                return;
            }
        }
    })?;
    let tx = etx.clone();
    std::thread::Builder::new().name("tray-names".into()).spawn(move || {
        for m in gone.flatten() {
            let Ok((name, _, new)) = m.body().deserialize::<(String, String, String)>() else { continue };
            if name.starts_with(':') && new.is_empty() && tx.send(Ev::Gone(name)).is_err() {
                return;
            }
        }
    })?;
    Ok(())
}

/// One item followed.
struct Item {
    key: TrayKey,
    /// Its `Id` is "Fcitx".
    fcitx: bool,
    /// What the bar shows of it now (None: hidden, being `Passive` or not read yet).
    shown: Option<TrayItem>,
}

/// The tray thread.
struct Reader {
    conn: Connection,
    tx: Sender<DeskMsg>,
    ime: mpsc::Sender<ImeHint>,
    emitter: SignalEmitter<'static>,
    registered: Arc<Mutex<Vec<String>>>,
    menus: Menus,
    items: Vec<Item>,
    /// The refusal of items past [`MAX_ITEMS`] was logged.
    full: bool,
}

impl Reader {
    fn run(&mut self, erx: &mpsc::Receiver<Ev>) {
        while let Ok(first) = erx.recv() {
            // a burst (fcitx5 sends NewIcon, NewToolTip and NewTitle together) is read once
            let mut dirty: Vec<TrayKey> = Vec::new();
            let mut hint = false;
            for ev in std::iter::once(first).chain(erx.try_iter()) {
                match ev {
                    Ev::Register(key) => {
                        if !dirty.contains(&key) {
                            dirty.push(key);
                        }
                    }
                    Ev::Signal(sender, path, member) => {
                        let Some(item) = self.items.iter().find(|i| i.key.service == sender && i.key.path == path) else { continue };
                        hint |= item.fcitx && matches!(member.as_str(), "NewIcon" | "NewToolTip");
                        if !dirty.contains(&item.key) {
                            dirty.push(item.key.clone());
                        }
                    }
                    Ev::Gone(name) => {
                        dirty.retain(|k| k.service != name);
                        if !self.gone(&name) {
                            return;
                        }
                    }
                }
            }
            for key in dirty {
                if !self.refresh(key) {
                    return;
                }
            }
            if hint {
                let _ = self.ime.send(ImeHint::Changed);
            }
        }
    }

    /// Reads item `key` again (a new one first registers); sends what changed. False when the main loop is gone.
    fn refresh(&mut self, key: TrayKey) -> bool {
        let known = self.items.iter().position(|i| i.key == key);
        if known.is_none() && self.items.len() >= MAX_ITEMS {
            if !std::mem::replace(&mut self.full, true) {
                eprintln!("rusty-island: the tray follows {MAX_ITEMS} items at most; {} refused", key.service);
            }
            return true;
        }
        let props = match Props::read(&self.conn, &key) {
            Ok(props) => props,
            // gone before it could be read, or no item at all
            Err(e) if not_there(&e) => return known.is_none_or(|i| self.drop_item(i)),
            // slow (a timeout while it is busy) or odd: it stays as shown and is read again on its next signal
            Err(_) => return true,
        };
        let i = known.unwrap_or_else(|| {
            let fcitx = props.id == FCITX;
            if fcitx {
                let _ = self.ime.send(ImeHint::Fcitx(true));
            }
            self.items.push(Item { key: key.clone(), fcitx, shown: None });
            self.signal(true, &key);
            self.items.len() - 1
        });
        self.menus.lock().unwrap_or_else(PoisonError::into_inner).insert(key.clone(), props.menu.clone());
        let item = &mut self.items[i];
        let next = on_bar(&props.status, item.fcitx).then(|| props.item(key, item.shown.as_ref().and_then(|s| s.icon.as_ref())));
        let msg = match (&item.shown, &next) {
            (Some(old), Some(new)) if same(old, new) => return true,
            (None, None) => return true,
            (Some(old), None) => TrayEvent::Remove(old.key.clone()),
            (_, Some(new)) => TrayEvent::Set(new.clone()),
        };
        item.shown = next;
        self.tx.send(DeskMsg::Tray(msg)).is_ok()
    }

    /// Every item of `name` went away. False when the main loop is gone.
    fn gone(&mut self, name: &str) -> bool {
        while let Some(i) = self.items.iter().position(|i| i.key.service == name) {
            if !self.drop_item(i) {
                return false;
            }
        }
        true
    }

    fn drop_item(&mut self, i: usize) -> bool {
        let item = self.items.remove(i);
        self.menus.lock().unwrap_or_else(PoisonError::into_inner).remove(&item.key);
        self.signal(false, &item.key);
        if item.fcitx && !self.items.iter().any(|i| i.fcitx) {
            let _ = self.ime.send(ImeHint::Fcitx(false));
        }
        item.shown.is_none() || self.tx.send(DeskMsg::Tray(TrayEvent::Remove(item.key))).is_ok()
    }

    /// Keeps `RegisteredStatusNotifierItems` and signals the item's registration (`on`) or its leaving.
    fn signal(&self, on: bool, key: &TrayKey) {
        let name = format!("{}{}", key.service, key.path);
        let mut list = self.registered.lock().unwrap_or_else(PoisonError::into_inner);
        list.retain(|n| *n != name);
        if on {
            list.push(name.clone());
        }
        drop(list);
        let r = if on {
            zbus::block_on(Watcher::status_notifier_item_registered(&self.emitter, &name))
        } else {
            zbus::block_on(Watcher::status_notifier_item_unregistered(&self.emitter, &name))
        };
        if let Err(e) = r {
            eprintln!("rusty-island: tray signal: {e}");
        }
    }
}

/// Whether the bar shows an item with this `Status`: not a `Passive` one, and not fcitx5's own (`fcitx`: its `Id` is
/// "Fcitx"), whose 한/EN the bar's IME item shows already. The Fcitx item is still followed for its [`ImeHint`]s.
fn on_bar(status: &str, fcitx: bool) -> bool {
    status != "Passive" && !fcitx
}

/// Whether the bar would show the same: an icon read again with the same pixels counts as the same.
fn same(a: &TrayItem, b: &TrayItem) -> bool {
    a.key == b.key && a.title == b.title && a.item_is_menu == b.item_is_menu && same_icon(a.icon.as_ref(), b.icon.as_ref())
}

fn same_icon(a: Option<&Icon>, b: Option<&Icon>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.w == b.w && a.h == b.h && a.rgba == b.rgba,
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// An item's properties as the bar needs them.
#[derive(Debug, Default)]
struct Props {
    id: String,
    title: String,
    status: String,
    icon_name: String,
    theme_path: String,
    pixmaps: Vec<(i32, i32, Vec<u8>)>,
    menu: Option<String>,
    item_is_menu: bool,
}

impl Props {
    /// Item `key`'s properties; Err when it does not answer for its `Status`.
    fn read(conn: &Connection, key: &TrayKey) -> zbus::Result<Self> {
        let status = try_get::<String>(conn, key, "Status")?;
        let menu = get::<OwnedObjectPath>(conn, key, "Menu").map(|p| p.to_string()).filter(|p| p != "/" && p != "/NO_DBUSMENU");
        Ok(Self {
            id: get(conn, key, "Id").unwrap_or_default(),
            title: get(conn, key, "Title").unwrap_or_default(),
            status,
            icon_name: get(conn, key, "IconName").unwrap_or_default(),
            theme_path: get(conn, key, "IconThemePath").unwrap_or_default(),
            pixmaps: get(conn, key, "IconPixmap").unwrap_or_default(),
            menu,
            item_is_menu: get(conn, key, "ItemIsMenu").unwrap_or(false),
        })
    }

    /// The bar's item: the title (else the `Id`), clipped; the icon from `IconPixmap`, else `IconName` (the item's
    /// `IconThemePath` first). `old`, the icon shown now, is kept when the pixels are the same.
    fn item(&self, key: TrayKey, old: Option<&Icon>) -> TrayItem {
        let title = if self.title.trim().is_empty() { &self.id } else { &self.title };
        let icon = pixmap_icon(&self.pixmaps, ICON_PX).or_else(|| icons::named(&self.icon_name, &self.theme_path, ICON_PX));
        let icon = match (old, icon) {
            (Some(old), Some(new)) if same_icon(Some(old), Some(&new)) => Some(old.clone()),
            (_, icon) => icon,
        };
        TrayItem { key, title: clip(title, TITLE_CHARS), icon, item_is_menu: self.item_is_menu }
    }
}

/// Property `name` of item `key`, typed; None when it is missing, of another type or the item does not answer.
fn get<T>(conn: &Connection, key: &TrayKey, name: &str) -> Option<T>
where
    T: Type + for<'de> zbus::export::serde::Deserialize<'de>,
{
    try_get(conn, key, name).ok()
}

/// Property `name` of item `key`, typed, or why not.
fn try_get<T>(conn: &Connection, key: &TrayKey, name: &str) -> zbus::Result<T>
where
    T: Type + for<'de> zbus::export::serde::Deserialize<'de>,
{
    let reply = conn.call_method(Some(key.service.as_str()), key.path.as_str(), Some(PROPS), "Get", &(ITEM, name))?;
    let body = reply.body();
    Ok(body.deserialize::<as_value::Deserialize<T>>()?.0)
}

/// Whether `e` says the item is not there (its name has no owner, or no item at its path); a timeout does not.
fn not_there(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::MethodError(name, ..) if matches!(
        name.as_str(),
        "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.DBus.Error.UnknownObject"
            | "org.freedesktop.DBus.Error.UnknownMethod"
    ))
}

/// The `IconPixmap` to show: the largest of at most `max` px, else the smallest (scaled down), as premultiplied RGBA.
/// Entries whose size and length do not add up are skipped.
fn pixmap_icon(pixmaps: &[(i32, i32, Vec<u8>)], max: u32) -> Option<Icon> {
    let fits = |p: &&(i32, i32, Vec<u8>)| {
        let (w, h, d) = &**p;
        (1..=MAX_PIXMAP_SIDE).contains(w) && (1..=MAX_PIXMAP_SIDE).contains(h) && d.len() == *w as usize * *h as usize * 4
    };
    let area = |p: &&(i32, i32, Vec<u8>)| p.0 * p.1;
    let ok = || pixmaps.iter().filter(fits);
    let (w, h, data) = ok().filter(|p| p.0.max(p.1) as u32 <= max).max_by_key(area).or_else(|| ok().min_by_key(area))?;
    icons::icon_of(*w as u32, *h as u32, argb_to_rgba(data), max)
}

/// ARGB32 in network byte order (A, R, G, B per pixel) as premultiplied RGBA.
fn argb_to_rgba(argb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(argb.len());
    for p in argb.as_chunks::<4>().0 {
        let a = p[0];
        let pre = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        out.extend_from_slice(&[pre(p[1]), pre(p[2]), pre(p[3]), a]);
    }
    out
}

/// The entries of a `GetLayout` layout `(ia{sv}av)`: the root's children, at most [`MAX_MENU`] in all, at most
/// [`MAX_DEPTH`] deep.
fn menu_items(layout: &Value) -> Vec<MenuItem> {
    let mut budget = MAX_MENU;
    children(layout, 0, &mut budget)
}

fn children(node: &Value, depth: usize, budget: &mut usize) -> Vec<MenuItem> {
    let Value::Structure(s) = unwrap(node) else { return Vec::new() };
    let Some(Value::Array(kids)) = s.fields().get(2).map(unwrap) else { return Vec::new() };
    kids.iter().filter_map(|k| menu_item(k, depth, budget)).collect()
}

/// One entry `(ia{sv}av)`: the dbusmenu defaults (enabled, visible, a standard item) where a property is missing.
fn menu_item(node: &Value, depth: usize, budget: &mut usize) -> Option<MenuItem> {
    if *budget == 0 {
        return None;
    }
    let Value::Structure(s) = unwrap(node) else { return None };
    let f = s.fields();
    let Some(Value::I32(id)) = f.first().map(unwrap) else { return None };
    *budget -= 1;
    let mut props: HashMap<String, &Value> = HashMap::new();
    if let Some(Value::Dict(d)) = f.get(1).map(unwrap) {
        for (k, v) in d.iter() {
            if let Value::Str(k) = unwrap(k)
                && MENU_PROPS.contains(&k.as_str())
            {
                props.insert(k.to_string(), unwrap(v));
            }
        }
    }
    let text = |k: &str| match props.get(k) {
        Some(Value::Str(s)) => Some(s.as_str()),
        _ => None,
    };
    let flag = |k: &str| match props.get(k) {
        Some(Value::Bool(b)) => *b,
        _ => true,
    };
    let separator = text("type") == Some("separator");
    let on = matches!(props.get("toggle-state"), Some(Value::I32(1)));
    let toggle = match text("toggle-type") {
        Some("checkmark") => Toggle::Check(on),
        Some("radio") => Toggle::Radio(on),
        _ => Toggle::None,
    };
    let label = if separator { String::new() } else { clip(&strip_mnemonics(text("label").unwrap_or_default()), LABEL_CHARS) };
    let children = if depth + 1 < MAX_DEPTH { children(node, depth + 1, budget) } else { Vec::new() };
    Some(MenuItem { id: *id, label, enabled: flag("enabled"), visible: flag("visible"), toggle, separator, children })
}

fn unwrap<'a>(v: &'a Value<'a>) -> &'a Value<'a> {
    match v {
        Value::Value(b) => unwrap(b),
        v => v,
    }
}

/// A dbusmenu label without its `_` mnemonic marks (`__` is a plain `_`).
fn strip_mnemonics(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '_' {
            out.extend(chars.next());
        } else {
            out.push(c);
        }
    }
    out
}

/// `s` on one line, at most `n` characters (the last one an ellipsis when cut).
fn clip(s: &str, n: usize) -> String {
    let s = s.trim();
    let mut out: String = s.chars().take(n).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if s.chars().nth(n).is_some() {
        out.pop();
        out.push('…');
    }
    out
}

/// The dbusmenu `Event` timestamp: seconds, as Qt sends them.
fn now() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32)
}

/// Calls `method` with `body`, its reply dropped.
fn call<B>(conn: &Connection, dest: &str, path: &str, iface: &str, method: &str, body: &B) -> Result<(), String>
where
    B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
{
    conn.call_method(Some(dest), path, Some(iface), method, body).map(drop).map_err(|e| format!("{method} on {dest}{path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{Array, Dict, Signature, StructureBuilder};

    fn key(service: &str, path: &str) -> Option<TrayKey> {
        Some(TrayKey { service: service.into(), path: path.into() })
    }

    #[test]
    fn registrations_name_a_path_of_the_sender_or_a_bus_name() {
        assert_eq!(registration(":1.42", "/org/ayatana/NotificationItem/nm"), key(":1.42", "/org/ayatana/NotificationItem/nm"), "a path");
        assert_eq!(registration(":1.42", ":1.42"), key(":1.42", "/StatusNotifierItem"), "fcitx5: its unique name");
        assert_eq!(registration(":1.42", ":1.7"), key(":1.7", "/StatusNotifierItem"), "another unique name");
        assert_eq!(registration(":1.42", "org.kde.StatusNotifierItem-1234-1"), key(":1.42", "/StatusNotifierItem"), "a well-known name: its owner");
        assert_eq!(registration(":1.42", ""), None);
        assert_eq!(registration(":1.42", "/bad//path"), None);
        assert_eq!(registration(":1.42", "not a name"), None);
        assert_eq!(registration("", "/StatusNotifierItem"), None, "no sender");
    }

    #[test]
    fn argb32_becomes_premultiplied_rgba_and_the_best_size_is_taken() {
        assert_eq!(argb_to_rgba(&[255, 10, 20, 30, 128, 255, 0, 255, 0, 9, 9, 9]), [10, 20, 30, 255, 128, 0, 128, 128, 0, 0, 0, 0]);
        let px = |w: i32, h: i32, a: u8| (w, h, [a, 255, 0, 0].repeat((w * h) as usize));
        let set = vec![px(16, 16, 255), px(48, 48, 255), px(128, 128, 255), (32, 32, vec![0; 7]), px(96, 32, 255)];
        let icon = pixmap_icon(&set, 64).unwrap();
        assert_eq!((icon.w, icon.h), (48, 48), "the largest within 64 px; bad entries skipped");
        assert_eq!(&icon.rgba[..4], &[255, 0, 0, 255]);
        let icon = pixmap_icon(&[px(256, 256, 255), px(128, 128, 255)], 64).unwrap();
        assert_eq!((icon.w, icon.h), (64, 64), "else the smallest, scaled down");
        assert!(pixmap_icon(&[(0, 0, vec![]), (2000, 1, vec![0; 8000])], 64).is_none());
    }

    /// A `(ia{sv}av)` dbusmenu node.
    fn node(id: i32, props: Vec<(&str, Value<'static>)>, kids: Vec<Value<'static>>) -> Value<'static> {
        let mut d = Dict::new(&Signature::Str, &Signature::Variant);
        for (k, v) in props {
            d.append(Value::from(k.to_string()), Value::Value(Box::new(v))).unwrap();
        }
        let mut a = Array::new(&Signature::Variant);
        for k in kids {
            a.append(Value::Value(Box::new(k))).unwrap();
        }
        Value::Structure(StructureBuilder::new().add_field(id).append_field(Value::Dict(d)).append_field(Value::Array(a)).build().unwrap())
    }

    #[test]
    fn a_get_layout_reply_like_fcitx5s_becomes_menu_items() {
        let s = |v: &str| Value::from(v.to_string());
        let radio = |id: i32, label: &str, on: bool| {
            node(id, vec![("label", s(label)), ("toggle-type", s("radio")), ("toggle-state", Value::I32(i32::from(on)))], vec![])
        };
        // fcitx5's /MenuBar: a submenu of input methods, a separator, toggles, a hidden entry, mnemonics
        let root = node(
            0,
            vec![("children-display", s("submenu"))],
            vec![
                node(
                    1,
                    vec![("label", s("_Group")), ("children-display", s("submenu"))],
                    vec![radio(10, "Hangul", true), radio(11, "Keyboard - English (US)", false)],
                ),
                node(2, vec![("type", s("separator"))], vec![]),
                node(3, vec![("label", s("_Configure")), ("enabled", Value::Bool(false))], vec![]),
                node(4, vec![("label", s("Virtual__Keyboard")), ("toggle-type", s("checkmark")), ("toggle-state", Value::I32(1))], vec![]),
                node(5, vec![("label", s("Hidden")), ("visible", Value::Bool(false))], vec![]),
                node(6, vec![("label", s(&"x".repeat(200)))], vec![]),
                node(7, vec![("label", s("_Restart")), ("icon-name", s("view-refresh"))], vec![]),
            ],
        );
        // through a real message, the way GetLayout's reply arrives: (u(ia{sv}av))
        let body = StructureBuilder::new().add_field(7u32).append_field(root).build().unwrap();
        let msg = zbus::Message::method_call("/MenuBar", "GetLayout").unwrap().build(&body).unwrap();
        let wire = msg.data().to_vec();
        assert!(wire.windows(13).any(|w| w == b"\x0bu(ia{sv}av)\0"), "two arguments on the wire, as a real reply");
        let reply = msg.body();
        let layout: Structure = reply.deserialize().unwrap();
        let items = menu_items(&layout.fields()[1]);

        let item = |id: i32, label: &str| MenuItem { id, label: label.into(), enabled: true, visible: true, ..MenuItem::default() };
        let group = MenuItem {
            children: vec![
                MenuItem { toggle: Toggle::Radio(true), ..item(10, "Hangul") },
                MenuItem { toggle: Toggle::Radio(false), ..item(11, "Keyboard - English (US)") },
            ],
            ..item(1, "Group")
        };
        let long = format!("{}…", "x".repeat(LABEL_CHARS - 1));
        assert_eq!(
            items,
            vec![
                group,
                MenuItem { separator: true, ..item(2, "") },
                MenuItem { enabled: false, ..item(3, "Configure") },
                MenuItem { toggle: Toggle::Check(true), ..item(4, "Virtual_Keyboard") },
                MenuItem { visible: false, ..item(5, "Hidden") },
                item(6, &long),
                item(7, "Restart"),
            ]
        );
    }

    #[test]
    fn menus_are_bounded_in_size_and_depth() {
        let mut deep = node(99, vec![], vec![]);
        for id in (1..10).rev() {
            deep = node(id, vec![], vec![deep]);
        }
        let items = menu_items(&node(0, vec![], vec![deep]));
        let mut depth = 0;
        let mut at = &items;
        while let Some(first) = at.first() {
            depth += 1;
            at = &first.children;
        }
        assert_eq!(depth, MAX_DEPTH);
        let wide = node(0, vec![], (1..1000).map(|id| node(id, vec![], vec![])).collect());
        assert_eq!(menu_items(&wide).len(), MAX_MENU);
        assert!(menu_items(&Value::I32(3)).is_empty());
    }

    #[test]
    fn the_fcitx_item_and_passive_ones_stay_off_the_bar() {
        assert!(on_bar("Active", false));
        assert!(on_bar("NeedsAttention", false));
        assert!(!on_bar("Passive", false));
        assert!(!on_bar("Active", true), "the IME item shows 한/EN already");
    }

    #[test]
    fn mnemonics_are_stripped_and_titles_clipped() {
        assert_eq!(strip_mnemonics("_File"), "File");
        assert_eq!(strip_mnemonics("a__b_"), "a_b");
        assert_eq!(clip("  one\ntwo ", 64), "one two");
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("abcd", 4), "abcd");
    }
}
