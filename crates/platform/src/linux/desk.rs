//! What the island, the bar and the dock show on Linux and how their effects reach the desktop: the contract between
//! the Wayland side (`mod.rs`, the main thread) and the readers (niri, the notification server, MPRIS, and for the bar
//! UPower, NetworkManager, PipeWire, fcitx5, the tray, the clock and the UE dashboard), which run on their own threads
//! and send [`DeskMsg`] into the main loop's channel. The main thread folds them into a [`Desk`] and hands the island
//! a [`Snapshot`], the bar a [`BarState`] and the dock its [`DockItem`]s; effects go back out through [`DeskCtl`],
//! which never blocks.
//!
//! Milestone 4 adds the slices' messages and actions (the variants and methods are frozen; each slice's own message
//! enum lives in its own file): W1 activities and 5G, W2 the control center, W3 the dock, W4 the launcher.

use island_core::{
    Media, Note, Snapshot, Urgency,
    bar::{BarState, Battery, Cell, Ime, LocalTime, Net, TrayItem, TrayKey, Ue, Volume, Workspace},
    config::Config,
    control::Profile,
    dock::{self, AppLook, Badges, DockItem, NiriWindow},
    menu::MenuItem,
};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;

/// A message from a reader thread to the main thread.
#[derive(Debug, Clone)]
pub enum DeskMsg {
    /// niri's state changed (workspaces of every output, the focused window).
    Niri(NiriState),
    /// The notification list changed: the store's view, newest first, pictures already decoded.
    Notes(Vec<Note>),
    /// The chosen MPRIS player's song changed (None: no player).
    Media(Option<Media>),
    /// Notification `id` expires in `after_ms` from now; the main thread closes it then (reason [`Reason::Expired`]).
    Expire { id: u64, after_ms: u64 },
    /// The shell's command-line control interface was called.
    Control(Control),
    /// UPower's battery changed (None: no battery, or UPower absent). From `power.rs`.
    Power(Option<Battery>),
    /// The Wi-Fi link changed (None: NetworkManager absent or no Wi-Fi device). From `net.rs`.
    Net(Option<Net>),
    /// The visible cellular modem changed (None: absent or off). From `modem.rs`.
    Cell(Option<Cell>),
    /// The default sink's volume or mute changed (None: no sink, or pactl/wpctl absent). From `audio.rs`.
    Audio(Option<Volume>),
    /// fcitx5's input method changed (None: fcitx5 absent). From `ime.rs`.
    Ime(Option<Ime>),
    /// A new minute began. From `clock.rs`.
    Clock(LocalTime),
    /// The UE dashboard's status changed (None: unreachable or empty). From `uesse.rs`.
    Ue(Option<Ue>),
    /// A tray item came, changed or went. From `tray.rs`.
    Tray(TrayEvent),
    /// The menu [`DeskCtl::tray_menu`] asked for, read. Not a part: the main thread opens the popup with it.
    TrayMenu(TrayKey, Vec<MenuItem>),
    /// niri's windows (every output) and the focused one, when either changed. From `niri.rs`.
    Windows(Vec<NiriWindow>, Option<u64>),
    /// Names and icons for the dock that [`DeskCtl::request_dock_icons`] asked for at the px it carries. From
    /// `desktop.rs`.
    DockIcons(u32, Vec<AppLook>),
    /// The backlight's level in % of `max_brightness` (None: no backlight). From `backlight.rs` (W1); the OSD and the
    /// control center's slider follow it.
    Brightness(Option<u8>),
    /// W1's readers (camera, microphone, the 5G stream): handled by `activity.rs`.
    Activity(super::activity::ActivityMsg),
    /// W2's readers (Wi-Fi, Bluetooth, power profiles): handled by `control.rs`.
    Center(super::control::CenterMsg),
    /// W3's replies (the pins file written): handled by `dockpanel.rs`.
    Dock(super::dockpanel::DockMsg),
    /// W4's readers (apps, clipboard, SSH hosts, history): handled by `launcher.rs`.
    Launcher(super::launcher::LauncherMsg),
    /// The installed apps and icons read for the drawer.
    Drawer(super::drawer::DrawerMsg),
    /// The password prompt's answer for Wi-Fi network `ssid` (None: cancelled). Sent by `prompt.rs` (W4) for
    /// `App::ask_password`; handled by `control.rs` (W2).
    Password { ssid: String, psk: Option<super::prompt::Secret> },
    /// A notification the island makes itself (the 5G notes, a failed UE action): into the store.
    Inject(InjectNote),
}

/// A notification the island makes itself: it goes into the store as a `Notify` call from `app` would, replacing the
/// last one injected under the same `slot` (one per category), and follows do not disturb like any other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InjectNote {
    pub slot: &'static str,
    pub app: String,
    pub title: String,
    pub body: String,
    pub urgency: Urgency,
    /// Dropped from the list once its banner has been shown.
    pub transient: bool,
}

/// A tray change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEvent {
    /// An item registered (added at the end) or changed (replaced in place), by its key.
    Set(TrayItem),
    /// The item went away (its owner left the bus, or it became `Passive`).
    Remove(TrayKey),
    /// The tray is gone (the watcher lost its name): every item goes.
    Clear,
}

/// What the ime reader hears from the tray reader (R4), through the [`std::sync::mpsc::Sender`] that
/// [`super::ime::Ime::hint`] gives out: fcitx5 has no change signal of its own, but its tray item has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeHint {
    /// The Fcitx tray item (`Id` "Fcitx") sent `NewIcon` or `NewToolTip`: read `CurrentInputMethod` now.
    Changed,
    /// The Fcitx tray item registered (true) or went away (false). The 10 s poll runs only while there is none.
    Fcitx(bool),
}

/// The volume item's actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeOp {
    ToggleMute,
    /// +5 % (capped at 100 %).
    Up,
    /// −5 %.
    Down,
    /// This many % (capped at 100 %): the control center's slider.
    Set(u8),
}

/// Which tray click [`DeskCtl::tray_activate`] carries out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayClick {
    /// Left: `Activate(x, y)`.
    Primary,
    /// Middle: `SecondaryActivate(x, y)`.
    Secondary,
}

/// Which of the main thread's views a [`DeskMsg`] may have changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changed {
    /// [`Desk::snapshot`].
    pub island: bool,
    /// [`Desk::bar`].
    pub bar: bool,
    /// [`Desk::dock`].
    pub dock: bool,
    /// What the control center shows of the desk: the volume, the brightness, the Wi-Fi link.
    pub control: bool,
}

/// What `rusty-island dismiss` / `clear` / `launcher` / `apps` / `osd` ask for, through `dev.mud.RustyIsland`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// Close the newest notification (through the reducer).
    Dismiss,
    /// Close every notification (through the reducer).
    Clear,
    /// Open or close the launcher (the niri bind for Win+Space).
    Launcher,
    /// Open or close the app drawer (the niri bind for Win+A).
    Apps,
    /// Read the level again and show its OSD (the fallback when a change is not seen by itself).
    Osd(OsdKind),
}

/// Which level `rusty-island osd` shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsdKind {
    Volume,
    Brightness,
}

impl OsdKind {
    /// Its name on the command line and on the bus.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Brightness => "brightness",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Volume, Self::Brightness].into_iter().find(|k| k.name() == name)
    }
}

/// Why a notification closed: the `NotificationClosed` reasons of the notification spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
}

/// The player buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaOp {
    PlayPause,
    Previous,
    Next,
}

/// A workspace switch the wheel asks for, already aimed at the island's output by [`Desk::workspace_step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceAction {
    /// niri's `FocusWorkspaceUp` / `FocusWorkspaceDown` (the focused output is the island's).
    Step { up: bool },
    /// niri's `FocusWorkspace { reference: Id }` (the island's output is not the focused one).
    Focus { id: u64 },
}

/// niri's state as far as the island needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NiriState {
    /// Every workspace niri knows, of every output.
    pub workspaces: Vec<NiriWorkspace>,
    /// The focused window's app as people call it ("Firefox", from its `.desktop` file), empty when none.
    pub app: String,
    /// The focused window's title.
    pub title: String,
    /// The focused window's raw app id ("firefox").
    pub app_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NiriWorkspace {
    pub id: u64,
    /// The position on its output, from 1.
    pub idx: u8,
    pub name: Option<String>,
    pub output: Option<String>,
    /// The one shown on its output.
    pub is_active: bool,
    /// The one with keyboard focus (on the focused output).
    pub is_focused: bool,
}

/// The main thread's view of the desktop, folded from [`DeskMsg`]s.
#[derive(Debug, Clone, Default)]
pub struct Desk {
    pub niri: NiriState,
    pub notes: Vec<Note>,
    pub media: Option<Media>,
    /// The island's output (connector name), once the Wayland side knows it.
    pub output: Option<String>,
    /// The dock's pins (`[dock] pins`), set by the main thread at start.
    pub pins: Vec<String>,
    /// The readers' bar parts; its `workspaces` and `app` stay empty ([`Desk::bar`] fills them from `niri`).
    pub parts: BarState,
    /// niri's windows and the focused one.
    pub windows: Vec<NiriWindow>,
    pub focused_window: Option<u64>,
    /// The dock's names and icons, by app id in lower case.
    pub looks: HashMap<String, AppLook>,
    /// The backlight in % (None: none, or not read yet).
    pub brightness: Option<u8>,
    /// The dock's unread badges (W3).
    pub badges: Badges,
}

impl Desk {
    /// Takes in a reader's part and says which views may have changed. `Expire`, `Control`, `TrayMenu`, the slices'
    /// own messages, `Password` and `Inject` are not parts: the main thread handles them and this changes nothing.
    pub fn apply(&mut self, msg: DeskMsg) -> Changed {
        fn swap<T: PartialEq>(old: &mut T, new: T) -> bool {
            let changed = *old != new;
            *old = new;
            changed
        }
        let island = |c| Changed { island: c, ..Changed::default() };
        let bar = |c| Changed { bar: c, ..Changed::default() };
        let dock = |c| Changed { dock: c, ..Changed::default() };
        let p = &mut self.parts;
        let both = |c| Changed { bar: c, control: c, ..Changed::default() };
        match msg {
            DeskMsg::Niri(n) => {
                // the bar shows the workspaces and the app, not the title
                let bar = self.niri.workspaces != n.workspaces || self.niri.app != n.app;
                Changed { island: swap(&mut self.niri, n), bar, ..Changed::default() }
            }
            DeskMsg::Notes(n) => {
                let c = swap(&mut self.notes, n);
                let badges = c && self.badges.update(&self.notes, &self.windows, self.focused_window);
                Changed { island: c, dock: badges, ..Changed::default() }
            }
            DeskMsg::Media(m) => island(swap(&mut self.media, m)),
            DeskMsg::Power(b) => bar(swap(&mut p.battery, b)),
            DeskMsg::Net(n) => both(swap(&mut p.net, n)),
            DeskMsg::Audio(v) => both(swap(&mut p.volume, v)),
            DeskMsg::Ime(i) => bar(swap(&mut p.ime, i)),
            DeskMsg::Clock(t) => bar(swap(&mut p.clock, Some(t))),
            DeskMsg::Ue(u) => bar(swap(&mut p.ue, u)),
            DeskMsg::Tray(TrayEvent::Set(item)) => bar(match p.tray.iter_mut().find(|i| i.key == item.key) {
                Some(old) => swap(old, item),
                None => {
                    p.tray.push(item);
                    true
                }
            }),
            DeskMsg::Tray(TrayEvent::Remove(key)) => {
                let n = p.tray.len();
                p.tray.retain(|i| i.key != key);
                bar(p.tray.len() != n)
            }
            DeskMsg::Tray(TrayEvent::Clear) => bar(!std::mem::take(&mut p.tray).is_empty()),
            DeskMsg::Windows(w, f) => {
                let c = swap(&mut self.windows, w) | swap(&mut self.focused_window, f);
                let badges = c && self.badges.update(&self.notes, &self.windows, self.focused_window);
                dock(c | badges)
            }
            DeskMsg::DockIcons(_, looks) => {
                let mut c = false;
                for l in looks {
                    let key = l.app_id.to_lowercase();
                    if self.looks.get(&key) != Some(&l) {
                        self.looks.insert(key, l);
                        c = true;
                    }
                }
                dock(c)
            }
            DeskMsg::Brightness(b) => Changed { control: swap(&mut self.brightness, b), ..Changed::default() },
            DeskMsg::Expire { .. }
            | DeskMsg::Control(_)
            | DeskMsg::TrayMenu(..)
            | DeskMsg::Cell(_)
            | DeskMsg::Activity(_)
            | DeskMsg::Center(_)
            | DeskMsg::Dock(_)
            | DeskMsg::Launcher(_)
            | DeskMsg::Drawer(_)
            | DeskMsg::Password { .. }
            | DeskMsg::Inject(_) => Changed::default(),
        }
    }

    /// The snapshot for the island: the focused app and title, the notes, the song, and the workspaces of the
    /// island's output (all of them while the output is unknown) sorted by `idx`, named by `name` or `idx`; at
    /// least one.
    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        let ws = self.here();
        let mut workspaces: Vec<String> = ws.iter().map(|w| label(w)).collect();
        // while the output is unknown several are active (one per output): the focused one then
        let active = ws.iter().position(|w| w.is_active && w.is_focused).or_else(|| ws.iter().position(|w| w.is_active)).unwrap_or(0);
        if workspaces.is_empty() {
            workspaces.push("1".into());
        }
        Snapshot {
            app: self.niri.app.clone(),
            title: self.niri.title.clone(),
            media: self.media.clone(),
            notes: self.notes.clone(),
            workspaces,
            active_workspace: active,
        }
    }

    /// The bar's state: the readers' parts, the workspaces of the island's output (every one while it is unknown)
    /// sorted by `idx`, and the focused app's name.
    #[must_use]
    pub fn bar(&self) -> BarState {
        let workspaces = self.here().into_iter().map(|w| Workspace { id: w.id, label: label(w), active: w.is_active }).collect();
        BarState { workspaces, app: self.niri.app.clone(), ..self.parts.clone() }
    }

    /// The dock's items: [`dock::fold`] of the pins, niri's windows and the looks resolved so far, with their badges.
    #[must_use]
    pub fn dock(&self) -> Vec<DockItem> {
        let mut items = dock::fold(&self.pins, &self.windows, self.focused_window, &self.looks);
        self.badges.fill(&mut items, &self.notes);
        items
    }

    /// The wheel's workspace switch, aimed at the island's output. None when there is nowhere to go.
    #[must_use]
    pub fn workspace_step(&self, up: bool) -> Option<WorkspaceAction> {
        let ws = self.here();
        if ws.iter().any(|w| w.is_focused) {
            return Some(WorkspaceAction::Step { up });
        }
        let cur = ws.iter().find(|w| w.is_active)?;
        let next = if up { ws.iter().rfind(|w| w.idx < cur.idx) } else { ws.iter().find(|w| w.idx > cur.idx) };
        next.map(|w| WorkspaceAction::Focus { id: w.id })
    }

    /// The workspaces of the island's output (every one while it is unknown), sorted by `idx`.
    fn here(&self) -> Vec<&NiriWorkspace> {
        let mut ws: Vec<&NiriWorkspace> = self.niri.workspaces.iter().filter(|w| self.output.is_none() || w.output == self.output).collect();
        ws.sort_by(|a, b| a.idx.cmp(&b.idx).then_with(|| a.output.cmp(&b.output)));
        ws
    }
}

/// A workspace's name, else its index.
fn label(w: &NiriWorkspace) -> String {
    w.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| w.idx.to_string())
}

/// Why the readers could not start.
#[derive(Debug)]
pub enum StartError {
    /// Another process owns `org.freedesktop.Notifications` (`owner`: its unique name and pid when known).
    NameTaken { owner: String },
    /// No session bus, or another D-Bus failure.
    Bus(String),
}

/// The effects' way out. Cheap to call from the main thread: nothing here blocks on I/O.
pub struct DeskCtl {
    notify: super::notify::Server,
    conn: zbus::blocking::Connection,
    /// The system bus (UPower, NetworkManager, BlueZ, logind, power profiles); None while no reader needs it or it is
    /// unreachable.
    sys: Option<zbus::blocking::Connection>,
    /// `[ue] url`, for the UE log actions.
    ue_url: String,
    /// The chosen MPRIS player's bus name, kept by the MPRIS reader.
    player: std::sync::Arc<std::sync::Mutex<String>>,
    /// For the replies that come back as messages ([`DeskMsg::DockIcons`]).
    tx: Sender<DeskMsg>,
    /// The bar's readers that take actions; None while the bar is off. The audio reader's child goes with it.
    _audio: Option<super::audio::Audio>,
    ime: Option<super::ime::Ime>,
    /// None also when another process owns the watcher name.
    tray: Option<super::tray::Tray>,
}

impl DeskCtl {
    /// Starts the readers: the notification server (owns `org.freedesktop.Notifications` and `dev.mud.RustyIsland`),
    /// the niri reader and the MPRIS reader; with `[bar] enabled` or `[island] activities` (V16) also UPower and
    /// NetworkManager (one system bus connection), audio, fcitx5, the backlight, the camera and the UE reader; with
    /// `[bar] enabled` the clock and the tray. Each sends its parts to `tx`. Call after the first (empty) snapshot.
    pub fn start(tx: Sender<DeskMsg>, config: &Config) -> Result<Self, StartError> {
        // a player that hangs must not hang the reader
        let conn = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.method_timeout(std::time::Duration::from_secs(3)).build())
            .map_err(|e| StartError::Bus(e.to_string()))?;
        let notify = super::notify::Server::start(&conn, tx.clone())?;
        super::niri::spawn(tx.clone());
        let player = super::mpris::spawn(conn.clone(), tx.clone());
        let (mut audio, mut ime, mut tray, mut sys) = (None, None, None, None);
        if config.bar.enabled {
            super::clock::spawn(tx.clone());
        }
        if config.bar.enabled || config.island.activities {
            match zbus::blocking::connection::Builder::system().and_then(|b| b.method_timeout(std::time::Duration::from_secs(3)).build()) {
                Ok(s) => {
                    super::power::spawn(s.clone(), tx.clone());
                    super::net::spawn(s.clone(), tx.clone());
                    sys = Some(s);
                }
                Err(e) => eprintln!("rusty-island: the system bus: {e}; no battery or Wi-Fi"),
            }
            audio = Some(super::audio::spawn(tx.clone()));
            let i = super::ime::spawn(conn.clone(), tx.clone());
            if config.bar.enabled {
                tray = super::tray::start(&conn, tx.clone(), i.hint());
            }
            ime = Some(i);
            super::uesse::spawn(config.ue.url.clone(), tx.clone());
            super::backlight::spawn(tx.clone());
            super::privacy::spawn(tx.clone());
        }
        Ok(Self { notify, conn, sys, ue_url: config.ue.url.clone(), player, tx, _audio: audio, ime, tray })
    }

    /// A notification card was clicked: send `ActivationToken(id, token)` when there is one, then
    /// `ActionInvoked(id, "default")` when the note has a default action, and also ask niri to focus a window of the
    /// note's app. The reducer closes the note itself (a `DismissNotification` effect follows).
    pub fn open(&self, id: u64, token: Option<String>) {
        self.notify.open(id, token);
    }

    /// Removes notification `id` from the store and signals `NotificationClosed(id, reason)`.
    pub fn dismiss(&self, id: u64, reason: Reason) {
        self.notify.dismiss(id, reason);
    }

    /// Whether notification `id` asked to be transient (dropped once its banner has been shown).
    #[must_use]
    pub fn is_transient(&self, id: u64) -> bool {
        self.notify.is_transient(id)
    }

    /// The note's `desktop-entry` hint, for the activation token's app id.
    #[must_use]
    pub fn desktop_entry(&self, id: u64) -> Option<String> {
        self.notify.desktop_entry(id)
    }

    /// A player button, carried out on a short thread.
    pub fn media(&self, op: MediaOp) {
        super::mpris::act(&self.conn, &self.player, op);
    }

    /// A workspace switch, carried out on a short thread.
    pub fn workspace(&self, action: WorkspaceAction) {
        super::niri::workspace_action(action);
    }

    /// The volume item's click or wheel, carried out on a short thread.
    pub fn volume(&self, op: VolumeOp) {
        super::audio::act(op);
    }

    /// Switches fcitx5 between its input methods (`Toggle`), then the ime reader reads the new one.
    pub fn ime_toggle(&self) {
        if let Some(ime) = &self.ime {
            ime.toggle();
        }
    }

    /// A left or middle click on tray item `key`: `Activate` / `SecondaryActivate` at (`x`, `y`) in output
    /// coordinates. For an `item_is_menu` item a left click is [`DeskCtl::tray_menu`] instead (the caller's choice).
    pub fn tray_activate(&self, key: &TrayKey, kind: TrayClick, x: i32, y: i32) {
        if let Some(tray) = &self.tray {
            tray.activate(key, kind, x, y);
        }
    }

    /// Opens tray item `key`'s menu: its dbusmenu layout comes back as [`DeskMsg::TrayMenu`]; an item without a
    /// menu gets `ContextMenu(x, y)` instead and nothing comes back.
    pub fn tray_menu(&self, key: &TrayKey, x: i32, y: i32) {
        if let Some(tray) = &self.tray {
            tray.menu(key, x, y);
        }
    }

    /// Menu item `id` of tray item `key` was clicked: `Event(id, "clicked")`.
    pub fn tray_menu_event(&self, key: &TrayKey, id: i32) {
        if let Some(tray) = &self.tray {
            tray.menu_event(key, id);
        }
    }

    /// The popup of tray item `key`'s menu closed (after an action or not): `Event(0, "closed")`.
    pub fn tray_menu_closed(&self, key: &TrayKey) {
        if let Some(tray) = &self.tray {
            tray.menu_closed(key);
        }
    }

    /// Focuses niri window `id` (a dock click on a running app; [`dock::click_target`] picks it), on a short thread.
    pub fn dock_focus(&self, id: u64) {
        super::niri::focus_window(id);
    }

    /// Launches `app_id` from its `.desktop` `Exec=` through niri's `Spawn`, on a short thread.
    pub fn dock_launch(&self, app_id: &str) {
        super::niri::launch(app_id.to_string());
    }

    /// The session bus connection (the notification server's), for the slices' own calls.
    #[must_use]
    pub fn session_bus(&self) -> &zbus::blocking::Connection {
        &self.conn
    }

    /// The system bus connection, when the readers made one.
    #[must_use]
    pub fn system_bus(&self) -> Option<&zbus::blocking::Connection> {
        self.sys.as_ref()
    }

    /// A sender into the main loop, for the slices' own reader threads.
    #[must_use]
    pub fn sender(&self) -> Sender<DeskMsg> {
        self.tx.clone()
    }

    /// Puts a notification of the island's own into the store (see [`InjectNote`]).
    pub fn inject_note(&self, n: InjectNote) {
        self.notify.inject(n);
    }

    /// Sets the backlight to `pct` % (at least 5 %) through logind's `SetBrightness`, off the main thread (W1:
    /// `backlight.rs`).
    pub fn set_brightness(&self, pct: u8) {
        super::backlight::set(self.sys.clone(), pct);
    }

    /// Switches the power profile, off the main thread (W2: `profiles.rs`).
    pub fn set_profile(&self, p: Profile) {
        super::profiles::set(self.sys.clone(), p);
    }

    /// niri's `ToggleOverview` (the bar's empty area, the launcher), on a short thread (W3: `dockpanel.rs`).
    pub fn overview(&self) {
        super::dockpanel::overview();
    }

    /// niri's `CloseWindow` on window `id` (the dock's menu), on a short thread (W3: `dockpanel.rs`).
    pub fn close_window(&self, id: u64) {
        super::dockpanel::close_window(id);
    }

    /// Starts (true) or stops the UE dashboard's log collection: `POST /action/logs_start` / `logs_stop` with the
    /// dashboard's `Origin`, off the main thread; a failure comes back as a note (W1: `uesse.rs`).
    pub fn ue_logs(&self, start: bool) {
        super::uesse::action(&self.ue_url, start, self.tx.clone());
    }

    /// Locks the screen: `swaylock -f` through niri's `Spawn` (`loginctl lock-session` is unreliable here).
    pub fn lock(&self) {
        super::niri::spawn_command(vec!["swaylock".into(), "-f".into()]);
    }

    /// Opens `url` with `xdg-open` through niri's `Spawn` (the UE item's click), on a short thread.
    pub fn open_url(&self, url: &str) {
        super::niri::spawn_command(vec!["xdg-open".into(), url.into()]);
    }

    /// Resolves the names and icons (at `px`, physical) of `app_ids` off the main thread; they come back as one
    /// [`DeskMsg::DockIcons`]. Ask for new app ids and again for all when the dock's scale changes.
    pub fn request_dock_icons(&self, app_ids: Vec<String>, px: u32) {
        super::desktop::looks(app_ids, px, self.tx.clone());
    }

    /// `--demo`: sends a made-up notification to this island through the session bus, on a short thread.
    pub fn demo(&self, n: u32) {
        let conn = self.conn.clone();
        let run = move || {
            let hints: std::collections::HashMap<&str, zbus::zvariant::Value> = std::collections::HashMap::new();
            let body = ("rusty-island", 0u32, "", format!("데모 알림 {n}"), "demo notification", Vec::<&str>::new(), hints, -1i32);
            let path = "/org/freedesktop/Notifications";
            if let Err(e) = conn.call_method(Some(super::notify::NAME), path, Some(super::notify::NAME), "Notify", &body) {
                eprintln!("rusty-island: demo notification: {e}");
            }
        };
        if let Err(e) = std::thread::Builder::new().name("demo".into()).spawn(run) {
            eprintln!("rusty-island: no thread: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(id: u64, idx: u8, output: &str, is_active: bool, is_focused: bool) -> NiriWorkspace {
        NiriWorkspace { id, idx, name: None, output: Some(output.into()), is_active, is_focused }
    }

    /// eDP-1 has 1, 2 (active) and 3; HDMI-A-1 has 4 (active, focused) and 5. Listed out of order, as niri does.
    fn two_outputs(output: Option<&str>) -> Desk {
        let mut named = ws(3, 3, "eDP-1", false, false);
        named.name = Some("mail".into());
        let workspaces =
            vec![ws(5, 2, "HDMI-A-1", false, false), named, ws(1, 1, "eDP-1", false, false), ws(4, 1, "HDMI-A-1", true, true), ws(2, 2, "eDP-1", true, false)];
        Desk { niri: NiriState { workspaces, ..NiriState::default() }, output: output.map(str::to_string), ..Desk::default() }
    }

    #[test]
    fn the_snapshot_has_the_workspaces_of_the_islands_output_in_order() {
        let s = two_outputs(Some("eDP-1")).snapshot();
        assert_eq!(s.workspaces, vec!["1", "2", "mail"]);
        assert_eq!(s.active_workspace, 1);
        let s = two_outputs(Some("HDMI-A-1")).snapshot();
        assert_eq!((s.workspaces.len(), s.active_workspace), (2, 0));
        let s = two_outputs(None).snapshot();
        assert_eq!(s.workspaces, vec!["1", "1", "2", "2", "mail"], "every one while the output is unknown");
        assert_eq!(s.active_workspace, 0, "the focused one of the active ones (HDMI-A-1 sorts before eDP-1)");
        let s = two_outputs(Some("DP-9")).snapshot();
        assert_eq!((s.workspaces, s.active_workspace), (vec!["1".to_string()], 0), "at least one");
    }

    #[test]
    fn the_wheel_steps_on_the_focused_output_and_jumps_on_another() {
        assert_eq!(two_outputs(Some("HDMI-A-1")).workspace_step(false), Some(WorkspaceAction::Step { up: false }));
        assert_eq!(two_outputs(None).workspace_step(true), Some(WorkspaceAction::Step { up: true }));
        let d = two_outputs(Some("eDP-1"));
        assert_eq!(d.workspace_step(true), Some(WorkspaceAction::Focus { id: 1 }));
        assert_eq!(d.workspace_step(false), Some(WorkspaceAction::Focus { id: 3 }));
        let mut d = two_outputs(Some("eDP-1"));
        d.niri.workspaces.iter_mut().for_each(|w| w.is_active = w.id == 3 || w.id == 4);
        assert_eq!(d.workspace_step(false), None, "nothing below the last");
        assert_eq!(Desk::default().workspace_step(true), None);
    }

    #[test]
    fn parts_report_which_views_changed() {
        let mut d = Desk::default();
        let island = Changed { island: true, ..Changed::default() };
        assert_eq!(d.apply(DeskMsg::Notes(Vec::new())), Changed::default());
        assert_eq!(d.apply(DeskMsg::Media(Some(Media::default()))), island);
        assert_eq!(d.apply(DeskMsg::Media(Some(Media::default()))), Changed::default());
        assert_eq!(d.apply(DeskMsg::Niri(NiriState { title: "t".into(), ..NiriState::default() })), island, "a title is not on the bar");
        let firefox = NiriState { app: "Firefox".into(), title: "t".into(), ..NiriState::default() };
        assert_eq!(d.apply(DeskMsg::Niri(firefox.clone())), Changed { bar: true, ..island });
        let ws = NiriState { workspaces: vec![NiriWorkspace { id: 1, ..NiriWorkspace::default() }], ..firefox };
        assert_eq!(d.apply(DeskMsg::Niri(ws)), Changed { bar: true, ..island });
        assert_eq!(d.apply(DeskMsg::Expire { id: 1, after_ms: 5 }), Changed::default());
        assert_eq!(d.apply(DeskMsg::Control(Control::Clear)), Changed::default());
        assert_eq!(d.snapshot().title, "t");
        let w = NiriWindow { id: 7, app_id: "kitty".into(), ..NiriWindow::default() };
        assert_eq!(d.apply(DeskMsg::Windows(vec![w.clone()], Some(7))), Changed { dock: true, ..Changed::default() });
        assert_eq!(d.apply(DeskMsg::Windows(vec![w], Some(7))), Changed::default());
        let look = AppLook { app_id: "Kitty".into(), name: "kitty".into(), icon: None };
        assert!(d.apply(DeskMsg::DockIcons(64, vec![look.clone()])).dock);
        assert!(!d.apply(DeskMsg::DockIcons(64, vec![look.clone()])).dock);
        assert_eq!(d.looks.get("kitty"), Some(&look), "keyed by the app id in lower case");
    }

    #[test]
    fn the_tray_keeps_registration_order_and_replaces_in_place() {
        let item = |s: &str, title: &str| TrayItem {
            key: TrayKey { service: s.into(), path: "/StatusNotifierItem".into() },
            title: title.into(),
            ..TrayItem::default()
        };
        let mut d = Desk::default();
        assert!(d.apply(DeskMsg::Tray(TrayEvent::Set(item(":1.5", "a")))).bar);
        assert!(d.apply(DeskMsg::Tray(TrayEvent::Set(item(":1.9", "b")))).bar);
        assert!(!d.apply(DeskMsg::Tray(TrayEvent::Set(item(":1.5", "a")))).bar);
        assert!(d.apply(DeskMsg::Tray(TrayEvent::Set(item(":1.5", "a2")))).bar);
        assert_eq!(d.bar().tray.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["a2", "b"]);
        assert!(d.apply(DeskMsg::Tray(TrayEvent::Remove(item(":1.5", "").key))).bar);
        assert!(!d.apply(DeskMsg::Tray(TrayEvent::Remove(item(":1.5", "").key))).bar);
        assert!(d.apply(DeskMsg::Tray(TrayEvent::Clear)).bar);
        assert!(d.bar().tray.is_empty());
    }

    #[test]
    fn the_bar_has_the_workspaces_of_the_islands_output_with_their_ids() {
        let b = two_outputs(Some("eDP-1")).bar();
        let ws: Vec<(u64, &str, bool)> = b.workspaces.iter().map(|w| (w.id, w.label.as_str(), w.active)).collect();
        assert_eq!(ws, [(1, "1", false), (2, "2", true), (3, "mail", false)]);
    }
}
