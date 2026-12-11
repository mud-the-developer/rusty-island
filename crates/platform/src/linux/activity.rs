//! The live activities' platform side (milestone 4, W1 owns this file): turns the desk's parts and W1's readers into
//! `island_core::activity::Activities` updates on the main thread, injects the 5G notes, and redraws the island.
//!
//! Frozen hooks (called from `mod.rs`): [`App::activity_part`] before every part is applied, [`App::activity_msg`]
//! for W1's own messages, [`App::osd`] for `rusty-island osd`. V6: only Some → Some changes after the first value
//! fire (no OSD, IME flash or charging at start); the rules live in `Activities`. While the control center is open
//! its own sliders show the levels, so volume and brightness changes show no OSD then. After changing
//! `self.island.activities`, `self.activities_changed()` (Main's, in `mod.rs`) keeps the `Tick` timer running while
//! an activity waits for its deadline and redraws the island. 5G notes go out with `self.ctl.inject_note` (slot:
//! `UeCategory::slot`).

use super::{
    App, backlight,
    desk::{DeskMsg, InjectNote, OsdKind},
};
use island_core::{
    Urgency,
    activity::{Activity, Osd, Privacy, UeUpdate},
};

/// W1's readers' messages ([`DeskMsg::Activity`]).
#[derive(Debug, Clone)]
pub enum ActivityMsg {
    /// A capture device is open (true) or none is (`privacy.rs`, debounced 1 s).
    Camera(bool),
    /// The apps recording now; empty: none (`privacy.rs`, from `pactl` source outputs).
    Mic(Vec<String>),
    /// A 5G update (`uesse.rs`).
    Ue(UeUpdate),
}

/// W1's main-thread state beside `Island::activities`: none, every rule's state is in `Activities` (where it is
/// tested). The contract's `App::live` field holds it until Main drops the field.
#[derive(Debug, Default)]
pub(super) struct Live {}

impl App {
    /// A reader's part is about to be applied to the desk (`self.desk.parts` / `self.desk.brightness` still hold the
    /// old values): the volume, brightness, input method and battery triggers.
    pub(super) fn activity_part(&mut self, part: &DeskMsg) {
        let Live {} = self.live;
        let now = self.now();
        let levels = !self.desk.parts.center_open;
        let a = &mut self.island.activities;
        let changed = match part {
            DeskMsg::Audio(v) if levels => a.volume(self.desk.parts.volume, *v, now),
            DeskMsg::Brightness(b) if levels => a.brightness(self.desk.brightness, *b, now),
            DeskMsg::Ime(i) => a.ime(self.desk.parts.ime, *i, now),
            DeskMsg::Power(b) => a.battery(self.desk.parts.battery, *b, now),
            _ => false,
        };
        if changed {
            self.activities_changed();
        }
    }

    /// One of W1's own messages.
    pub(super) fn activity_msg(&mut self, m: ActivityMsg) {
        match m {
            ActivityMsg::Camera(camera) => self.set_privacy(Privacy { camera, ..self.island.activities.privacy().clone() }),
            ActivityMsg::Mic(mic) => self.set_privacy(Privacy { mic, ..self.island.activities.privacy().clone() }),
            ActivityMsg::Ue(u) => {
                let before = self.island.activities.shown(&self.island.state);
                let notes = self.island.activities.ue(u, self.now());
                for n in notes {
                    let note =
                        InjectNote { slot: n.category.slot(), app: "5G".into(), title: n.title, body: n.body, urgency: Urgency::Normal, transient: true };
                    self.ctl.inject_note(note);
                }
                // the 5G view moves with its samples; anything else only when it comes or goes
                let after = self.island.activities.shown(&self.island.state);
                if after != before || matches!(after, Some(Activity::Ue { .. })) {
                    self.activities_changed();
                }
            }
        }
    }

    fn set_privacy(&mut self, p: Privacy) {
        if *self.island.activities.privacy() != p {
            self.island.activities.set_privacy(p);
            self.activities_changed();
        }
    }

    /// `rusty-island osd volume|brightness`: show that level's OSD with the value read again.
    pub(super) fn osd(&mut self, kind: OsdKind) {
        let osd = match kind {
            // the audio reader follows every change of the sink: its level is the current one
            OsdKind::Volume => self.desk.parts.volume.map(|v| Osd::Volume { pct: v.pct, muted: v.muted }),
            OsdKind::Brightness => {
                let level = backlight::level();
                if level.is_some() && level != self.desk.brightness {
                    // the change the watch missed: the desk (and the control center) follow it too
                    self.desk_msg(DeskMsg::Brightness(level));
                }
                level.map(|pct| Osd::Brightness { pct })
            }
        };
        if let Some(o) = osd {
            self.island.activities.push(Activity::Osd(o), self.now());
            self.activities_changed();
        }
    }
}
