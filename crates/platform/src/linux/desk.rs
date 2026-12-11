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
        fn swap<T: PartialEq>(old: &mut T, new: T) -> bool {
            let changed = *old != new;
            *old = new;
            changed
        }
        match msg {
            DeskMsg::Niri(n) => swap(&mut self.niri, n),
            DeskMsg::Notes(n) => swap(&mut self.notes, n),
            DeskMsg::Media(m) => swap(&mut self.media, m),
            DeskMsg::Expire { .. } | DeskMsg::Control(_) => false,
        }
    }

    /// The snapshot for the island: the focused app and title, the notes, the song, and the workspaces of the
    /// island's output (all of them while the output is unknown) sorted by `idx`, named by `name` or `idx`; at
    /// least one.
    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        let ws = self.here();
        let mut workspaces: Vec<String> = ws.iter().map(|w| w.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| w.idx.to_string())).collect();
        // while the output is unknown several are active (one per output): the focused one then
        let active = ws.iter().position(|w| w.is_active && w.is_focused).or_else(|| ws.iter().position(|w| w.is_active)).unwrap_or(0);
        if workspaces.is_empty() {
            workspaces.push("1".into());
        }
        Snapshot {
            app: self.niri.app.clone(),
            title: self.niri.title.clone(),
            media: self.media.clone(),
            notes: self.notes.clone(),
            workspaces,
            active_workspace: active,
        }
    }

    /// The wheel's workspace switch, aimed at the island's output. None when there is nowhere to go.
    #[must_use]
    pub fn workspace_step(&self, up: bool) -> Option<WorkspaceAction> {
        let ws = self.here();
        if ws.iter().any(|w| w.is_focused) {
            return Some(WorkspaceAction::Step { up });
        }
        let cur = ws.iter().find(|w| w.is_active)?;
        let next = if up { ws.iter().rfind(|w| w.idx < cur.idx) } else { ws.iter().find(|w| w.idx > cur.idx) };
        next.map(|w| WorkspaceAction::Focus { id: w.id })
    }

    /// The workspaces of the island's output (every one while it is unknown), sorted by `idx`.
    fn here(&self) -> Vec<&NiriWorkspace> {
        let mut ws: Vec<&NiriWorkspace> = self.niri.workspaces.iter().filter(|w| self.output.is_none() || w.output == self.output).collect();
        ws.sort_by(|a, b| a.idx.cmp(&b.idx).then_with(|| a.output.cmp(&b.output)));
        ws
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
    notify: super::notify::Server,
    conn: zbus::blocking::Connection,
    /// The chosen MPRIS player's bus name, kept by the MPRIS reader.
    player: std::sync::Arc<std::sync::Mutex<String>>,
}

impl DeskCtl {
    /// Starts the readers: the notification server (owns `org.freedesktop.Notifications` and `dev.mud.RustyIsland`),
    /// the niri reader and the MPRIS reader. Each sends its parts to `tx`. Call after the first (empty) snapshot.
    pub fn start(tx: Sender<DeskMsg>) -> Result<Self, StartError> {
        // a player that hangs must not hang the reader
        let conn = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.method_timeout(std::time::Duration::from_secs(3)).build())
            .map_err(|e| StartError::Bus(e.to_string()))?;
        let notify = super::notify::Server::start(&conn, tx.clone())?;
        super::niri::spawn(tx.clone());
        let player = super::mpris::spawn(conn.clone(), tx);
        Ok(Self { notify, conn, player })
    }

    /// A notification card was clicked: send `ActivationToken(id, token)` when there is one, then
    /// `ActionInvoked(id, "default")` when the note has a default action, and also ask niri to focus a window of the
    /// note's app. The reducer closes the note itself (a `DismissNotification` effect follows).
    pub fn open(&self, id: u64, token: Option<String>) {
        self.notify.open(id, token);
    }

    /// Removes notification `id` from the store and signals `NotificationClosed(id, reason)`.
    pub fn dismiss(&self, id: u64, reason: Reason) {
        self.notify.dismiss(id, reason);
    }

    /// Whether notification `id` asked to be transient (dropped once its banner has been shown).
    #[must_use]
    pub fn is_transient(&self, id: u64) -> bool {
        self.notify.is_transient(id)
    }

    /// The note's `desktop-entry` hint, for the activation token's app id.
    #[must_use]
    pub fn desktop_entry(&self, id: u64) -> Option<String> {
        self.notify.desktop_entry(id)
    }

    /// A player button, carried out on a short thread.
    pub fn media(&self, op: MediaOp) {
        super::mpris::act(&self.conn, &self.player, op);
    }

    /// A workspace switch, carried out on a short thread.
    pub fn workspace(&self, action: WorkspaceAction) {
        super::niri::workspace_action(action);
    }

    /// `--demo`: sends a made-up notification to this island through the session bus, on a short thread.
    pub fn demo(&self, n: u32) {
        let conn = self.conn.clone();
        let run = move || {
            let hints: std::collections::HashMap<&str, zbus::zvariant::Value> = std::collections::HashMap::new();
            let body = ("rusty-island", 0u32, "", format!("데모 알림 {n}"), "demo notification", Vec::<&str>::new(), hints, -1i32);
            let path = "/org/freedesktop/Notifications";
            if let Err(e) = conn.call_method(Some(super::notify::NAME), path, Some(super::notify::NAME), "Notify", &body) {
                eprintln!("rusty-island: demo notification: {e}");
            }
        };
        if let Err(e) = std::thread::Builder::new().name("demo".into()).spawn(run) {
            eprintln!("rusty-island: no thread: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(id: u64, idx: u8, output: &str, is_active: bool, is_focused: bool) -> NiriWorkspace {
        NiriWorkspace { id, idx, name: None, output: Some(output.into()), is_active, is_focused }
    }

    /// eDP-1 has 1, 2 (active) and 3; HDMI-A-1 has 4 (active, focused) and 5. Listed out of order, as niri does.
    fn two_outputs(output: Option<&str>) -> Desk {
        let mut named = ws(3, 3, "eDP-1", false, false);
        named.name = Some("mail".into());
        let workspaces =
            vec![ws(5, 2, "HDMI-A-1", false, false), named, ws(1, 1, "eDP-1", false, false), ws(4, 1, "HDMI-A-1", true, true), ws(2, 2, "eDP-1", true, false)];
        Desk { niri: NiriState { workspaces, ..NiriState::default() }, output: output.map(str::to_string), ..Desk::default() }
    }

    #[test]
    fn the_snapshot_has_the_workspaces_of_the_islands_output_in_order() {
        let s = two_outputs(Some("eDP-1")).snapshot();
        assert_eq!(s.workspaces, vec!["1", "2", "mail"]);
        assert_eq!(s.active_workspace, 1);
        let s = two_outputs(Some("HDMI-A-1")).snapshot();
        assert_eq!((s.workspaces.len(), s.active_workspace), (2, 0));
        let s = two_outputs(None).snapshot();
        assert_eq!(s.workspaces, vec!["1", "1", "2", "2", "mail"], "every one while the output is unknown");
        assert_eq!(s.active_workspace, 0, "the focused one of the active ones (HDMI-A-1 sorts before eDP-1)");
        let s = two_outputs(Some("DP-9")).snapshot();
        assert_eq!((s.workspaces, s.active_workspace), (vec!["1".to_string()], 0), "at least one");
    }

    #[test]
    fn the_wheel_steps_on_the_focused_output_and_jumps_on_another() {
        assert_eq!(two_outputs(Some("HDMI-A-1")).workspace_step(false), Some(WorkspaceAction::Step { up: false }));
        assert_eq!(two_outputs(None).workspace_step(true), Some(WorkspaceAction::Step { up: true }));
        let d = two_outputs(Some("eDP-1"));
        assert_eq!(d.workspace_step(true), Some(WorkspaceAction::Focus { id: 1 }));
        assert_eq!(d.workspace_step(false), Some(WorkspaceAction::Focus { id: 3 }));
        let mut d = two_outputs(Some("eDP-1"));
        d.niri.workspaces.iter_mut().for_each(|w| w.is_active = w.id == 3 || w.id == 4);
        assert_eq!(d.workspace_step(false), None, "nothing below the last");
        assert_eq!(Desk::default().workspace_step(true), None);
    }

    #[test]
    fn parts_report_whether_they_changed() {
        let mut d = Desk::default();
        assert!(!d.apply(DeskMsg::Notes(Vec::new())));
        assert!(d.apply(DeskMsg::Media(Some(Media::default()))));
        assert!(!d.apply(DeskMsg::Media(Some(Media::default()))));
        assert!(d.apply(DeskMsg::Niri(NiriState { title: "t".into(), ..NiriState::default() })));
        assert!(!d.apply(DeskMsg::Expire { id: 1, after_ms: 5 }));
        assert!(!d.apply(DeskMsg::Control(Control::Clear)));
        assert_eq!(d.snapshot().title, "t");
    }
}
