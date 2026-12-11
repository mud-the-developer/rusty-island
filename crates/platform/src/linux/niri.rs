//! niri's IPC (`$NIRI_SOCKET`, one JSON request per line): the event stream the island follows, folded into
//! [`super::desk::NiriState`], and the actions it sends (workspace switches, focusing a window).

/// niri's version, for `doctor`.
pub fn version() -> Result<String, String> {
    todo!("B")
}
