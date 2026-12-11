//! Who uses the camera and the microphone (milestone 4, W1 owns this file), for the dots beside the notch (V10).
//!
//! - Camera: inotify `IN_OPEN` / `IN_CLOSE_*` on the `/dev/video*` nodes whose `VIDIOC_QUERYCAP` device caps have
//!   VIDEO_CAPTURE and not M2M (queried before the watch is added); opens and closes counted, debounced 1 s; `/dev`
//!   watched for new nodes. Sends `ActivityMsg::Camera`.
//! - Microphone: `audio.rs`'s `pactl subscribe` lines go through [`pactl_line`]; on a `source-output` event,
//!   `pactl -f json list source-outputs` (corked, peak-detect and monitor ones ignored). Sends `ActivityMsg::Mic`.

use super::desk::DeskMsg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// Starts the camera watch and reads the microphone's users once.
pub(super) fn spawn(tx: Sender<DeskMsg>) {
    // contract stub (W1): no reader yet
    let _ = tx;
}

/// One line of `pactl --format=json subscribe` (any facility), on the `pactl` thread: must not block it for long.
pub(super) fn pactl_line(line: &str, tx: &Sender<DeskMsg>) {
    // contract stub (W1)
    let _ = (line, tx);
}
