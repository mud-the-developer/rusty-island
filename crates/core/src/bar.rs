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
    pub cell: Option<CellBar>,
    pub volume: Option<Volume>,
    pub ime: Option<Ime>,
    /// The StatusNotifierItems in registration order (at most 32; `Passive` ones are not here).
    pub tray: Vec<TrayItem>,
    pub ue: Option<Ue>,
    /// Do not disturb is on: the bell shows. Set by the main thread with the island's state.
    pub dnd: bool,
    /// The control center is open (its glyph is lit). Set by the control center's code.
    pub center_open: bool,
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
    /// On the charger: `State` Charging (1), FullyCharged (4) or PendingCharge (5).
    pub plugged: bool,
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

/// The rendered part of the modem state. Signal metrics and cell IDs do not affect this item's redraws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellBar {
    pub label: &'static str,
    /// None means ModemManager has no recent measurement, not a measured zero.
    pub bars: Option<u8>,
    pub dim: bool,
}

/// The cellular modem when enabled and powered on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cell {
    pub state: CellState,
    pub tech: Option<CellTech>,
    pub operator: String,
    pub quality: Option<u8>,
    pub rsrp: Option<f32>,
    pub sinr: Option<f32>,
    pub rsrq: Option<f32>,
    pub pci: Option<u32>,
    pub arfcn: Option<u32>,
    pub tac: Option<u32>,
}

/// ModemManager's access technologies, grouped by generation for display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellTech {
    Nr5g,
    Lte,
    ThirdGen,
    SecondGen,
}

impl CellTech {
    /// The newest generation wins when the modem reports more than one.
    #[must_use]
    pub fn from_mask(mask: u32) -> Option<Self> {
        const NR: u32 = 1 << 15;
        const LTE: u32 = (1 << 14) | (1 << 16) | (1 << 17); // LTE, Cat-M, NB-IoT
        const THIRD: u32 = (1 << 5) | (1 << 6) | (1 << 7) | (1 << 8) | (1 << 9); // UMTS, HSDPA/HSUPA/HSPA/HSPA+
        const SECOND: u32 = (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4); // GSM, GSM Compact, GPRS, EDGE
        [(NR, Self::Nr5g), (LTE, Self::Lte), (THIRD, Self::ThirdGen), (SECOND, Self::SecondGen)]
            .into_iter()
            .find_map(|(bits, tech)| (mask & bits != 0).then_some(tech))
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Nr5g => "5G",
            Self::Lte => "LTE",
            Self::ThirdGen => "3G",
            Self::SecondGen => "2G",
        }
    }
}

/// `MMModem3gppRegistrationState`; keep even the limited-service states distinct in the notch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CellState {
    Idle,
    Home,
    Searching,
    Denied,
    #[default]
    Unknown,
    Roaming,
    HomeSmsOnly,
    RoamingSmsOnly,
    EmergencyOnly,
    HomeCsfbNotPreferred,
    RoamingCsfbNotPreferred,
    AttachedRlos,
}

impl From<u32> for CellState {
    fn from(state: u32) -> Self {
        match state {
            0 => Self::Idle,
            1 => Self::Home,
            2 => Self::Searching,
            3 => Self::Denied,
            5 => Self::Roaming,
            6 => Self::HomeSmsOnly,
            7 => Self::RoamingSmsOnly,
            8 => Self::EmergencyOnly,
            9 => Self::HomeCsfbNotPreferred,
            10 => Self::RoamingCsfbNotPreferred,
            11 => Self::AttachedRlos,
            _ => Self::Unknown,
        }
    }
}

impl CellState {
    #[must_use]
    pub fn registered(self) -> bool {
        matches!(self, Self::Home | Self::Roaming | Self::HomeSmsOnly | Self::RoamingSmsOnly | Self::HomeCsfbNotPreferred | Self::RoamingCsfbNotPreferred)
    }
}

impl Cell {
    /// Stale samples must not stand in for a measurement of zero.
    #[must_use]
    pub fn recent_quality(q: u32, recent: bool) -> Option<u8> {
        recent.then_some(q.min(100) as u8)
    }

    /// Collapses the registration words to the short status on the bar.
    #[must_use]
    pub fn bar(&self, lang: Lang) -> CellBar {
        use crate::i18n::{Key, t};
        let dim = !self.state.registered();
        let label = match self.state {
            CellState::Idle | CellState::Searching | CellState::Unknown => t(lang, Key::CellSearch),
            CellState::Denied => t(lang, Key::CellRegistration(CellState::Denied)),
            CellState::EmergencyOnly => "SOS",
            CellState::AttachedRlos => "RLOS",
            _ => self.tech.map_or("—", CellTech::label),
        };
        let bars = self.quality.map(|q| match q {
            0 => 0,
            1..=24 => 1,
            25..=49 => 2,
            50..=74 => 3,
            _ => 4,
        });
        CellBar { label, bars, dim }
    }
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
    /// Toggle the cellular modem's notch view.
    Cell,
    /// The control-center glyph at the right end: open or close the control center.
    ControlCenter,
    /// The do-not-disturb bell (shown while it is on): opens the control center too.
    Dnd,
    /// A status item without an action of its own (clock, battery, Wi-Fi): a click there is not on the empty bar.
    Status,
}

/// The clock's text: "12월 12일 (토) 03:40" in Korean, "Sat 12 Dec 03:40" in English.
#[must_use]
pub fn clock_text(t: &LocalTime, lang: Lang) -> String {
    const KO_DAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];
    const EN_DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const EN_MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let wd = usize::from(t.weekday);
    match lang {
        Lang::Ko => {
            let day = KO_DAYS.get(wd).copied().unwrap_or("?");
            format!("{}월 {}일 ({day}) {:02}:{:02}", t.month, t.day, t.hour, t.minute)
        }
        Lang::En => {
            let day = EN_DAYS.get(wd).copied().unwrap_or("?");
            let month = usize::from(t.month).checked_sub(1).and_then(|m| EN_MONTHS.get(m)).copied().unwrap_or("?");
            format!("{day} {} {month} {:02}:{:02}", t.day, t.hour, t.minute)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_cell_technology_wins_including_lte_variants() {
        assert_eq!(CellTech::from_mask((1 << 15) | (1 << 14) | (1 << 5)), Some(CellTech::Nr5g));
        for bit in [14, 16, 17] {
            assert_eq!(CellTech::from_mask((1 << bit) | (1 << 4)), Some(CellTech::Lte));
        }
        for bit in 5..=9 {
            assert_eq!(CellTech::from_mask((1 << bit) | (1 << 1)), Some(CellTech::ThirdGen));
        }
        for bit in 1..=4 {
            assert_eq!(CellTech::from_mask(1 << bit), Some(CellTech::SecondGen));
        }
        assert_eq!(CellTech::from_mask(1 | (1 << 13)), None);
    }

    #[test]
    fn cell_bars_distinguish_stale_quality_from_a_recent_zero() {
        let mut c = Cell { state: CellState::Home, ..Cell::default() };
        for (quality, bars) in [(0, 0), (1, 1), (24, 1), (25, 2), (49, 2), (50, 3), (74, 3), (75, 4), (100, 4)] {
            c.quality = Cell::recent_quality(quality, true);
            assert_eq!(c.bar(Lang::En).bars, Some(bars));
            c.quality = Cell::recent_quality(quality, false);
            assert_eq!(c.bar(Lang::En).bars, None);
        }
    }

    #[test]
    fn cell_registration_collapses_only_on_the_bar() {
        use crate::i18n::{Key, t};
        let cases = [
            ("Idle", "대기", "Search", "검색"),
            ("Home", "홈망", "LTE", "LTE"),
            ("Searching", "검색 중", "Search", "검색"),
            ("Denied", "거부", "Denied", "거부"),
            ("Unknown", "알 수 없음", "Search", "검색"),
            ("Roaming", "로밍", "LTE", "LTE"),
            ("Home · SMS only", "홈망 · 문자만 가능", "LTE", "LTE"),
            ("Roaming · SMS only", "로밍 · 문자만 가능", "LTE", "LTE"),
            ("Emergency only", "긴급 통화만 가능", "SOS", "SOS"),
            ("Home · CSFB not preferred", "홈망 · CSFB 비선호", "LTE", "LTE"),
            ("Roaming · CSFB not preferred", "로밍 · CSFB 비선호", "LTE", "LTE"),
            ("Attached for restricted services", "제한 서비스에 연결됨", "RLOS", "RLOS"),
        ];
        for (n, (en, ko, short_en, short_ko)) in cases.into_iter().enumerate() {
            let state = CellState::from(n as u32);
            let c = Cell { state, tech: Some(CellTech::Lte), ..Cell::default() };
            let key = Key::CellRegistration(state);
            assert_eq!(t(Lang::En, key), en);
            assert_eq!(t(Lang::Ko, key), ko);
            assert_eq!((c.bar(Lang::En).label, c.bar(Lang::Ko).label), (short_en, short_ko));
            assert_eq!(c.bar(Lang::En).dim, short_en != "LTE");
        }
    }

    #[test]
    fn the_clock_reads_like_the_menu_bar_in_both_languages() {
        let t = LocalTime { year: 2026, month: 12, day: 12, weekday: 5, hour: 3, minute: 40 };
        assert_eq!(clock_text(&t, Lang::Ko), "12월 12일 (토) 03:40");
        assert_eq!(clock_text(&t, Lang::En), "Sat 12 Dec 03:40");
        let t = LocalTime { year: 2027, month: 1, day: 4, weekday: 0, hour: 23, minute: 5 };
        assert_eq!(clock_text(&t, Lang::Ko), "1월 4일 (월) 23:05");
        assert_eq!(clock_text(&t, Lang::En), "Mon 4 Jan 23:05");
        // out-of-range fields never panic
        let bad = LocalTime { month: 0, weekday: 9, ..t };
        assert_eq!(clock_text(&bad, Lang::En), "? 4 ? 23:05");
    }
}
