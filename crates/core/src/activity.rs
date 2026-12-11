//! Live activities in the compact notch (milestone 4, W1 owns this file): the volume / brightness OSD, the 한/EN flash,
//! charging and low battery, and the 5G live view while the UE dashboard collects a log; plus the camera and
//! microphone dots beside the notch.
//!
//! Priority, highest first (V7): notification banner > the user's hover / open list > feedback > OSD (1.5 s) > low
//! battery (3 s) > IME flash (0.8 s) > charging (2.5 s) > 5G live > music (the track drop-down counts as music).
//! [`Activities::shown`] applies it against the island's [`AppState`]; the island never loses a banner to an activity.
//!
//! Frozen for the other slices: the names and signatures of the pub items below (their bodies and private fields are
//! W1's). The platform side feeds [`Activities`] through `linux/activity.rs`; the island (`island_platform::Island`)
//! sizes the pill with [`size`] and `island_draw` draws [`Activity`] in place of the compact notch.

use crate::{bar::Ime, island::AppState};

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
    /// The UE dashboard collects a log: RSRP and its sparkline; `expanded` adds SINR and the RNDIS / core state. The
    /// samples are in [`Activities::ue`]. Sample-driven: no deadline.
    Ue { expanded: bool },
}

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
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ring {
    // contract stub (W1): fields are W1's (at most 60 samples)
}

impl Ring {
    /// The values oldest first.
    #[must_use]
    pub fn values(&self) -> Vec<f32> {
        todo!("contract stub (W1)")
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

/// Every activity's state: the queue and its timers, the triggers' last values (V6: no trigger before the first
/// value), the 5G rings and the BLER rule, the privacy dots. Changed only through its methods, on the main thread;
/// time is the island reducer's `now_ms`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Activities {
    // contract stub (W1): fields are W1's
}

impl Activities {
    /// `enabled`: `[island] activities` (off: [`Activities::shown`] is always None and nothing is kept);
    /// `bler_alarm_pct`: `[ue] bler_alarm_pct`.
    #[must_use]
    pub fn new(enabled: bool, bler_alarm_pct: f32) -> Self {
        // contract stub (W1): nothing ever shows
        let _ = (enabled, bler_alarm_pct);
        Self::default()
    }

    /// An activity happened at `now_ms` (the platform's triggers decided it is news).
    pub fn push(&mut self, a: Activity, now_ms: u64) {
        // contract stub (W1)
        let _ = (a, now_ms);
    }

    /// Time passed: drops what has run out.
    pub fn tick(&mut self, now_ms: u64) {
        // contract stub (W1)
        let _ = now_ms;
    }

    /// A 5G update at `now_ms`: rings, the running flag, and the notes to show (none for a baseline message).
    pub fn ue(&mut self, u: UeUpdate, now_ms: u64) -> Vec<UeNote> {
        // contract stub (W1)
        let _ = (u, now_ms);
        Vec::new()
    }

    /// The camera and microphone users changed.
    pub fn set_privacy(&mut self, p: Privacy) {
        // contract stub (W1)
        let _ = p;
    }

    /// The activity the notch shows now over the island's state `st`, if any wins (see the module docs).
    #[must_use]
    pub fn shown(&self, st: &AppState) -> Option<Activity> {
        // contract stub (W1): none
        let _ = st;
        None
    }

    /// A deadline is pending (an OSD, a flash...): the caller keeps ticking. Never true for 5G alone (V3).
    #[must_use]
    pub fn waiting(&self) -> bool {
        // contract stub (W1)
        false
    }

    /// Something shown moves on its own (the charging animation): the caller keeps asking for frames.
    #[must_use]
    pub fn animating(&self) -> bool {
        // contract stub (W1)
        false
    }

    /// The dots beside the notch.
    #[must_use]
    pub fn privacy(&self) -> &Privacy {
        // contract stub (W1): nobody
        static NOBODY: Privacy = Privacy { camera: false, mic: Vec::new() };
        &NOBODY
    }

    /// The 5G live view's data.
    #[must_use]
    pub fn ue_live(&self) -> &UeLive {
        todo!("contract stub (W1)")
    }
}

/// The pill's size at 100 % (logical px) while it shows `a`: wider than the compact notch for an OSD, taller for the
/// expanded 5G view.
#[must_use]
pub fn size(a: &Activity) -> (f32, f32) {
    let _ = a;
    todo!("contract stub (W1)")
}
