//! The live activities' platform side (milestone 4, W1 owns this file): turns the desk's parts and W1's readers into
//! `island_core::activity::Activities` updates on the main thread, injects the 5G notes, and redraws the island.
//!
//! Frozen hooks (called from `mod.rs`): [`App::activity_part`] before every part is applied, [`App::activity_msg`]
//! for W1's own messages, [`App::osd`] for `rusty-island osd`. V6: only Some → Some changes after the first value
//! fire (no OSD, IME flash or charging at start). After changing `self.island.activities`, call
//! `self.activities_changed()` (Main's, in `mod.rs`): it keeps the `Tick` timer running while an activity waits for
//! its deadline and redraws the island. 5G notes go out with `self.ctl.inject_note` (slot: `UeCategory::slot`).

use super::{
    App,
    desk::{DeskMsg, OsdKind},
};
use island_core::activity::UeUpdate;

/// W1's readers' messages ([`DeskMsg::Activity`]). W1 changes the variants freely.
#[derive(Debug, Clone)]
pub enum ActivityMsg {
    /// A capture device is open (true) or none is (`privacy.rs`, debounced 1 s).
    Camera(bool),
    /// The apps recording now; empty: none (`privacy.rs`, from `pactl` source outputs).
    Mic(Vec<String>),
    /// A 5G update (`uesse.rs`).
    Ue(UeUpdate),
}

/// W1's main-thread state beside `Island::activities` (whatever the glue needs). W1 fills it.
#[derive(Debug, Default)]
pub(super) struct Live {
    // contract stub (W1): fields are W1's
}

impl App {
    /// A reader's part is about to be applied to the desk (`self.desk.parts` / `self.desk.brightness` still hold the
    /// old values): the volume, brightness, input method and battery triggers.
    pub(super) fn activity_part(&mut self, part: &DeskMsg) {
        // contract stub (W1): no triggers yet
        let _ = (part, &self.live);
    }

    /// One of W1's own messages.
    pub(super) fn activity_msg(&mut self, m: ActivityMsg) {
        // contract stub (W1)
        let _ = m;
    }

    /// `rusty-island osd volume|brightness`: show that level's OSD with the value read again.
    pub(super) fn osd(&mut self, kind: OsdKind) {
        // contract stub (W1)
        let _ = kind;
    }
}
