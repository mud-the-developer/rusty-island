//! The island's state machine, ported from niri-notch-rs `src/core.rs`: `reduce(state, event) -> (state, effects)`.
//! Changes from the original: effects name what to do, not which Linux tool does it (the platform picks the tool);
//! feedback is a kind, not a Korean string (the renderer translates it); the snapshot is the typed [`Snapshot`].
//!
//! Notifications work as on a phone: a new one drops down as a banner for a few seconds, the notch keeps an unread
//! dot, and hovering opens the whole list (the system's notification center), newest first, to open or clear.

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
    /// The system's notifications, newest first.
    pub notes: Vec<Note>,
    /// The banner: notifications that just came, kept while it is on show even if the system drops them.
    pub fresh: Vec<Note>,
    /// How many came since the list was last looked at.
    pub unread: usize,
    /// The first notification shown in the open list.
    pub scroll: usize,
    /// Whether a snapshot came yet: what is there at start is not news.
    pub started: bool,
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
            notes: Vec::new(),
            fresh: Vec::new(),
            unread: 0,
            scroll: 0,
            started: false,
            feedback: None,
            auto_open_until_ms: None,
            workspaces: vec!["1".into()],
            active_workspace: 0,
        }
    }
}

/// What the open island lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing<'a> {
    /// No notifications on show: the front app or the media.
    None,
    /// The banner of new ones; `more` did not fit.
    Banner { notes: &'a [Note], more: usize },
    /// The notification center while hovered: `above` and `below` are scrolled out of view.
    Center { notes: &'a [Note], above: usize, below: usize, total: usize },
}

/// Cards the banner shows at most; cards the open list shows at once.
pub const BANNER_CARDS: usize = 3;
pub const LIST_CARDS: usize = 4;

impl AppState {
    #[must_use]
    pub fn listing(&self) -> Listing<'_> {
        if self.hovered && !self.notes.is_empty() {
            let start = self.scroll.min(self.notes.len().saturating_sub(LIST_CARDS));
            let end = (start + LIST_CARDS).min(self.notes.len());
            Listing::Center { notes: &self.notes[start..end], above: start, below: self.notes.len() - end, total: self.notes.len() }
        } else if !self.hovered && !self.fresh.is_empty() && self.feedback.is_none() {
            let n = self.fresh.len().min(BANNER_CARDS);
            Listing::Banner { notes: &self.fresh[..n], more: self.fresh.len() - n }
        } else {
            Listing::None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    HoverChanged(bool),
    SnapshotUpdated {
        snapshot: Snapshot,
        now_ms: u64,
    },
    PrimaryClick {
        now_ms: u64,
    },
    SecondaryClick {
        now_ms: u64,
    },
    ScrollUp {
        now_ms: u64,
    },
    ScrollDown {
        now_ms: u64,
    },
    Tick {
        now_ms: u64,
    },
    /// A notification card was clicked: open its app and clear it.
    NoteClicked {
        id: u64,
    },
    /// A card's close button.
    NoteClosed {
        id: u64,
    },
    /// "Clear all" in the list.
    ClearNotes,
    /// The wheel over the list.
    ScrollNotes {
        down: bool,
    },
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
    /// Bring up the app that sent notification `id`.
    OpenNotification {
        id: u64,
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
            if hovered {
                // the list is in view: nothing is unread any more, and the banner has done its job
                next.unread = 0;
                next.scroll = 0;
                next.fresh.clear();
            } else if next.feedback.is_none() {
                // the banner was read while hovered: nothing is left to stay open for
                next.auto_open_until_ms = None;
            }
            sync_mode(&mut next, 0);
        }
        AppEvent::SnapshotUpdated { snapshot, now_ms } => {
            next.app = snapshot.app;
            next.title = snapshot.title;
            next.media = snapshot.media;
            next.workspaces = if snapshot.workspaces.is_empty() { vec!["1".into()] } else { snapshot.workspaces };
            next.active_workspace = snapshot.active_workspace.min(next.workspaces.len() - 1);
            let new: Vec<Note> =
                if state.started { snapshot.notes.iter().filter(|n| !state.notes.iter().any(|o| o.id == n.id)).cloned().collect() } else { Vec::new() };
            next.notes = snapshot.notes;
            next.started = true;
            next.scroll = next.scroll.min(next.notes.len().saturating_sub(LIST_CARDS));
            if !new.is_empty() {
                for n in &new {
                    effects.push(Effect::DismissNotification { id: n.id, delay_ms: NOTIFICATION_DISMISS_DELAY_MS, auto: true });
                }
                if !next.hovered {
                    next.unread += new.len();
                    // newest on top, then what was already on the banner
                    next.fresh.retain(|f| !new.iter().any(|n| n.id == f.id));
                    next.fresh.splice(0..0, new);
                    next.feedback = None;
                    next.auto_open_until_ms = Some(now_ms + NOTIFICATION_OPEN_MS);
                }
            }
            sync_mode(&mut next, now_ms);
        }
        AppEvent::PrimaryClick { now_ms } => {
            next.feedback = Some(Feedback::MediaToggle);
            next.fresh.clear();
            next.auto_open_until_ms = Some(now_ms + MEDIA_FEEDBACK_MS);
            effects.push(Effect::MediaToggle);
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
                next.fresh.clear();
                next.auto_open_until_ms = None;
            }
            sync_mode(&mut next, now_ms);
        }
        AppEvent::NoteClicked { id } => {
            effects.push(Effect::OpenNotification { id });
            forget(&mut next, &mut effects, id);
            // the banner was the reason to be open: let it close
            if !next.hovered {
                next.fresh.clear();
                next.auto_open_until_ms = None;
            }
            sync_mode(&mut next, 0);
        }
        AppEvent::NoteClosed { id } => {
            forget(&mut next, &mut effects, id);
            sync_mode(&mut next, 0);
        }
        AppEvent::ClearNotes => {
            for id in next.notes.iter().map(|n| n.id).collect::<Vec<_>>() {
                forget(&mut next, &mut effects, id);
            }
            sync_mode(&mut next, 0);
        }
        AppEvent::ScrollNotes { down } => {
            let max = next.notes.len().saturating_sub(LIST_CARDS);
            next.scroll = if down { (next.scroll + 1).min(max) } else { next.scroll.saturating_sub(1) };
        }
    }
    (next, effects)
}

/// Drops notification `id` here and from the system.
fn forget(state: &mut AppState, effects: &mut Vec<Effect>, id: u64) {
    state.notes.retain(|n| n.id != id);
    state.fresh.retain(|n| n.id != id);
    state.scroll = state.scroll.min(state.notes.len().saturating_sub(LIST_CARDS));
    effects.push(Effect::DismissNotification { id, delay_ms: 0, auto: false });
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

    fn note(id: u64, title: &str) -> Note {
        Note { id, app: "Build".into(), title: title.into(), body: String::new(), at: 0 }
    }

    fn snap(notes: Vec<Note>) -> Snapshot {
        Snapshot { app: "Firefox".into(), title: "t".into(), notes, workspaces: vec!["1".into(), "2".into()], ..Snapshot::default() }
    }

    /// The state after a first snapshot with `old` and a second one with `new` on top.
    fn arrive(old: Vec<Note>, new: Vec<Note>, now_ms: u64) -> (AppState, Vec<Effect>) {
        let (a, _) = reduce(&AppState::default(), AppEvent::SnapshotUpdated { snapshot: snap(old.clone()), now_ms: 0 });
        reduce(&a, AppEvent::SnapshotUpdated { snapshot: snap([new, old].concat()), now_ms })
    }

    #[test]
    fn hover_enter_opens_without_effects() {
        let (next, effects) = reduce(&AppState::default(), AppEvent::HoverChanged(true));
        assert_eq!(next.mode, UiMode::Open);
        assert!(next.hovered);
        assert!(effects.is_empty());
    }

    #[test]
    fn what_is_there_at_start_is_listed_but_not_news() {
        let (s, effects) = reduce(&AppState::default(), AppEvent::SnapshotUpdated { snapshot: snap(vec![note(1, "a"), note(2, "b")]), now_ms: 0 });
        assert_eq!(s.notes.len(), 2);
        assert_eq!((s.unread, s.mode), (0, UiMode::Compact));
        assert!(effects.is_empty());
        assert_eq!(s.listing(), Listing::None);
    }

    #[test]
    fn new_notifications_drop_down_as_a_banner_newest_first() {
        let (s, effects) = arrive(vec![note(1, "old")], vec![note(3, "c"), note(2, "b")], 10_000);
        assert_eq!(s.mode, UiMode::Open);
        assert_eq!(s.unread, 2);
        assert_eq!(s.auto_open_until_ms, Some(14_200));
        let Listing::Banner { notes, more } = s.listing() else { panic!("{:?}", s.listing()) };
        assert_eq!(notes.iter().map(|n| n.id).collect::<Vec<_>>(), vec![3, 2]);
        assert_eq!(more, 0);
        assert_eq!(effects.len(), 2, "each may leave the system's list after showing");
    }

    #[test]
    fn the_banner_closes_when_its_time_is_up_and_the_dot_stays() {
        let (s, _) = arrive(vec![], vec![note(1, "x")], 0);
        let (s, _) = reduce(&s, AppEvent::Tick { now_ms: 5_000 });
        assert_eq!(s.mode, UiMode::Compact);
        assert!(s.fresh.is_empty());
        assert_eq!(s.unread, 1);
    }

    #[test]
    fn leaving_after_reading_the_banner_closes_at_once() {
        let (s, _) = arrive(vec![], vec![note(1, "x")], 0);
        let (s, _) = reduce(&s, AppEvent::HoverChanged(true));
        let (s, _) = reduce(&s, AppEvent::HoverChanged(false));
        assert_eq!(s.mode, UiMode::Compact);
    }

    #[test]
    fn hovering_lists_everything_and_reads_it() {
        let (s, _) = arrive((1..=3).map(|i| note(i, "o")).collect(), vec![note(9, "new"), note(8, "new")], 0);
        let (s, _) = reduce(&s, AppEvent::HoverChanged(true));
        assert_eq!(s.unread, 0);
        let Listing::Center { notes, above, below, total } = s.listing() else { panic!() };
        assert_eq!((notes.len(), above, below, total), (LIST_CARDS, 0, 1, 5));
        assert_eq!(notes[0].id, 9);
        let (s, _) = reduce(&s, AppEvent::ScrollNotes { down: true });
        let (s, _) = reduce(&s, AppEvent::ScrollNotes { down: true });
        let Listing::Center { above, below, .. } = s.listing() else { panic!() };
        assert_eq!((above, below), (1, 0), "stops at the end");
    }

    #[test]
    fn clicking_a_card_opens_its_app_and_clears_it() {
        let (s, _) = arrive(vec![], vec![note(7, "x")], 0);
        let (s, effects) = reduce(&s, AppEvent::NoteClicked { id: 7 });
        assert!(s.notes.is_empty() && s.fresh.is_empty());
        assert_eq!(s.mode, UiMode::Compact);
        assert_eq!(effects, vec![Effect::OpenNotification { id: 7 }, Effect::DismissNotification { id: 7, delay_ms: 0, auto: false }]);
    }

    #[test]
    fn closing_and_clearing_remove_from_the_system() {
        let (s, _) = reduce(&AppState::default(), AppEvent::SnapshotUpdated { snapshot: snap(vec![note(1, "a"), note(2, "b"), note(3, "c")]), now_ms: 0 });
        let (s, fx) = reduce(&s, AppEvent::NoteClosed { id: 2 });
        assert_eq!(s.notes.iter().map(|n| n.id).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(fx, vec![Effect::DismissNotification { id: 2, delay_ms: 0, auto: false }]);
        let (s, fx) = reduce(&s, AppEvent::ClearNotes);
        assert!(s.notes.is_empty());
        assert_eq!(fx.len(), 2);
    }

    #[test]
    fn a_notification_that_comes_while_hovered_is_read_at_once() {
        let (s, _) = reduce(&AppState::default(), AppEvent::SnapshotUpdated { snapshot: snap(vec![]), now_ms: 0 });
        let (s, _) = reduce(&s, AppEvent::HoverChanged(true));
        let (s, _) = reduce(&s, AppEvent::SnapshotUpdated { snapshot: snap(vec![note(1, "x")]), now_ms: 10 });
        assert_eq!((s.unread, s.fresh.len()), (0, 0));
        assert!(matches!(s.listing(), Listing::Center { total: 1, .. }));
    }

    #[test]
    fn the_banner_shows_three_and_counts_the_rest() {
        let (s, _) = arrive(vec![], (1..=5).map(|i| note(i, "n")).collect(), 0);
        assert!(matches!(s.listing(), Listing::Banner { notes, more: 2 } if notes.len() == 3));
    }

    #[test]
    fn left_click_off_the_cards_toggles_media_and_opens_briefly() {
        let (next, effects) = reduce(&AppState::default(), AppEvent::PrimaryClick { now_ms: 20_000 });
        assert_eq!(next.mode, UiMode::Open);
        assert_eq!(next.feedback, Some(Feedback::MediaToggle));
        assert_eq!(next.auto_open_until_ms, Some(20_950));
        assert_eq!(effects, vec![Effect::MediaToggle]);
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
