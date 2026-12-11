//! The MPRIS reader: the playing (or last playing) `org.mpris.MediaPlayer2.*` player as [`island_core::Media`],
//! followed through its signals, and the player buttons.

/// The MPRIS players on the session bus (bus names), for `doctor`.
pub fn players() -> Result<Vec<String>, String> {
    todo!("B")
}
