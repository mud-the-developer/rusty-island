//! The launcher's logic (milestone 4, W4 owns this directory): providers turn the query into entries, ranking orders
//! them, the history boosts what was used. No I/O: the Linux backend (`linux/launcher.rs`) reads `.desktop` files,
//! `cliphist`, `~/.ssh/config` and the history file, and carries the chosen entry out.
//!
//! Frozen for the other slices: [`Command`] (the main thread maps each to its owner's action). Everything else here is
//! W4's to shape.

pub mod calc;
pub mod history;
pub mod providers;
pub mod rank;
pub mod ssh;

use crate::control::Profile;

/// A command the launcher offers whose effect belongs to another slice. The Linux main thread carries it out
/// (`App::run_command`): UE logs → the 5G reader (W1), lock → `swaylock -f`, overview → niri (W3), do not disturb →
/// the island, power profile → the control center's profiles (W2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Start (true) or stop the UE dashboard's log collection.
    UeLogs(bool),
    Lock,
    Overview,
    ToggleDnd,
    Profile(Profile),
}

/// One row of the launcher. W4 may reshape it freely.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub title: String,
    pub subtitle: String,
    pub action: Action,
}

/// What Enter on an entry does. W4 may reshape it freely.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Launch the app with this desktop id.
    Launch(String),
    /// Copy this text (a result, an emoji) with `wl-copy`.
    Copy(String),
    /// Decode `cliphist` entry `.0` into the clipboard.
    Clip(String),
    /// `kitty ssh <host>`.
    Ssh(String),
    Command(Command),
}
