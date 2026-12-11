//! The dock's state (Linux): the pinned apps, then the running unpinned ones, folded from niri's windows; and which
//! window a click focuses. The renderer is `island_draw::draw_dock`.
//!
//! Milestone 4 (W3 owns this file; the types above `fold` other than [`DockItem::badge`] and [`Badges`]'s method
//! signatures are frozen): magnification, unread badges, the right-click menu, drag to reorder.

use crate::{Icon, Note, i18n::Lang, menu::MenuItem};
use std::{collections::HashMap, time::Duration};

/// A niri window as the dock needs it (no title).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NiriWindow {
    pub id: u64,
    /// niri's `app_id`; empty when the window has none.
    pub app_id: String,
    pub workspace_id: Option<u64>,
    /// niri's `focus_timestamp` (monotonic); None when never focused.
    pub focus_ts: Option<Duration>,
}

/// What an app looks like in the dock: its `.desktop` `Name=` and its icon at the dock's pixel size.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppLook {
    /// The app id it was resolved for, as asked.
    pub app_id: String,
    /// `Name=`, else the app id.
    pub name: String,
    /// `Icon=` through the icon theme (PNG or SVG), premultiplied; None: the renderer draws a letter chip.
    pub icon: Option<Icon>,
}

/// One dock icon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DockItem {
    /// The pin's app id as configured, or the running window's app id.
    pub app_id: String,
    /// The name for the tooltip (from [`AppLook`], else the app id).
    pub name: String,
    pub icon: Option<Icon>,
    pub pinned: bool,
    /// The focused window is one of this app's.
    pub focused: bool,
    /// This app's windows, the most recently focused first; empty when it is not running.
    pub windows: Vec<u64>,
    /// Unread notifications of this app (0: no badge). Filled by [`Badges::fill`], not by [`fold`].
    pub badge: u32,
}

impl DockItem {
    /// Has a window (the running dot).
    #[must_use]
    pub fn running(&self) -> bool {
        !self.windows.is_empty()
    }
}

/// The dock's items: `pins` in order, then running unpinned apps ordered by their smallest window id. App ids match
/// exactly or without case (nothing else: no `StartupWMClass`). Windows without an app id are left out. `looks` is
/// keyed by the app id in lower case; a missing look leaves the name as the app id and no icon.
#[must_use]
pub fn fold(pins: &[String], windows: &[NiriWindow], focused: Option<u64>, looks: &HashMap<String, AppLook>) -> Vec<DockItem> {
    // the running apps by lower-case app id, in first-seen order
    let mut groups: Vec<(String, Vec<&NiriWindow>)> = Vec::new();
    for w in windows.iter().filter(|w| !w.app_id.is_empty()) {
        let key = w.app_id.to_lowercase();
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(w),
            None => groups.push((key, vec![w])),
        }
    }
    let item = |app_id: &str, key: &str, mut wins: Vec<&NiriWindow>, pinned: bool| {
        wins.sort_by(|a, b| b.focus_ts.cmp(&a.focus_ts).then(a.id.cmp(&b.id)));
        let look = looks.get(key);
        let name = look.map(|l| l.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(app_id);
        DockItem {
            app_id: app_id.to_string(),
            name: name.to_string(),
            icon: look.and_then(|l| l.icon.clone()),
            pinned,
            focused: focused.is_some_and(|f| wins.iter().any(|w| w.id == f)),
            windows: wins.iter().map(|w| w.id).collect(),
            badge: 0,
        }
    };
    let mut items: Vec<DockItem> = Vec::with_capacity(pins.len() + groups.len());
    let mut pinned_keys: Vec<String> = Vec::with_capacity(pins.len());
    for pin in pins.iter().filter(|p| !p.is_empty()) {
        let key = pin.to_lowercase();
        if pinned_keys.contains(&key) {
            continue;
        }
        let wins = groups.iter().find(|g| g.0 == key).map(|g| g.1.clone()).unwrap_or_default();
        items.push(item(pin, &key, wins, true));
        pinned_keys.push(key);
    }
    let mut running: Vec<(String, Vec<&NiriWindow>)> = groups.into_iter().filter(|g| !pinned_keys.contains(&g.0)).collect();
    running.sort_by_key(|g| g.1.iter().map(|w| w.id).min());
    for (key, wins) in running {
        let first = wins.iter().min_by_key(|w| w.id).map(|w| w.app_id.clone()).unwrap_or_default();
        items.push(item(&first, &key, wins, false));
    }
    items
}

/// The window a left click on `item` focuses; None when it is not running (launch it then). The first click (the
/// app not focused) takes its most recent window; a click while one of its windows is `focused` steps through its
/// windows in window-id order, starting after the focused one and wrapping.
#[must_use]
pub fn click_target(item: &DockItem, focused: Option<u64>) -> Option<u64> {
    let first = *item.windows.first()?;
    let Some(f) = focused.filter(|f| item.windows.contains(f)) else { return Some(first) };
    // the next id above the focused one, else the smallest (wrapping)
    let next = item.windows.iter().copied().filter(|&w| w > f).min();
    next.or_else(|| item.windows.iter().copied().min())
}

/// Which notifications are unread per app, for the dock's badges: a note is unread until its app gets focus. Lives in
/// the Linux backend's `Desk`, updated on every notes or windows change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Badges {
    // contract stub (W3): fields are W3's
}

impl Badges {
    /// The notes, niri's windows or the focused window changed: notes of the focused window's app count as read
    /// (now and while it keeps focus). True when a badge may have changed (the dock is redrawn).
    pub fn update(&mut self, notes: &[Note], windows: &[NiriWindow], focused: Option<u64>) -> bool {
        // contract stub (W3): no badges yet
        let _ = (notes, windows, focused);
        false
    }

    /// Sets each item's [`DockItem::badge`]: its unread notes, matched by `desktop_entry` or the app name to the app id
    /// without case.
    pub fn fill(&self, items: &mut [DockItem], notes: &[Note]) {
        // contract stub (W3): no badges yet
        let _ = (items, notes);
    }
}

/// The magnification of each icon for the cursor at `cursor` (None: not hovered), all in the same units as
/// `centres` (the icons' resting centres) and `pitch` (their spacing): 1.5 at the cursor, falling off over two
/// neighbours, 1.0 elsewhere.
#[must_use]
pub fn magnify(centres: &[f32], cursor: Option<f32>, pitch: f32) -> Vec<f32> {
    let _ = (centres, cursor, pitch);
    todo!("contract stub (W3)")
}

/// What the dock's right-click menu does. W3 may change this enum freely (no other caller).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockAction {
    NewWindow,
    /// niri `CloseWindow` on the app's most recent window.
    Close,
    /// Every window of the app ("Close all" when it has more than one).
    CloseAll,
    Pin,
    Unpin,
}

/// The right-click menu of `item`: "New window", "Close" / "Close all", "Pin" / "Unpin", in `lang`.
#[must_use]
pub fn menu(item: &DockItem, lang: Lang) -> Vec<MenuItem> {
    let _ = (item, lang);
    todo!("contract stub (W3)")
}

/// The action of menu item `id` (from [`menu`]).
#[must_use]
pub fn action(id: i32) -> Option<DockAction> {
    let _ = id;
    todo!("contract stub (W3)")
}

/// The pins after dragging `items[from]` to position `to` among the items: pinned ones move within the pins; an
/// unpinned one dropped into the pinned range is pinned there.
#[must_use]
pub fn reorder(pins: &[String], items: &[DockItem], from: usize, to: usize) -> Vec<String> {
    let _ = (pins, items, from, to);
    todo!("contract stub (W3)")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: u64, app_id: &str, ts: Option<u64>) -> NiriWindow {
        NiriWindow { id, app_id: app_id.into(), workspace_id: Some(1), focus_ts: ts.map(Duration::from_secs) }
    }

    #[test]
    fn pins_come_first_in_order_then_running_apps_by_their_oldest_window() {
        let pins: Vec<String> = ["kitty", "firefox", "thunar"].map(String::from).into();
        let windows = [
            win(9, "org.gnome.Nautilus", Some(5)),
            win(4, "Kitty", Some(1)),
            win(12, "kitty", Some(7)),
            win(3, "", Some(9)),
            win(7, "foot", None),
            win(6, "mpv", Some(2)),
            win(2, "Foot", Some(3)),
        ];
        let mut looks = HashMap::new();
        let icon = crate::Icon { w: 1, h: 1, rgba: vec![0u8; 4].into() };
        looks.insert("kitty".to_string(), AppLook { app_id: "kitty".into(), name: "Kitty Terminal".into(), icon: Some(icon.clone()) });
        looks.insert("foot".to_string(), AppLook { app_id: "Foot".into(), name: String::new(), icon: None });
        let items = fold(&pins, &windows, Some(12), &looks);
        let ids: Vec<&str> = items.iter().map(|i| i.app_id.as_str()).collect();
        assert_eq!(ids, ["kitty", "firefox", "thunar", "Foot", "mpv", "org.gnome.Nautilus"], "foot's oldest window is 2, mpv's 6, nautilus' 9");
        let kitty = &items[0];
        assert!(kitty.pinned && kitty.focused && kitty.running());
        assert_eq!(kitty.windows, [12, 4], "both cases match the pin, the most recent first");
        assert_eq!((kitty.name.as_str(), kitty.icon.as_ref()), ("Kitty Terminal", Some(&icon)));
        assert!(items[1].pinned && !items[1].running() && !items[1].focused);
        assert_eq!((items[1].name.as_str(), items[1].icon.as_ref()), ("firefox", None), "no look: the app id, no icon");
        let foot = &items[3];
        assert!(!foot.pinned && foot.running() && !foot.focused);
        assert_eq!(foot.windows, [2, 7], "never focused goes last");
        assert_eq!(foot.name, "Foot", "an empty Name= falls back to the app id");
        assert!(items.iter().all(|i| !i.windows.contains(&3)), "no app id: left out");
    }

    #[test]
    fn duplicate_pins_show_once_and_nothing_runs_without_windows() {
        let pins: Vec<String> = ["kitty", "Kitty", ""].map(String::from).into();
        let items = fold(&pins, &[], None, &HashMap::new());
        assert_eq!(items.len(), 1);
        assert!(!items[0].running() && !items[0].focused);
        assert_eq!(click_target(&items[0], None), None, "not running: launch");
    }

    #[test]
    fn clicks_take_the_latest_window_then_cycle_by_window_id() {
        // window 20 was focused last, then 5, then 11
        let windows = [win(11, "kitty", Some(1)), win(5, "kitty", Some(2)), win(20, "kitty", Some(3)), win(30, "foot", Some(4))];
        let pins = vec!["kitty".to_string()];
        let fold_at = |focused| fold(&pins, &windows, Some(focused), &HashMap::new()).remove(0);
        // first click while another app is focused: the most recent kitty
        let first = click_target(&fold_at(30), Some(30));
        assert_eq!(first, Some(20));
        // repeated clicks while kitty is focused: up in id order, wrapping
        let second = click_target(&fold_at(20), Some(20));
        assert_eq!(second, Some(5), "wraps past the largest id");
        let third = click_target(&fold_at(5), Some(5));
        assert_eq!(third, Some(11));
        assert_eq!(click_target(&fold_at(11), Some(11)), Some(20));
        // one window: it stays
        let one = DockItem { windows: vec![8], ..DockItem::default() };
        assert_eq!((click_target(&one, Some(8)), click_target(&one, None)), (Some(8), Some(8)));
    }
}
