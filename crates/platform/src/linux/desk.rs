//! What the island shows on Linux and how its effects reach the desktop: the contract between the Wayland side
//! (`mod.rs`, the main thread) and the readers (niri, the notification server, MPRIS), which run on their own threads
//! and send [`DeskMsg`] into the main loop's channel. The main thread folds them into a [`Desk`] and hands the island a
//! [`Snapshot`]; effects go back out through [`DeskCtl`], which never blocks.

use island_core::{Media, Note, Snapshot};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// A message from a reader thread to the main thread.
#[derive(Debug, Clone)]
pub enum DeskMsg {
    /// niri's state changed (workspaces of every output, the focused window).
    Niri(NiriState),
    /// The notification list changed: the store's view, newest first, pictures already decoded.
    Notes(Vec<Note>),
    /// The chosen MPRIS player's song changed (None: no player).
    Media(Option<Media>),
    /// Notification `id` expires in `after_ms` from now; the main thread closes it then (reason [`Reason::Expired`]).
    Expire { id: u64, after_ms: u64 },
    /// The control interface was called (`rusty-island dismiss` / `clear`).
    Control(Control),
}

/// What `rusty-island dismiss` / `clear` ask for. The main thread runs them through the reducer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// Close the newest notification.
    Dismiss,
    /// Close every notification.
    Clear,
}

/// Why a notification closed: the `NotificationClosed` reasons of the notification spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
}

/// The player buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaOp {
    PlayPause,
    Previous,
    Next,
}

/// A workspace switch the wheel asks for, already aimed at the island's output by [`Desk::workspace_step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceAction {
    /// niri's `FocusWorkspaceUp` / `FocusWorkspaceDown` (the focused output is the island's).
    Step { up: bool },
    /// niri's `FocusWorkspace { reference: Id }` (the island's output is not the focused one).
    Focus { id: u64 },
}

/// niri's state as far as the island needs it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NiriState {
    /// Every workspace niri knows, of every output.
    pub workspaces: Vec<NiriWorkspace>,
    /// The focused window's app as people call it ("Firefox", from its `.desktop` file), empty when none.
    pub app: String,
    /// The focused window's title.
    pub title: String,
    /// The focused window's raw app id ("firefox").
    pub app_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NiriWorkspace {
    pub id: u64,
    /// The position on its output, from 1.
    pub idx: u8,
    pub name: Option<String>,
    pub output: Option<String>,
    /// The one shown on its output.
    pub is_active: bool,
    /// The one with keyboard focus (on the focused output).
    pub is_focused: bool,
}

/// The main thread's view of the desktop, folded from [`DeskMsg`]s.
#[derive(Debug, Clone, Default)]
pub struct Desk {
    pub niri: NiriState,
    pub notes: Vec<Note>,
    pub media: Option<Media>,
    /// The island's output (connector name), once the Wayland side knows it.
    pub output: Option<String>,
}

impl Desk {
    /// Takes in a reader's part. True when the snapshot may have changed. `Expire` and `Control` are not parts:
    /// the main thread handles them and this returns false.
    pub fn apply(&mut self, msg: DeskMsg) -> bool {
        let _ = msg;
        todo!("B: fold the part in")
    }

    /// The snapshot for the island: the focused app and title, the notes, the song, and the workspaces of the
    /// island's output (all of them while the output is unknown) sorted by `idx`, named by `name` or `idx`; at
    /// least one.
    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        todo!("B: build the snapshot")
    }

    /// The wheel's workspace switch, aimed at the island's output. None when there is nowhere to go.
    #[must_use]
    pub fn workspace_step(&self, up: bool) -> Option<WorkspaceAction> {
        let _ = up;
        todo!("B: pick the action")
    }
}

/// Why the readers could not start.
#[derive(Debug)]
pub enum StartError {
    /// Another process owns `org.freedesktop.Notifications` (`owner`: its unique name and pid when known).
    NameTaken { owner: String },
    /// No session bus, or another D-Bus failure.
    Bus(String),
}

/// The effects' way out. Cheap to call from the main thread: nothing here blocks on I/O.
pub struct DeskCtl {
    _private: (),
}

impl DeskCtl {
    /// Starts the readers: the notification server (owns `org.freedesktop.Notifications` and `dev.mud.RustyIsland`),
    /// the niri reader and the MPRIS reader. Each sends its parts to `tx`. Call after the first (empty) snapshot.
    pub fn start(tx: Sender<DeskMsg>) -> Result<Self, StartError> {
        let _ = tx;
        todo!("B: start the threads")
    }

    /// A notification card was clicked: send `ActivationToken(id, token)` when there is one, then
    /// `ActionInvoked(id, "default")` when the note has a default action, and also ask niri to focus a window of the
    /// note's app. The reducer closes the note itself (a `DismissNotification` effect follows).
    pub fn open(&self, id: u64, token: Option<String>) {
        let _ = (id, token);
        todo!("B")
    }

    /// Removes notification `id` from the store and signals `NotificationClosed(id, reason)`.
    pub fn dismiss(&self, id: u64, reason: Reason) {
        let _ = (id, reason);
        todo!("B")
    }

    /// Whether notification `id` asked to be transient (dropped once its banner has been shown).
    #[must_use]
    pub fn is_transient(&self, id: u64) -> bool {
        let _ = id;
        todo!("B")
    }

    /// The note's `desktop-entry` hint, for the activation token's app id.
    #[must_use]
    pub fn desktop_entry(&self, id: u64) -> Option<String> {
        let _ = id;
        todo!("B")
    }

    /// A player button, carried out on a short thread.
    pub fn media(&self, op: MediaOp) {
        let _ = op;
        todo!("B")
    }

    /// A workspace switch, carried out on a short thread.
    pub fn workspace(&self, action: WorkspaceAction) {
        let _ = action;
        todo!("B")
    }

    /// `--demo`: sends a made-up notification to this island through the session bus, on a short thread.
    pub fn demo(&self, n: u32) {
        let _ = n;
        todo!("B")
    }
}
