//! The bar's volume: the default PipeWire sink through `pactl --format=json subscribe` (one long-running child) and
//! `wpctl`, both with `LC_ALL=C`.

use super::desk::{DeskMsg, VolumeOp};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// The audio reader. Dropping it kills the `pactl subscribe` child.
#[derive(Debug)]
pub struct Audio; // contract stub: C1 holds the child here

/// Starts the `audio` thread: runs `pactl --format=json subscribe` (restarted with backoff when it exits), and on a
/// `sink` / `server` event (bursts coalesced, ≥ 50 ms) reads `wpctl get-volume @DEFAULT_AUDIO_SINK@`, sending
/// [`DeskMsg::Audio`] on a change.
pub(super) fn spawn(tx: Sender<DeskMsg>) -> Audio {
    let _ = tx; // contract stub: C1
    Audio
}

/// Carries out `op` with `wpctl` (`set-mute … toggle`, `set-volume -l 1.0 … 5%+` / `5%-`) on a short thread. The
/// subscription reports the result.
pub(super) fn act(op: VolumeOp) {
    let _ = op; // contract stub: C1
}
