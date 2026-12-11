//! The top bar's state (Linux): what each item shows, folded on the main thread from the readers' parts, and what a
//! click on the bar hits. The renderer is `island_draw::draw_bar`; the readers live in the Linux backend.

use crate::{Icon, i18n::Lang};

/// Everything the bar draws. Built by the Linux backend's `Desk::bar()` for each redraw. An item whose source is
/// missing (no battery, NetworkManager or fcitx5 absent, the dashboard unreachable) is None and not drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BarState {
    /// The workspaces of the bar's output, in order.
    pub workspaces: Vec<Workspace>,
    /// The focused window's app as people call it ("Firefox"); empty when none.
    pub app: String,
    /// The local time, to the minute; None before the clock reader's first tick.
    pub clock: Option<LocalTime>,
    pub battery: Option<Battery>,
    pub net: Option<Net>,
    pub volume: Option<Volume>,
    pub ime: Option<Ime>,
    /// The StatusNotifierItems in registration order (at most 32; `Passive` ones are not here).
    pub tray: Vec<TrayItem>,
    pub ue: Option<Ue>,
}

/// One workspace button.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Workspace {
    /// niri's workspace id (the click focuses it).
    pub id: u64,
    /// Its name, else its index from 1.
    pub label: String,
    /// The one shown on the bar's output.
    pub active: bool,
}

/// Local time as the clock shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1..=12.
    pub month: u8,
    /// 1..=31.
    pub day: u8,
    /// 0 = Monday ..= 6 = Sunday.
    pub weekday: u8,
    /// 0..=23.
    pub hour: u8,
    /// 0..=59.
    pub minute: u8,
}

/// UPower's `DisplayDevice`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Battery {
    /// 0..=100.
    pub pct: u8,
    /// `State` Charging (1).
    pub charging: bool,
    /// `State` FullyCharged (4).
    pub full: bool,
}

/// The Wi-Fi device's link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Net {
    /// The access point of the Wi-Fi device (`DeviceType` 2).
    Wifi {
        /// The SSID, bytes decoded as lossy UTF-8.
        ssid: String,
        /// The signal in 0..=4 bars (`Strength` 0..=100 bucketed; the reader sends only when the bucket changes).
        bars: u8,
    },
    /// No access point.
    Offline,
}

/// The default PipeWire sink.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Volume {
    /// 0..=150 (wpctl's volume × 100, rounded).
    pub pct: u8,
    pub muted: bool,
}

/// fcitx5's current input method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ime {
    /// `hangul`: drawn as 한.
    Hangul,
    /// Anything else: drawn as EN.
    Latin,
}

/// A StatusNotifierItem, as registered: keyed by its bus name (the unique name of the sender) and object path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct TrayKey {
    pub service: String,
    pub path: String,
}

/// One tray icon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrayItem {
    pub key: TrayKey,
    /// `Title` (clipped), for a letter chip when there is no icon.
    pub title: String,
    /// `IconPixmap` (the largest ≤ 64 px) or `IconName` through the icon theme, premultiplied.
    pub icon: Option<Icon>,
    /// `ItemIsMenu`: a left click opens the menu too.
    pub item_is_menu: bool,
}

/// The ue2-gui dashboard's `status`. None (the item hidden) when the dashboard is unreachable or `status` is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ue {
    /// `status.rndis` as the dashboard words it, clipped.
    pub rndis: String,
    /// `status.core_ping`: the core answers; None when absent.
    pub core_ok: Option<bool>,
    /// `status.rsrp_dbm`, rounded.
    pub rsrp_dbm: Option<i32>,
    /// `status.sinr_db`, rounded.
    pub sinr_db: Option<i32>,
}

/// What a click (or the wheel) on the bar hits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarHit {
    /// Focus niri workspace `id`.
    Workspace(u64),
    /// Click: toggle mute; wheel: ±5 %.
    Volume,
    /// Toggle the input method.
    Ime,
    /// A tray icon: left = `Activate` (or the menu when `item_is_menu`), middle = `SecondaryActivate`,
    /// right = the menu.
    Tray(TrayKey),
    /// Open the dashboard.
    Ue,
}

/// The clock's text: "12월 12일 (토) 03:40" in Korean, "Sat 12 Dec 03:40" in English.
#[must_use]
pub fn clock_text(t: &LocalTime, lang: Lang) -> String {
    let _ = (t, lang);
    todo!("D: the clock text") // contract stub
}
