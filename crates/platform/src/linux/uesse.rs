//! The UE dashboard reader (milestone 4, W1 owns this file and `ue.rs`), replacing `ue.rs`'s 5 s `/data` poll (V1,
//! V2):
//!
//! - while idle, a 0.2 Hz GET of `/data?since=1e19&from=1e12` (`status`, `logs`, `server` only): the bar's
//!   `DeskMsg::Ue` from `status`, and `logs.running`;
//! - while `logs.running`, `GET /events` (SSE, incremental de-chunking, `Last-Event-ID` on reconnect, 45 s read
//!   timeout, 16 MiB line cap): `ActivityMsg::Ue` updates; closed when it turns false;
//! - reconnect backoff 1 s → 30 s while the dashboard is down (a 503 counts as down); nothing else runs then.
//!
//! `ue.rs` keeps the HTTP helpers (`Target`, `body`, `status`) for W1 to reuse or fold in here; [`spawn`] is the only
//! entry point `desk.rs` calls.

use super::desk::DeskMsg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// Starts the UE reader for the dashboard at `url` (empty: nothing).
pub(super) fn spawn(url: String, tx: Sender<DeskMsg>) {
    // contract stub (W1): the milestone 3 poll, unchanged
    super::ue::spawn(url, tx);
}

/// `POST /action/logs_start` (`start`) or `/action/logs_stop` with `Origin` built from `url`, off the main thread
/// (V4). A 403 / 404 or no answer comes back as a note (`DeskMsg::Inject`).
pub(super) fn action(url: &str, start: bool, tx: Sender<DeskMsg>) {
    // contract stub (W1)
    let _ = (url, start, tx);
}
