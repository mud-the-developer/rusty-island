//! The island's state machine, ported from niri-notch-rs `src/core.rs`: `reduce(state, event) -> (state, effects)`.
//! Changes from the original: effects name what to do, not which Linux tool does it (the platform picks the tool);
//! feedback is a kind, not a Korean string (the renderer translates it); the snapshot is the typed [`Snapshot`].

use crate::{Media, Note, Snapshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiMode {
    Compact,
    Open,
}

/// A short confirmation shown after an action of the island itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feedback {
    MediaToggle,
    ControlCenter,
    Workspace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    pub mode: UiMode,
    pub hovered: bool,
    pub app: String,
    pub title: String,
    pub media: Option<Media>,
    /// The notification on show: kept while the island stays open for it, even after it is gone from the system.
    pub note: Option<Note>,
    pub feedback: Option<Feedback>,
    pub auto_open_until_ms: Option<u64>,
    pub workspaces: Vec<String>,
    pub active_workspace: usize,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            mode: UiMode::Compact,
            hovered: false,
            app: String::new(),
            title: String::new(),
            media: None,
            note: None,
            feedback: None,
            auto_open_until_ms: None,
            workspaces: vec!["1".into()],
            active_workspace: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    HoverChanged(bool),
    SnapshotUpdated { snapshot: Snapshot, now_ms: u64 },
    PrimaryClick { now_ms: u64 },
    SecondaryClick { now_ms: u64 },
    ScrollUp { now_ms: u64 },
    ScrollDown { now_ms: u64 },
    Tick { now_ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Remove the notification `id` from the system. `auto`: only because the island showed it (the platform may keep
    /// it: on Windows the user's notification history is left alone unless configured otherwise).
    DismissNotification {
        id: u64,
        delay_ms: u64,
        auto: bool,
    },
    MediaToggle,
    OpenControlCenter,
    WorkspaceUp,
    WorkspaceDown,
}

pub const NOTIFICATION_OPEN_MS: u64 = 4_200;
pub const NOTIFICATION_DISMISS_DELAY_MS: u64 = 650;
pub const MEDIA_FEEDBACK_MS: u64 = 950;
pub const MENU_FEEDBACK_MS: u64 = 1_200;
pub const WORKSPACE_FEEDBACK_MS: u64 = 900;

#[must_use]
pub fn reduce(state: &AppState, event: AppEvent) -> (AppState, Vec<Effect>) {
    let mut next = state.clone();
    let mut effects = Vec::new();
    match event {
        AppEvent::HoverChanged(hovered) => {
            next.hovered = hovered;
            sync_mode(&mut next, 0);
        }
        AppEvent::SnapshotUpdated { snapshot, now_ms } => {
            next.app = snapshot.app;
            next.title = snapshot.title;
            next.media = snapshot.media;
            next.workspaces = if snapshot.workspaces.is_empty() { vec!["1".into()] } else { snapshot.workspaces };
            next.active_workspace = snapshot.active_workspace.min(next.workspaces.len() - 1);
            let old_sig = state.note.as_ref().map(Note::sig);
            match snapshot.notification {
                // a new one (or a changed count): show it for a while, then let the system drop its own card
                Some(n) if old_sig.as_deref() != Some(&n.sig()) => {
                    effects.push(Effect::DismissNotification { id: n.id, delay_ms: NOTIFICATION_DISMISS_DELAY_MS, auto: true });
                    next.note = Some(n);
                    next.feedback = None;
                    next.auto_open_until_ms = Some(now_ms + NOTIFICATION_OPEN_MS);
                }
                Some(_) => {}
                // gone from the system while it is still on show: keep showing it until the time is up
                None if is_auto_open(&next, now_ms) && state.note.is_some() => {}
                None => next.note = None,
            }
            sync_mode(&mut next, now_ms);
        }
        AppEvent::PrimaryClick { now_ms } => {
            if let Some(n) = &state.note {
                effects.push(Effect::DismissNotification { id: n.id, delay_ms: 150, auto: false });
                next.note = None;
                next.auto_open_until_ms = None;
            } else {
                next.feedback = Some(Feedback::MediaToggle);
                next.auto_open_until_ms = Some(now_ms + MEDIA_FEEDBACK_MS);
                effects.push(Effect::MediaToggle);
            }
            sync_mode(&mut next, now_ms);
        }
        AppEvent::SecondaryClick { now_ms } => {
            next.feedback = Some(Feedback::ControlCenter);
            next.auto_open_until_ms = Some(now_ms + MENU_FEEDBACK_MS);
            effects.push(Effect::OpenControlCenter);
            sync_mode(&mut next, now_ms);
        }
        AppEvent::ScrollUp { now_ms } | AppEvent::ScrollDown { now_ms } => {
            let up = matches!(event, AppEvent::ScrollUp { .. });
            next.feedback = Some(Feedback::Workspace);
            next.auto_open_until_ms = Some(now_ms + WORKSPACE_FEEDBACK_MS);
            effects.push(if up { Effect::WorkspaceUp } else { Effect::WorkspaceDown });
            sync_mode(&mut next, now_ms);
        }
        AppEvent::Tick { now_ms } => {
            if !is_auto_open(&next, now_ms) {
                next.feedback = None;
                next.auto_open_until_ms = None;
            }
            sync_mode(&mut next, now_ms);
        }
    }
    (next, effects)
}

fn sync_mode(state: &mut AppState, now_ms: u64) {
    state.mode = if state.hovered || is_auto_open(state, now_ms) { UiMode::Open } else { UiMode::Compact };
}

fn is_auto_open(state: &AppState, now_ms: u64) -> bool {
    state.auto_open_until_ms.is_some_and(|until| until > now_ms)
}

/// The workspace pills of the compact island: the active one and its next neighbour (or the previous one at the end).
#[must_use]
pub fn compact_pills(count: usize, active: usize) -> Vec<usize> {
    match count {
        0 => vec![],
        1 => vec![0],
        _ if active + 1 < count => vec![active, active + 1],
        _ => vec![active - 1, active],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u64, text: &str, count: usize) -> Note {
        Note { id, app: "Build".into(), text: text.into(), count }
    }

    fn snap(n: Option<Note>) -> Snapshot {
        Snapshot { app: "Firefox".into(), title: "t".into(), notification: n, workspaces: vec!["1".into(), "2".into()], ..Snapshot::default() }
    }

    #[test]
    fn hover_enter_opens_without_effects() {
        let (next, effects) = reduce(&AppState::default(), AppEvent::HoverChanged(true));
        assert_eq!(next.mode, UiMode::Open);
        assert!(next.hovered);
        assert!(effects.is_empty());
    }

    #[test]
    fn new_notification_opens_and_asks_for_a_delayed_dismiss() {
        let (next, effects) = reduce(&AppState::default(), AppEvent::SnapshotUpdated { snapshot: snap(Some(note(42, "Build finished", 3))), now_ms: 10_000 });
        assert_eq!(next.mode, UiMode::Open);
        assert_eq!(next.note.as_ref().map(|n| n.text.as_str()), Some("Build finished"));
        assert_eq!(next.auto_open_until_ms, Some(14_200));
        assert_eq!(effects, vec![Effect::DismissNotification { id: 42, delay_ms: 650, auto: true }]);
    }

    #[test]
    fn the_same_notification_again_changes_nothing() {
        let s = snap(Some(note(42, "Build finished", 3)));
        let (a, _) = reduce(&AppState::default(), AppEvent::SnapshotUpdated { snapshot: s.clone(), now_ms: 10_000 });
        let (b, effects) = reduce(&a, AppEvent::SnapshotUpdated { snapshot: s, now_ms: 10_500 });
        assert!(effects.is_empty());
        assert_eq!(b.auto_open_until_ms, Some(14_200));
    }

    #[test]
    fn a_shown_notification_stays_until_its_time_is_up() {
        let (a, _) = reduce(&AppState::default(), AppEvent::SnapshotUpdated { snapshot: snap(Some(note(1, "x", 1))), now_ms: 0 });
        let (b, _) = reduce(&a, AppEvent::SnapshotUpdated { snapshot: snap(None), now_ms: 1_000 });
        assert!(b.note.is_some(), "still on show after the system dropped it");
        let (c, _) = reduce(&b, AppEvent::SnapshotUpdated { snapshot: snap(None), now_ms: 5_000 });
        assert!(c.note.is_none());
        assert_eq!(c.mode, UiMode::Compact);
    }

    #[test]
    fn left_click_without_notification_toggles_media_and_opens_briefly() {
        let (next, effects) = reduce(&AppState::default(), AppEvent::PrimaryClick { now_ms: 20_000 });
        assert_eq!(next.mode, UiMode::Open);
        assert_eq!(next.feedback, Some(Feedback::MediaToggle));
        assert_eq!(next.auto_open_until_ms, Some(20_950));
        assert_eq!(effects, vec![Effect::MediaToggle]);
    }

    #[test]
    fn left_click_on_a_notification_dismisses_it_for_real() {
        let (a, _) = reduce(&AppState::default(), AppEvent::SnapshotUpdated { snapshot: snap(Some(note(7, "x", 1))), now_ms: 0 });
        let (b, effects) = reduce(&a, AppEvent::PrimaryClick { now_ms: 100 });
        assert!(b.note.is_none());
        assert_eq!(effects, vec![Effect::DismissNotification { id: 7, delay_ms: 150, auto: false }]);
    }

    #[test]
    fn right_click_opens_the_control_center() {
        let (next, effects) = reduce(&AppState::default(), AppEvent::SecondaryClick { now_ms: 30_000 });
        assert_eq!(next.mode, UiMode::Open);
        assert_eq!(next.feedback, Some(Feedback::ControlCenter));
        assert_eq!(effects, vec![Effect::OpenControlCenter]);
    }

    #[test]
    fn scrolling_switches_workspaces() {
        let (_, down) = reduce(&AppState::default(), AppEvent::ScrollDown { now_ms: 40_000 });
        let (_, up) = reduce(&AppState::default(), AppEvent::ScrollUp { now_ms: 40_000 });
        assert_eq!(down, vec![Effect::WorkspaceDown]);
        assert_eq!(up, vec![Effect::WorkspaceUp]);
    }

    #[test]
    fn feedback_clears_when_its_time_is_up() {
        let (a, _) = reduce(&AppState::default(), AppEvent::PrimaryClick { now_ms: 0 });
        let (b, _) = reduce(&a, AppEvent::Tick { now_ms: 2_000 });
        assert_eq!(b.feedback, None);
        assert_eq!(b.mode, UiMode::Compact);
    }

    #[test]
    fn an_empty_workspace_list_still_has_one() {
        let s = Snapshot { workspaces: vec![], active_workspace: 3, ..Snapshot::default() };
        let (next, _) = reduce(&AppState::default(), AppEvent::SnapshotUpdated { snapshot: s, now_ms: 0 });
        assert_eq!(next.workspaces.len(), 1);
        assert_eq!(next.active_workspace, 0);
    }

    #[test]
    fn compact_pills_show_the_active_one_and_a_neighbour() {
        assert_eq!(compact_pills(1, 0), vec![0]);
        assert_eq!(compact_pills(4, 0), vec![0, 1]);
        assert_eq!(compact_pills(4, 3), vec![2, 3]);
    }
}
