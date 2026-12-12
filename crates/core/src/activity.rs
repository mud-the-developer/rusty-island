//! Live activities in the compact notch (milestone 4, W1 owns this file): the volume / brightness OSD, the 한/EN flash,
//! charging and low battery, and the 5G live view while the UE dashboard collects a log; plus the camera and
//! microphone dots beside the notch.
//!
//! Priority, highest first (V7): notification banner > the user's hover / open list > feedback > OSD (1.5 s) > low
//! battery (3 s) > IME flash (0.8 s) > charging (2.5 s) > cellular modem > 5G live > music (including the track drop-down).
//! [`Activities::shown`] applies it against the island's [`AppState`]; the island never loses a banner to an activity.
//!
//! The timed activities form a queue: the one on top uses up its time, the ones below it wait (a charging animation
//! resumes after a volume OSD), and none waits longer than [`SLACK_MS`] past its own length, so nothing stale shows.
//! Hovering a notch with no notifications and no player expands the 5G view while a log is collected.
//!
//! Frozen for the other slices: the names and signatures of the pub items below (their bodies and private fields are
//! W1's). The platform side feeds [`Activities`] through `linux/activity.rs`; the island (`island_platform::Island`)
//! sizes the pill with [`size`] and `island_draw` draws [`Activity`] in place of the compact notch.

use crate::{
    bar::{Battery, Cell, Ime, Ue, Volume},
    island::AppState,
};
use serde::Deserialize;
use std::collections::VecDeque;

/// What one activity shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Activity {
    /// Volume or brightness changed: a bar and a number (1.5 s).
    Osd(Osd),
    /// The battery crossed below 20 % while discharging (3 s).
    LowBattery { pct: u8 },
    /// The input method switched: 한 or EN, large (0.8 s).
    Ime(Ime),
    /// The charger was plugged in (2.5 s).
    Charging { pct: u8 },
    /// The user opened the cellular modem's view from the bar.
    Cell,
    /// The UE dashboard collects a log: RSRP and its sparkline; `expanded` adds SINR and the RNDIS / core state. The
    /// samples are in [`Activities::ue`]. Sample-driven: no deadline.
    Ue { expanded: bool },
}

impl Activity {
    /// The queue's order (0 first) and how long it shows; Cell and UE are tracked outside the queue.
    fn timing(&self) -> Option<(u8, u64)> {
        match self {
            Self::Osd(_) => Some((0, OSD_MS)),
            Self::LowBattery { .. } => Some((1, LOW_BATTERY_MS)),
            Self::Ime(_) => Some((2, IME_MS)),
            Self::Charging { .. } => Some((3, CHARGING_MS)),
            Self::Cell | Self::Ue { .. } => None,
        }
    }
}

/// How long each timed activity shows.
pub const OSD_MS: u64 = 1_500;
pub const LOW_BATTERY_MS: u64 = 3_000;
pub const IME_MS: u64 = 800;
pub const CHARGING_MS: u64 = 2_500;
/// The modem view closes after this long even if another activity is covering it.
const CELL_MS: u64 = 30_000;
/// The longest a timed activity waits under a higher one past its own length before it is dropped as stale.
pub const SLACK_MS: u64 = 3_000;
/// The charging animation shows at most once in this long (V6).
pub const CHARGE_EVERY_MS: u64 = 30_000;
/// Below this battery level (%) while discharging: the low battery warning.
pub const LOW_PCT: u8 = 20;
/// The 5G sparklines' window, in log seconds (at most this many samples).
pub const WINDOW_S: u64 = 60;
/// Consecutive log seconds at or above `bler_alarm_pct` that raise the BLER alarm, and the alarm's least gap.
pub const BLER_RUN_S: u64 = 5;
pub const BLER_EVERY_MS: u64 = 60_000;

/// An on-screen display level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Osd {
    /// 0..=150 %, as the bar's volume.
    Volume { pct: u8, muted: bool },
    /// 0..=100 % of the backlight's `max_brightness`.
    Brightness { pct: u8 },
}

/// Who uses the camera and the microphone now: the dots beside the notch (camera green, microphone orange).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Privacy {
    pub camera: bool,
    /// The apps recording (`application.name` of the non-monitor, non-corked source outputs); empty: none.
    pub mic: Vec<String>,
}

/// One message of the dashboard's `/events` stream (or the idle `/data` poll), as `uesse.rs` reads it (V1–V3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UeUpdate {
    /// `logs.running`: the 5G activity shows only while it is true.
    pub running: bool,
    /// The first message after a fresh connect or a core-id change: it sets the baseline (no notes, no alarm).
    pub baseline: bool,
    /// `status.rndis` and `status.core_ping`, for the expanded view.
    pub rndis: String,
    pub core_ok: Option<bool>,
    /// (log second, value) from `series.rsrp_dbm`, `series.sinr_db` and `crc_bler_new_pct`.
    pub rsrp: Vec<(u64, f32)>,
    pub sinr: Vec<(u64, f32)>,
    pub bler: Vec<(u64, f32)>,
    /// RRC and 5GMM events.
    pub events: Vec<UeEvent>,
}

/// One dashboard event (`events[]`: id, t, group, msg, kind, cause).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UeEvent {
    pub id: u64,
    pub t: f64,
    pub group: String,
    pub msg: String,
    pub kind: String,
    pub cause: Option<String>,
}

/// A notification the 5G logic wants shown (app "5G", transient, following do not disturb). One per category is
/// kept: a new one replaces the last of its category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UeNote {
    pub category: UeCategory,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UeCategory {
    Rrc,
    Gmm,
    Bler,
}

impl UeCategory {
    /// The notification store's replacement slot for this category.
    #[must_use]
    pub fn slot(self) -> &'static str {
        match self {
            Self::Rrc => "5g-rrc",
            Self::Gmm => "5g-5gmm",
            Self::Bler => "5g-bler",
        }
    }
}

/// The last samples of one series, keyed by log second (a second sent again replaces its value), for a sparkline.
/// It keeps the [`WINDOW_S`] seconds up to the newest one; a gap stays a gap.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ring {
    /// (log second, value), oldest first, seconds unique.
    pts: VecDeque<(u64, f32)>,
}

impl Ring {
    /// The values oldest first.
    #[must_use]
    pub fn values(&self) -> Vec<f32> {
        self.pts.iter().map(|p| p.1).collect()
    }

    /// (log second, value) oldest first.
    pub fn points(&self) -> impl ExactSizeIterator<Item = (u64, f32)> + '_ {
        self.pts.iter().copied()
    }

    /// The newest sample.
    #[must_use]
    pub fn last(&self) -> Option<(u64, f32)> {
        self.pts.back().copied()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pts.is_empty()
    }

    /// Adds the value of log second `t`, replacing one the second had; older than the window: ignored.
    pub fn insert(&mut self, t: u64, v: f32) {
        if !v.is_finite() {
            return;
        }
        let newest = self.pts.back().map_or(t, |p| p.0.max(t));
        if t.saturating_add(WINDOW_S) <= newest {
            return;
        }
        match self.pts.binary_search_by_key(&t, |p| p.0) {
            Ok(i) => self.pts[i].1 = v,
            Err(i) => self.pts.insert(i, (t, v)),
        }
        while self.pts.front().is_some_and(|p| p.0.saturating_add(WINDOW_S) <= newest) {
            self.pts.pop_front();
        }
    }

    fn clear(&mut self) {
        self.pts = VecDeque::new();
    }

    /// How many seconds up to the newest one in a row have a value of at least `min` (a missing second ends it).
    fn run_at_least(&self, min: f32) -> u64 {
        let mut want = None;
        let mut n = 0;
        for &(t, v) in self.pts.iter().rev() {
            if want.is_some_and(|w| w != t) || v < min {
                break;
            }
            n += 1;
            want = Some(t.wrapping_sub(1));
        }
        n
    }
}

/// The 5G live view's data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UeLive {
    pub running: bool,
    pub rndis: String,
    pub core_ok: Option<bool>,
    pub rsrp: Ring,
    pub sinr: Ring,
}

/// A timed activity in the queue.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    a: Activity,
    rank: u8,
    /// Showing time left (it runs down only while the entry is on top).
    left_ms: u64,
    /// Dropped at this time even if it never got to the top.
    stale_ms: u64,
}

/// Every activity's state: the queue and its timers, the triggers' last values (V6: no trigger before the first
/// value), the 5G rings and the BLER rule, the privacy dots. Changed only through its methods, on the main thread;
/// time is the island reducer's `now_ms`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Activities {
    enabled: bool,
    bler_alarm_pct: f32,
    /// The timed activities, highest priority first, one per kind.
    queue: Vec<Entry>,
    /// The last `now_ms` the queue was brought up to.
    clock_ms: u64,
    privacy: Privacy,
    cell: Option<Cell>,
    cell_until_ms: Option<u64>,
    live: UeLive,
    bler: Ring,
    /// The newest dashboard event id seen: only newer ones notify.
    last_event: u64,
    last_alarm_ms: Option<u64>,
    /// The low battery warning may fire (the level was above [`LOW_PCT`] since it last did).
    low_armed: bool,
    last_charge_ms: Option<u64>,
}

impl Activities {
    /// `enabled`: `[island] activities` (off: [`Activities::shown`] is always None and nothing is kept);
    /// `bler_alarm_pct`: `[ue] bler_alarm_pct`.
    #[must_use]
    pub fn new(enabled: bool, bler_alarm_pct: f32) -> Self {
        Self { enabled, bler_alarm_pct, ..Self::default() }
    }

    /// An activity happened at `now_ms` (the platform's triggers decided it is news). A newer one of the same kind
    /// takes the place (and the full time) of the old one. The 5G view is not pushed: it follows [`Activities::ue`].
    pub fn push(&mut self, a: Activity, now_ms: u64) {
        let Some((rank, ms)) = a.timing() else { return };
        if !self.enabled {
            return;
        }
        self.tick(now_ms);
        self.queue.retain(|e| e.rank != rank);
        let at = self.queue.iter().position(|e| e.rank > rank).unwrap_or(self.queue.len());
        self.queue.insert(at, Entry { a, rank, left_ms: ms, stale_ms: now_ms + ms + SLACK_MS });
    }

    /// Time passed: the top of the queue uses it up (what it leaves over goes to the next), and what ran out or
    /// waited too long is dropped.
    pub fn tick(&mut self, now_ms: u64) {
        let mut dt = now_ms.saturating_sub(self.clock_ms);
        self.clock_ms = self.clock_ms.max(now_ms);
        if self.cell_until_ms.is_some_and(|until| self.clock_ms >= until) {
            self.cell_until_ms = None;
        }
        while dt > 0
            && let Some(top) = self.queue.first_mut()
        {
            if top.left_ms > dt {
                top.left_ms -= dt;
                dt = 0;
            } else {
                dt -= top.left_ms;
                self.queue.remove(0);
            }
        }
        self.queue.retain(|e| e.stale_ms > now_ms);
    }

    /// Updates the modem data, closing its view if the bar item disappears.
    pub fn set_cell(&mut self, cell: Option<Cell>) -> bool {
        if !self.enabled || self.cell == cell {
            return false;
        }
        if cell.is_none() {
            self.cell_until_ms = None;
        }
        self.cell = cell;
        true
    }

    /// Opens or closes the modem view on a bar click. Opening starts a new absolute deadline.
    pub fn toggle_cell(&mut self, now_ms: u64) -> bool {
        if self.cell.is_none() {
            return false;
        }
        self.tick(now_ms);
        self.cell_until_ms = self.cell_until_ms.is_none().then_some(now_ms + CELL_MS);
        true
    }

    #[must_use]
    pub fn cell(&self) -> Option<&Cell> {
        self.cell.as_ref()
    }

    /// Unlike the queue's relative timers, this is one wakeup even while the view is preempted.
    #[must_use]
    pub fn cell_deadline(&self) -> Option<u64> {
        self.cell_until_ms
    }

    fn drop_kind(&mut self, rank: u8) {
        self.queue.retain(|e| e.rank != rank);
    }

    /// The volume part changed from `old` to `new`: the OSD, on a change after the first value (V6).
    pub fn volume(&mut self, old: Option<Volume>, new: Option<Volume>, now_ms: u64) -> bool {
        match (old, new) {
            (Some(o), Some(n)) if o != n => {
                self.push(Activity::Osd(Osd::Volume { pct: n.pct, muted: n.muted }), now_ms);
                self.enabled
            }
            _ => false,
        }
    }

    /// The backlight changed from `old` to `new` %: the OSD, on a change after the first value (V6).
    pub fn brightness(&mut self, old: Option<u8>, new: Option<u8>, now_ms: u64) -> bool {
        match (old, new) {
            (Some(o), Some(n)) if o != n => {
                self.push(Activity::Osd(Osd::Brightness { pct: n }), now_ms);
                self.enabled
            }
            _ => false,
        }
    }

    /// The input method changed from `old` to `new`: the 한/EN flash, on a switch after the first value (V6).
    pub fn ime(&mut self, old: Option<Ime>, new: Option<Ime>, now_ms: u64) -> bool {
        match (old, new) {
            (Some(o), Some(n)) if o != n => {
                self.push(Activity::Ime(n), now_ms);
                self.enabled
            }
            _ => false,
        }
    }

    /// The battery changed from `old` to `new` (V6): plugging in shows the charging animation (at most once in
    /// [`CHARGE_EVERY_MS`]); unplugging drops it. Dropping below [`LOW_PCT`] while discharging warns once; the
    /// warning re-arms once the level is above [`LOW_PCT`] again. Nothing fires on the first value. True when the
    /// queue changed.
    pub fn battery(&mut self, old: Option<Battery>, new: Option<Battery>, now_ms: u64) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(n) = new else { return false };
        let before = self.queue.clone();
        if let Some(o) = old {
            if n.plugged && !o.plugged {
                self.drop_kind(1);
                if self.last_charge_ms.is_none_or(|t| now_ms.saturating_sub(t) >= CHARGE_EVERY_MS) {
                    self.last_charge_ms = Some(now_ms);
                    self.push(Activity::Charging { pct: n.pct }, now_ms);
                }
            } else if !n.plugged && o.plugged {
                self.drop_kind(3);
            }
            if self.low_armed && !n.plugged && o.pct >= LOW_PCT && n.pct < LOW_PCT {
                self.low_armed = false;
                self.push(Activity::LowBattery { pct: n.pct }, now_ms);
            }
        }
        if n.pct > LOW_PCT {
            self.low_armed = true;
        }
        self.queue != before
    }

    /// A 5G update at `now_ms`: rings, the running flag, and the notes to show (none for a baseline message).
    pub fn ue(&mut self, u: UeUpdate, now_ms: u64) -> Vec<UeNote> {
        if !self.enabled {
            return Vec::new();
        }
        if !u.running {
            // the log stopped: nothing to show, and the next start is a new baseline anyway
            self.live = UeLive { core_ok: u.core_ok, rndis: u.rndis, ..UeLive::default() };
            self.bler.clear();
            return Vec::new();
        }
        if u.baseline {
            self.live.rsrp.clear();
            self.live.sinr.clear();
            self.bler.clear();
            self.last_event = 0;
        }
        self.live.running = true;
        self.live.rndis = u.rndis;
        self.live.core_ok = u.core_ok;
        for (t, v) in u.rsrp {
            self.live.rsrp.insert(t, v);
        }
        for (t, v) in u.sinr {
            self.live.sinr.insert(t, v);
        }
        for (t, v) in u.bler {
            self.bler.insert(t, v);
        }
        let newest = u.events.iter().map(|e| e.id).max().unwrap_or(0);
        let mut notes: Vec<UeNote> = Vec::new();
        if !u.baseline {
            for e in u.events.iter().filter(|e| e.id > self.last_event) {
                if let Some(n) = self.note_of(e) {
                    // one per category: the newest replaces the last
                    notes.retain(|o| o.category != n.category);
                    notes.push(n);
                }
            }
            let run = self.bler.run_at_least(self.bler_alarm_pct);
            if run >= BLER_RUN_S && self.last_alarm_ms.is_none_or(|t| now_ms.saturating_sub(t) >= BLER_EVERY_MS) {
                self.last_alarm_ms = Some(now_ms);
                let now = self.bler.last().map_or(0.0, |p| p.1);
                notes.push(UeNote {
                    category: UeCategory::Bler,
                    title: "High BLER".into(),
                    body: format!("CRC BLER ≥ {:.0} % for {run} s (now {now:.1} %)", self.bler_alarm_pct),
                });
            }
        }
        self.last_event = self.last_event.max(newest);
        notes
    }

    /// The note an RRC or 5GMM event makes, if it is one of the connection's milestones.
    fn note_of(&self, e: &UeEvent) -> Option<UeNote> {
        let radio = || {
            let r = self.live.rsrp.last().map(|p| format!("RSRP {:.0} dBm", p.1));
            let s = self.live.sinr.last().map(|p| format!("SINR {:.0} dB", p.1));
            [r, s].into_iter().flatten().collect::<Vec<_>>().join(" · ")
        };
        let (category, title, body) = match e.group.as_str() {
            "RRC" => {
                let name = e.msg.split(" \u{203a} ").next().unwrap_or("");
                let title = match name {
                    "rrcSetupComplete" | "rrcResumeComplete" => "RRC connected",
                    "rrcReestablishmentComplete" => "RRC re-established",
                    "rrcRelease" => "RRC released",
                    "rrcReject" => "RRC rejected",
                    _ => return None,
                };
                (UeCategory::Rrc, title, if title == "RRC released" { name.to_string() } else { radio() })
            }
            "NAS-5GMM" => {
                let title = match e.kind.as_str() {
                    "registration_accept" => "Registered",
                    "registration_reject" => "Registration rejected",
                    "deregistration_request_ue_orig" | "deregistration_request_ue_term" => "Deregistered",
                    _ => return None,
                };
                let body = e.cause.clone().unwrap_or_else(|| e.kind.replace('_', " "));
                (UeCategory::Gmm, title, body)
            }
            _ => return None,
        };
        Some(UeNote { category, title: title.into(), body })
    }

    /// The camera and microphone users changed.
    pub fn set_privacy(&mut self, p: Privacy) {
        if self.enabled {
            self.privacy = p;
        }
    }

    /// The activity the notch shows now over the island's state `st`, if any wins (see the module docs).
    #[must_use]
    pub fn shown(&self, st: &AppState) -> Option<Activity> {
        if !self.enabled || !st.fresh.is_empty() || st.feedback.is_some() {
            return None;
        }
        if st.hovered {
            // the user's own view wins; with no notifications to list and no player, the hover opens the 5G view
            return (st.notes.is_empty() && st.media.is_none() && self.live.running).then_some(Activity::Ue { expanded: true });
        }
        if let Some(e) = self.queue.first() {
            return Some(e.a.clone());
        }
        if self.cell_until_ms.is_some() {
            return Some(Activity::Cell);
        }
        self.live.running.then_some(Activity::Ue { expanded: false })
    }

    /// The timed queue is nonempty: the caller keeps ticking. Cell has its own absolute wakeup.
    #[must_use]
    pub fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    /// What is shown over `st` moves on its own (the charging animation): the caller keeps asking for frames.
    #[must_use]
    pub fn animating(&self, st: &AppState) -> bool {
        matches!(self.shown(st), Some(Activity::Charging { .. }))
    }

    /// The dots beside the notch.
    #[must_use]
    pub fn privacy(&self) -> &Privacy {
        &self.privacy
    }

    /// The 5G live view's data.
    #[must_use]
    pub fn ue_live(&self) -> &UeLive {
        &self.live
    }
}

/// The pill's size at 100 % (logical px) while it shows `a`: wider than the compact notch for an OSD, taller for
/// the cellular and expanded 5G views.
#[must_use]
pub fn size(a: &Activity) -> (f32, f32) {
    match a {
        Activity::Osd(_) | Activity::LowBattery { .. } | Activity::Charging { .. } => (300.0, 28.0),
        Activity::Ime(_) => (112.0, 64.0),
        Activity::Cell => (340.0, 132.0),
        Activity::Ue { expanded: false } => (256.0, 28.0),
        Activity::Ue { expanded: true } => (380.0, 132.0),
    }
}

/// One `/data` body (also each `/events` message's data), as far as the island reads it (V2: only these parts are
/// deserialised; everything else is skipped).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UeData {
    /// `server`: the dashboard core's id; a new one starts a new baseline.
    pub core: String,
    /// The bar's item from `status` (None: an empty `status`, nothing collected).
    pub status: Option<Ue>,
    /// The 5G part (`baseline` false: the reader decides it). Series are cut to the last [`WINDOW_S`] seconds,
    /// events to the RRC and 5GMM groups.
    pub update: UeUpdate,
}

/// `status.rndis`'s longest, in chars.
const RNDIS_MAX: usize = 32;

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawData {
    server: Option<String>,
    logs: RawLogs,
    status: Option<serde_json::Map<String, serde_json::Value>>,
    series: RawSeries,
    events: Vec<RawEvent>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawLogs {
    running: Option<bool>,
}

type Points = Vec<(f64, Option<f64>)>;

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawSeries {
    rsrp_dbm: Points,
    sinr_db: Points,
    crc_bler_new_pct: Points,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawEvent {
    id: u64,
    t: Option<f64>,
    group: String,
    msg: String,
    kind: String,
    fields: Option<RawFields>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawFields {
    cause_5gmm: Option<serde_json::Value>,
}

impl UeData {
    /// Parses a `/data` body; None when it is not one.
    #[must_use]
    pub fn parse(body: &[u8]) -> Option<Self> {
        let raw: RawData = serde_json::from_slice(body).ok()?;
        let status = raw.status.as_ref().and_then(bar_status);
        let s = raw.status.unwrap_or_default();
        let update = UeUpdate {
            running: raw.logs.running.unwrap_or(false),
            baseline: false,
            rndis: s.get("rndis").and_then(serde_json::Value::as_str).unwrap_or_default().chars().take(RNDIS_MAX).collect(),
            core_ok: s.get("core_ping").and_then(serde_json::Value::as_bool),
            rsrp: window(&raw.series.rsrp_dbm),
            sinr: window(&raw.series.sinr_db),
            bler: window(&raw.series.crc_bler_new_pct),
            events: raw
                .events
                .into_iter()
                .filter(|e| matches!(e.group.as_str(), "RRC" | "NAS-5GMM"))
                .map(|e| UeEvent {
                    cause: e.fields.and_then(|f| f.cause_5gmm).as_ref().and_then(cause_text),
                    id: e.id,
                    t: e.t.unwrap_or_default(),
                    group: e.group,
                    msg: e.msg,
                    kind: e.kind,
                })
                .collect(),
        };
        Some(Self { core: raw.server.unwrap_or_default(), status, update })
    }
}

/// The bar's item from a `status` object (None: empty).
fn bar_status(s: &serde_json::Map<String, serde_json::Value>) -> Option<Ue> {
    if s.is_empty() {
        return None;
    }
    let round = |k: &str| {
        let n = s.get(k)?.as_f64().filter(|n| n.is_finite())?;
        #[expect(clippy::cast_possible_truncation, reason = "clamped to i32's range first")]
        Some(n.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32)
    };
    Some(Ue {
        rndis: s.get("rndis").and_then(serde_json::Value::as_str).unwrap_or_default().chars().take(RNDIS_MAX).collect(),
        core_ok: s.get("core_ping").and_then(serde_json::Value::as_bool),
        rsrp_dbm: round("rsrp_dbm"),
        sinr_db: round("sinr_db"),
    })
}

/// The points of the last [`WINDOW_S`] seconds up to the newest one, as (second, value); nulls and nonsense left out.
fn window(pts: &Points) -> Vec<(u64, f32)> {
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "log seconds: positive, far below u64::MAX")]
    let all = pts.iter().filter_map(|&(t, v)| Some((t.is_finite().then_some(t)?.max(0.0) as u64, v.filter(|v| v.is_finite())? as f32)));
    let newest = all.clone().map(|p| p.0).max().unwrap_or(0);
    all.filter(|p| p.0.saturating_add(WINDOW_S) > newest).collect()
}

/// `fields.cause_5gmm` (a number) as "#7 5GS services not allowed".
fn cause_text(v: &serde_json::Value) -> Option<String> {
    let n = v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())?;
    let name = match n {
        3 => "Illegal UE",
        5 => "PEI not accepted",
        6 => "Illegal ME",
        7 => "5GS services not allowed",
        9 => "UE identity cannot be derived by the network",
        10 => "Implicitly de-registered",
        11 => "PLMN not allowed",
        12 => "Tracking area not allowed",
        13 => "Roaming not allowed in this tracking area",
        15 => "No suitable cells in tracking area",
        20 => "MAC failure",
        21 => "Synch failure",
        22 => "Congestion",
        23 => "UE security capabilities mismatch",
        24 => "Security mode rejected, unspecified",
        26 => "Non-5G authentication unacceptable",
        27 => "N1 mode not allowed",
        28 => "Restricted service area",
        31 => "Redirection to EPC required",
        62 => "No network slices available",
        65 => "Maximum number of PDU sessions reached",
        72 => "Non-3GPP access to 5GCN not allowed",
        73 => "Serving network not authorized",
        90 => "Payload was not forwarded",
        91 => "DNN not supported in this slice",
        92 => "Insufficient user-plane resources",
        95 => "Semantically incorrect message",
        96 => "Invalid mandatory information",
        97 => "Message type non-existent",
        98 => "Message type not compatible with the protocol state",
        99 => "Information element non-existent",
        100 => "Conditional IE error",
        101 => "Message not compatible with the protocol state",
        111 => "Protocol error, unspecified",
        _ => return Some(format!("#{n}")),
    };
    Some(format!("#{n} {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Note, island::Feedback};

    fn on() -> Activities {
        Activities::new(true, 10.0)
    }

    #[test]
    fn cell_opens_only_with_a_modem_and_closes_on_click_or_disappearance() {
        let st = AppState::default();
        let mut a = on();
        assert!(!a.toggle_cell(0));
        a.set_cell(Some(Cell::default()));
        assert!(a.toggle_cell(1));
        assert_eq!(a.shown(&st), Some(Activity::Cell));
        assert_eq!(a.cell_deadline(), Some(30_001));
        assert!(a.toggle_cell(2));
        assert_eq!(a.shown(&st), None);
        a.toggle_cell(3);
        a.set_cell(None);
        a.set_cell(Some(Cell::default()));
        assert_eq!(a.shown(&st), None, "a reappearing modem does not reopen the view");
        assert_eq!(a.cell_deadline(), None);
    }

    #[test]
    fn cell_beats_ue_live_until_its_absolute_expiry() {
        let st = AppState::default();
        let mut a = on();
        a.set_cell(Some(Cell::default()));
        a.ue(running(true), 10);
        a.toggle_cell(100);
        a.tick(30_099);
        assert_eq!(a.shown(&st), Some(Activity::Cell));
        a.tick(30_100);
        assert_eq!(a.shown(&st), Some(Activity::Ue { expanded: false }));
        assert_eq!(a.cell_deadline(), None);
    }

    #[test]
    fn cell_expires_even_while_a_banner_preempts_it() {
        let mut a = on();
        a.set_cell(Some(Cell::default()));
        a.toggle_cell(100);
        let banner = AppState { fresh: vec![Note::default()], ..AppState::default() };
        assert_eq!(a.shown(&banner), None);
        assert_eq!(a.cell_deadline(), Some(30_100), "the timer still wakes us with the banner up");
        a.tick(30_101);
        assert_eq!(a.shown(&AppState::default()), None);
        assert_eq!(a.cell_deadline(), None);
    }

    fn bat(pct: u8, plugged: bool) -> Option<Battery> {
        Some(Battery { pct, charging: plugged, full: false, plugged })
    }

    fn vol(pct: u8) -> Option<Volume> {
        Some(Volume { pct, muted: false })
    }

    fn running(baseline: bool) -> UeUpdate {
        UeUpdate { running: true, baseline, ..UeUpdate::default() }
    }

    fn ev(id: u64, group: &str, msg: &str, kind: &str) -> UeEvent {
        UeEvent { id, t: 1.0, group: group.into(), msg: msg.into(), kind: kind.into(), cause: None }
    }

    #[test]
    fn nothing_fires_on_the_first_value() {
        let mut a = on();
        assert!(!a.volume(None, vol(40), 0));
        assert!(!a.brightness(None, Some(50), 0));
        assert!(!a.ime(None, Some(Ime::Hangul), 0));
        assert!(!a.battery(None, bat(10, true), 0), "plugged and low at start: neither");
        assert!(!a.battery(None, bat(10, false), 0));
        assert_eq!(a.shown(&AppState::default()), None);
        assert!(!a.waiting());
        // after the first value, a change does
        assert!(a.volume(vol(40), vol(45), 10));
        assert_eq!(a.shown(&AppState::default()), Some(Activity::Osd(Osd::Volume { pct: 45, muted: false })));
        assert!(!a.volume(vol(45), vol(45), 20), "no change, no OSD");
    }

    #[test]
    fn off_shows_and_keeps_nothing() {
        let mut a = Activities::new(false, 10.0);
        assert!(!a.volume(vol(1), vol(2), 0));
        a.push(Activity::Ime(Ime::Latin), 0);
        a.set_privacy(Privacy { camera: true, mic: vec![] });
        assert!(a.ue(UeUpdate { events: vec![ev(5, "RRC", "rrcRelease", "rrcRelease")], ..running(false) }, 0).is_empty());
        assert_eq!(a.shown(&AppState::default()), None);
        assert!(!a.waiting() && !a.privacy().camera && !a.ue_live().running);
    }

    #[test]
    fn each_timed_activity_runs_for_its_length() {
        for (act, ms) in [
            (Activity::Osd(Osd::Brightness { pct: 3 }), OSD_MS),
            (Activity::LowBattery { pct: 19 }, LOW_BATTERY_MS),
            (Activity::Ime(Ime::Hangul), IME_MS),
            (Activity::Charging { pct: 50 }, CHARGING_MS),
        ] {
            let mut a = on();
            a.push(act.clone(), 1_000);
            a.tick(1_000 + ms - 1);
            assert_eq!(a.shown(&AppState::default()), Some(act.clone()));
            a.tick(1_000 + ms);
            assert_eq!(a.shown(&AppState::default()), None, "{act:?}");
            assert!(!a.waiting());
        }
    }

    #[test]
    fn the_queue_shows_the_highest_and_resumes_the_rest() {
        let st = AppState::default();
        let mut a = on();
        a.push(Activity::Charging { pct: 40 }, 0);
        assert!(a.animating(&st));
        a.tick(1_000);
        a.push(Activity::Ime(Ime::Latin), 1_000);
        a.push(Activity::Osd(Osd::Volume { pct: 10, muted: true }), 1_000);
        assert_eq!(a.shown(&st), Some(Activity::Osd(Osd::Volume { pct: 10, muted: true })));
        assert!(!a.animating(&st), "the charging animation is not on show");
        a.tick(2_500);
        assert_eq!(a.shown(&st), Some(Activity::Ime(Ime::Latin)), "the OSD ran out: the flash");
        a.tick(3_300);
        assert_eq!(a.shown(&st), Some(Activity::Charging { pct: 40 }), "then the charging animation's last 1.5 s");
        a.tick(4_700);
        assert!(a.shown(&st).is_some());
        a.tick(4_800);
        assert_eq!(a.shown(&st), None);
        // a newer OSD restarts its time; one of the same kind replaces the old
        a.push(Activity::Osd(Osd::Brightness { pct: 1 }), 10_000);
        a.push(Activity::Osd(Osd::Brightness { pct: 2 }), 11_000);
        a.tick(12_400);
        assert_eq!(a.shown(&st), Some(Activity::Osd(Osd::Brightness { pct: 2 })));
    }

    #[test]
    fn a_flash_held_back_too_long_is_dropped() {
        let mut a = on();
        a.push(Activity::Ime(Ime::Hangul), 0);
        // the volume key held: one OSD after another for 3 s
        for t in (0..=3_000).step_by(200) {
            a.push(Activity::Osd(Osd::Volume { pct: (t / 100) as u8, muted: false }), t);
        }
        a.tick(4_500);
        assert_eq!(a.shown(&AppState::default()), None, "the flash went stale under the OSDs");
    }

    #[test]
    fn banner_hover_and_feedback_win_over_activities() {
        let mut a = on();
        a.ue(running(true), 0);
        a.push(Activity::Osd(Osd::Brightness { pct: 50 }), 0);
        let note = Note { id: 1, app: "x".into(), ..Note::default() };
        let banner = AppState { fresh: vec![note.clone()], notes: vec![note.clone()], ..AppState::default() };
        assert_eq!(a.shown(&banner), None, "the banner");
        let hover = AppState { hovered: true, notes: vec![note], ..AppState::default() };
        assert_eq!(a.shown(&hover), None, "the list");
        let feedback = AppState { feedback: Some(Feedback::Workspace), ..AppState::default() };
        assert_eq!(a.shown(&feedback), None, "feedback");
        // the track drop-down is music: below every activity
        let track = AppState { auto_open_until_ms: Some(9_000), mode: crate::island::UiMode::Open, ..AppState::default() };
        assert_eq!(a.shown(&track), Some(Activity::Osd(Osd::Brightness { pct: 50 })));
        a.tick(2_000);
        assert_eq!(a.shown(&track), Some(Activity::Ue { expanded: false }), "5G over music");
        let empty_hover = AppState { hovered: true, ..AppState::default() };
        assert_eq!(a.shown(&empty_hover), Some(Activity::Ue { expanded: true }), "hovering the 5G view expands it");
        let media = Some(crate::Media { title: "Song".into(), playing: true, ..crate::Media::default() });
        let music_hover = AppState { hovered: true, media, ..AppState::default() };
        assert_eq!(a.shown(&music_hover), None, "hovering a playing track shows the player, not 5G");
    }

    #[test]
    fn charging_animates_only_while_on_show() {
        let mut a = on();
        a.push(Activity::Charging { pct: 40 }, 0);
        assert!(a.animating(&AppState::default()));
        let note = Note { id: 1, app: "x".into(), ..Note::default() };
        let banner = AppState { fresh: vec![note.clone()], notes: vec![note], ..AppState::default() };
        assert!(!a.animating(&banner), "under the banner");
        assert!(!a.animating(&AppState { hovered: true, ..AppState::default() }), "under the hover");
        assert!(!a.animating(&AppState { feedback: Some(Feedback::Workspace), ..AppState::default() }), "under feedback");
    }

    #[test]
    fn five_g_never_ticks() {
        let mut a = on();
        a.ue(UeUpdate { rsrp: vec![(100, -90.0)], ..running(true) }, 0);
        assert_eq!(a.shown(&AppState::default()), Some(Activity::Ue { expanded: false }));
        assert!(!a.waiting() && !a.animating(&AppState::default()));
        a.ue(UeUpdate::default(), 10);
        assert_eq!(a.shown(&AppState::default()), None, "logs stopped");
        assert!(a.ue_live().rsrp.is_empty());
    }

    #[test]
    fn plugging_in_shows_charging_at_most_every_30_s() {
        let mut a = on();
        a.battery(None, bat(50, false), 0);
        // UPower State 1 (charging), 4 (full) and 5 (pending charge) are all plugged
        assert!(a.battery(bat(50, false), bat(50, true), 1_000));
        assert_eq!(a.shown(&AppState::default()), Some(Activity::Charging { pct: 50 }));
        assert!(a.battery(bat(50, true), bat(50, false), 1_500), "unplugged: gone");
        assert_eq!(a.shown(&AppState::default()), None);
        assert!(!a.battery(bat(50, false), bat(50, true), 20_000), "within 30 s of the last");
        a.battery(bat(50, true), bat(50, false), 25_000);
        assert!(a.battery(bat(50, false), bat(51, true), 31_000));
        assert!(!a.battery(bat(51, true), bat(52, true), 40_000), "charging on: no new edge");
    }

    #[test]
    fn low_battery_warns_once_per_crossing() {
        let mut a = on();
        a.battery(None, bat(21, false), 0);
        assert!(!a.battery(bat(21, false), bat(20, false), 1));
        assert!(a.battery(bat(20, false), bat(19, false), 2));
        assert_eq!(a.shown(&AppState::default()), Some(Activity::LowBattery { pct: 19 }));
        a.tick(10_000);
        assert!(!a.battery(bat(19, false), bat(20, false), 10_001));
        assert!(!a.battery(bat(20, false), bat(19, false), 10_002), "not re-armed at 20 %");
        a.battery(bat(19, false), bat(21, false), 10_003);
        assert!(a.battery(bat(21, false), bat(15, false), 10_004), "re-armed above 20 %");
        // plugged: no warning; starting low: none either
        let mut b = on();
        b.battery(None, bat(30, true), 0);
        assert!(!b.battery(bat(30, true), bat(19, true), 1));
        let mut c = on();
        c.battery(None, bat(15, false), 0);
        assert!(!c.battery(bat(15, false), bat(14, false), 1));
        // plugging in ends the warning
        a.battery(bat(15, false), bat(15, true), 10_005);
        assert_eq!(a.shown(&AppState::default()), Some(Activity::Charging { pct: 15 }));
    }

    #[test]
    fn rings_replace_overlap_and_drop_what_leaves_the_window() {
        let mut r = Ring::default();
        for t in 100..105 {
            r.insert(t, t as f32);
        }
        // the stream resends the last 3 s: the same seconds are replaced, not added
        for t in 102..106 {
            r.insert(t, -(t as f32));
        }
        assert_eq!(r.values(), [100.0, 101.0, -102.0, -103.0, -104.0, -105.0]);
        r.insert(101, 7.0);
        r.insert(99, 9.0);
        assert_eq!(r.values()[..3], [9.0, 100.0, 7.0], "a late second goes into its place");
        r.insert(108, 1.0);
        assert_eq!(r.points().map(|p| p.0).collect::<Vec<_>>(), [99, 100, 101, 102, 103, 104, 105, 108], "a gap stays a gap");
        r.insert(160, 2.0);
        assert_eq!(r.points().map(|p| p.0).collect::<Vec<_>>(), [101, 102, 103, 104, 105, 108, 160], "the last 60 s");
        r.insert(100, 3.0);
        assert_eq!(r.points().len(), 7, "older than the window: ignored");
        r.insert(400, 4.0);
        assert_eq!(r.values(), [4.0], "after a long gap only the new");
        r.insert(401, f32::NAN);
        assert_eq!(r.points().len(), 1);
        let mut full = Ring::default();
        (0..500).for_each(|t| full.insert(t, 0.0));
        assert_eq!(full.points().len() as u64, WINDOW_S);
    }

    #[test]
    fn bler_alarms_after_five_seconds_in_a_row_once_a_minute() {
        let mut a = on();
        let bler = |pts: &[(u64, f32)]| UeUpdate { bler: pts.to_vec(), ..running(false) };
        a.ue(UeUpdate { bler: vec![(1, 50.0), (2, 50.0), (3, 50.0), (4, 50.0), (5, 50.0)], ..running(true) }, 0);
        assert_eq!(a.last_alarm_ms, None, "not on the baseline");
        assert!(a.ue(bler(&[(6, 5.0)]), 100).is_empty());
        assert!(a.ue(bler(&[(7, 12.0), (8, 12.0), (9, 12.0), (10, 12.0)]), 200).is_empty(), "four seconds");
        let n = a.ue(bler(&[(10, 12.0), (11, 10.0)]), 300);
        assert_eq!(n.len(), 1);
        assert_eq!((n[0].category, n[0].title.as_str()), (UeCategory::Bler, "High BLER"));
        assert!(a.ue(bler(&[(12, 30.0)]), 30_000).is_empty(), "once a minute");
        assert_eq!(a.ue(bler(&[(13, 30.0)]), 60_300).len(), 1);
        // a missing second resets the run; a replaced second counts as itself
        let mut b = on();
        b.ue(running(true), 0);
        assert!(b.ue(bler(&[(1, 20.0), (2, 20.0), (4, 20.0), (5, 20.0), (6, 20.0), (7, 20.0)]), 1).is_empty(), "3 is missing");
        assert_eq!(b.ue(bler(&[(8, 20.0)]), 2).len(), 1);
        let mut c = on();
        c.ue(running(true), 0);
        assert!(c.ue(bler(&[(1, 20.0), (2, 20.0), (3, 20.0), (4, 20.0), (5, 20.0), (5, 1.0)]), 1).is_empty(), "5 replaced below");
    }

    #[test]
    fn events_notify_after_the_baseline_one_per_category() {
        let mut a = on();
        let base = UeUpdate { events: vec![ev(10, "RRC", "rrcRelease", "rrcRelease")], ..running(true) };
        assert!(a.ue(base, 0).is_empty(), "the baseline is history");
        let u = UeUpdate {
            rsrp: vec![(5, -95.4)],
            events: vec![
                ev(9, "RRC", "rrcSetupComplete", "rrcSetupComplete"),
                ev(11, "RRC", "rrcSetupComplete \u{203a} registration_request", "registration_request"),
                ev(12, "NAS-5GMM", "registration_accept", "registration_accept"),
                ev(13, "RRC", "rrcSetup", "rrcSetup"),
                ev(14, "RRC", "measurementReport", "measurementReport"),
            ],
            ..running(false)
        };
        let n = a.ue(u, 1);
        assert_eq!(n.len(), 2, "{n:?}");
        assert_eq!((n[0].category, n[0].title.as_str(), n[0].body.as_str()), (UeCategory::Rrc, "RRC connected", "RSRP -95 dBm"));
        assert_eq!((n[1].category, n[1].title.as_str()), (UeCategory::Gmm, "Registered"));
        let mut reject = ev(15, "NAS-5GMM", "registration_reject", "registration_reject");
        reject.cause = Some("#7 5GS services not allowed".into());
        let u = UeUpdate { events: vec![reject, ev(16, "RRC", "rrcRelease", "rrcRelease"), ev(12, "NAS-5GMM", "x", "registration_accept")], ..running(false) };
        let n = a.ue(u, 2);
        let got: Vec<(&str, &str)> = n.iter().map(|n| (n.title.as_str(), n.body.as_str())).collect();
        assert_eq!(got, [("Registration rejected", "#7 5GS services not allowed"), ("RRC released", "rrcRelease")], "old id 12 again: nothing");
        // a new core's baseline forgets the old ids
        assert!(a.ue(UeUpdate { events: vec![ev(2, "RRC", "rrcRelease", "rrcRelease")], ..running(true) }, 3).is_empty());
        assert_eq!(a.ue(UeUpdate { events: vec![ev(3, "RRC", "rrcReject", "rrcReject")], ..running(false) }, 4)[0].title, "RRC rejected");
    }

    #[test]
    fn data_bodies_parse_partially() {
        let body = br#"{"server": "19abc", "series": {"dl_mbps": [[1, 2.0]], "rsrp_dbm": [[1764000000, -95.5], [1764000001, null], [1764000070, -90]],
            "sinr_db": [[1764000070, 12.25]], "crc_fail_new": [[1, 1]], "crc_bler_new_pct": [[1764000070, 33.3]]},
            "events": [{"id": 4, "t": 1764000069.5, "code": "0xB80A", "group": "NAS-5GMM", "dir": "DL", "msg": "registration_reject",
                        "kind": "registration_reject", "valid": true, "checks": [["x", true, ""]], "fields": {"cause_5gmm": 7, "x": [1]}, "rules": []},
                       {"id": 5, "t": 1764000070.0, "group": "RACH", "msg": "rach", "kind": "rach"}],
            "history_s": 3600, "logs": {"phase": "run", "running": true}, "stats": {"frames": 3},
            "actions": [], "iq": null, "status": {"rndis": "up", "core_ping": true, "rsrp_dbm": -93.6, "sinr_db": 12.4}, "replay": null, "now": 5}"#;
        let d = UeData::parse(body).unwrap();
        assert_eq!(d.core, "19abc");
        assert_eq!(d.status, Some(Ue { rndis: "up".into(), core_ok: Some(true), rsrp_dbm: Some(-94), sinr_db: Some(12) }));
        let u = &d.update;
        assert!(u.running && !u.baseline);
        assert_eq!((u.rndis.as_str(), u.core_ok), ("up", Some(true)));
        assert_eq!(u.rsrp, [(1_764_000_070, -90.0)], "nulls out, and only the last 60 s");
        assert_eq!(u.sinr, [(1_764_000_070, 12.25)]);
        assert_eq!(u.bler, [(1_764_000_070, 33.3)]);
        assert_eq!(u.events.len(), 1, "RACH is not ours");
        assert_eq!(u.events[0].cause.as_deref(), Some("#7 5GS services not allowed"));
        // the idle poll's tiny body, an empty status, nonsense
        let idle = UeData::parse(br#"{"server": "1a", "series": {}, "events": [], "logs": {}, "status": {}}"#).unwrap();
        assert_eq!((idle.status, idle.update.running), (None, false));
        assert_eq!(UeData::parse(b"<html>"), None);
        let partial = UeData::parse(br#"{"status": {"rndis": "searching for the device on every usb port", "rsrp_dbm": null}}"#).unwrap();
        let s = partial.status.unwrap();
        assert_eq!((s.rndis.chars().count(), s.core_ok, s.rsrp_dbm), (RNDIS_MAX, None, None), "clipped; nulls are absent");
    }

    #[test]
    fn sizes_fit_the_island_surface() {
        for a in [
            Activity::Osd(Osd::Volume { pct: 1, muted: false }),
            Activity::LowBattery { pct: 1 },
            Activity::Ime(Ime::Hangul),
            Activity::Charging { pct: 1 },
            Activity::Ue { expanded: false },
            Activity::Ue { expanded: true },
        ] {
            let (w, h) = size(&a);
            assert!(w > 100.0 && w <= 460.0 && h >= 28.0, "{a:?}");
        }
    }
}
