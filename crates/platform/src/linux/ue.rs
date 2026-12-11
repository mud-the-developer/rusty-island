//! The bar's UE item: the ue2-gui dashboard's `status`, fetched with a plain HTTP/1.1 GET every 5 s.

use super::desk::DeskMsg;
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// Starts the `ue` thread: every 5 s a GET of `<url>/data` over `std::net::TcpStream` (1 s timeout, 256 KiB response
/// cap), `status.{rndis, core_ping, rsrp_dbm, sinr_db}` parsed with serde_json, [`DeskMsg::Ue`] sent on a change
/// (None: unreachable or `status` empty). Nothing when `url` is empty.
pub(super) fn spawn(url: String, tx: Sender<DeskMsg>) {
    let _ = (url, tx); // contract stub: C1
}
