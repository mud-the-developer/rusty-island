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

/// The window Waydroid opens for the Android keyboard or candidate bar while a text field has focus: not an app.
pub const WAYDROID_IME: &str = "waydroid.InputMethod";

/// The dock's items: `pins` in order, then running unpinned apps ordered by their smallest window id. App ids match
/// exactly or without case (nothing else: no `StartupWMClass`). Windows without an app id, and Waydroid's keyboard
/// surface ([`WAYDROID_IME`]), are left out. `looks` is keyed by the app id in lower case; a missing look leaves the
/// name as the app id and no icon.
#[must_use]
pub fn fold(pins: &[String], windows: &[NiriWindow], focused: Option<u64>, looks: &HashMap<String, AppLook>) -> Vec<DockItem> {
    // the running apps by lower-case app id, in first-seen order
    let mut groups: Vec<(String, Vec<&NiriWindow>)> = Vec::new();
    for w in windows.iter().filter(|w| !w.app_id.is_empty() && !w.app_id.eq_ignore_ascii_case(WAYDROID_IME)) {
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
    /// The notes read (there while their app had focus), by [`fingerprint`]; only notes still in the list are kept.
    read: Vec<u64>,
    /// The unread notes after the last update, by [`fingerprint`]: a change here may change a badge.
    unread: Vec<u64>,
}

/// A note as the badges tell it apart: a note replaced under the same id with new text counts as new.
fn fingerprint(n: &Note) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    (n.id, n.at, &n.app, &n.title, &n.body).hash(&mut h);
    h.finish()
}

/// Whether note `n`'s `desktop-entry` names app `app_id` (without case).
fn entry_of(n: &Note, app_id: &str) -> bool {
    n.desktop_entry.as_deref().is_some_and(|e| same(e, app_id))
}

/// Whether note `n`'s app name is app `app_id` (without case).
fn named(n: &Note, app_id: &str) -> bool {
    same(&n.app, app_id)
}

fn same(a: &str, b: &str) -> bool {
    !a.is_empty() && (a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase())
}

/// Pins and window IDs use the same case-insensitive identity.
#[must_use]
pub fn is_pinned(pins: &[String], app_id: &str) -> bool {
    pins.iter().any(|pin| same(pin, app_id))
}

/// Append a new pin (including an idle app), or remove every spelling of an existing pin.
#[must_use]
pub fn set_pinned(pins: &[String], app_id: &str, pinned: bool) -> Option<Vec<String>> {
    if app_id.is_empty() || pinned == is_pinned(pins, app_id) {
        return None;
    }
    Some(if pinned {
        pins.iter().cloned().chain(std::iter::once(app_id.to_owned())).collect()
    } else {
        pins.iter().filter(|pin| !same(pin, app_id)).cloned().collect()
    })
}

impl Badges {
    /// The notes, niri's windows or the focused window changed: notes of the focused window's app count as read
    /// (now and while it keeps focus). True when a badge may have changed (the dock is redrawn).
    pub fn update(&mut self, notes: &[Note], windows: &[NiriWindow], focused: Option<u64>) -> bool {
        let prints: Vec<u64> = notes.iter().map(fingerprint).collect();
        self.read.retain(|r| prints.contains(r));
        let app = focused.and_then(|f| windows.iter().find(|w| w.id == f)).map(|w| w.app_id.as_str()).filter(|a| !a.is_empty());
        if let Some(app) = app {
            for (n, p) in notes.iter().zip(&prints) {
                if (entry_of(n, app) || named(n, app)) && !self.read.contains(p) {
                    self.read.push(*p);
                }
            }
        }
        let unread: Vec<u64> = prints.into_iter().filter(|p| !self.read.contains(p)).collect();
        let changed = unread != self.unread;
        self.unread = unread;
        changed
    }

    /// Sets each item's [`DockItem::badge`]: its unread notes, matched by `desktop_entry` or the app name to the app id
    /// without case. A note whose desktop entry names a dock app counts for that app only.
    pub fn fill(&self, items: &mut [DockItem], notes: &[Note]) {
        for item in items.iter_mut() {
            item.badge = 0;
        }
        for n in notes.iter().filter(|n| !self.read.contains(&fingerprint(n))) {
            let target = items.iter().position(|i| entry_of(n, &i.app_id)).or_else(|| items.iter().position(|i| named(n, &i.app_id)));
            if let Some(i) = target {
                items[i].badge = items[i].badge.saturating_add(1);
            }
        }
    }
}

/// The magnification under the cursor.
pub const MAGNIFY: f32 = 1.5;
/// How far the magnification reaches from the cursor, in icon pitches: the icon under it and two neighbours on each
/// side grow; the third is back at 1.0.
pub const REACH: f32 = 3.0;

/// The magnification of each icon for the cursor at `cursor` (None: not hovered), all in the same units as
/// `centres` (the icons' resting centres) and `pitch` (their spacing): 1.5 at the cursor, falling off over two
/// neighbours, 1.0 elsewhere.
///
/// The curve is a raised cosine of the distance over [`REACH`] pitches: smooth at the cursor and where it meets 1.0,
/// and its growth sums to `(MAGNIFY - 1) × REACH` icons wherever the cursor is along a long dock, so the dock widens
/// by a constant amount while the cursor moves along it.
#[must_use]
pub fn magnify(centres: &[f32], cursor: Option<f32>, pitch: f32) -> Vec<f32> {
    let Some(c) = cursor.filter(|c| c.is_finite() && pitch > 0.0) else { return vec![1.0; centres.len()] };
    let reach = REACH * pitch;
    let bell = |x: f32| {
        let t = ((x - c).abs() / reach).min(1.0);
        0.5 * (1.0 + (std::f32::consts::PI * t).cos())
    };
    centres.iter().map(|&x| 1.0 + (MAGNIFY - 1.0) * bell(x)).collect()
}

/// Actions shared by the dock and app drawer menus.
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

impl DockAction {
    const ALL: [Self; 5] = [Self::NewWindow, Self::Close, Self::CloseAll, Self::Pin, Self::Unpin];

    /// The menu item id.
    fn id(self) -> i32 {
        match self {
            Self::NewWindow => 1,
            Self::Close => 2,
            Self::CloseAll => 3,
            Self::Pin => 4,
            Self::Unpin => 5,
        }
    }
}

/// The right-click menu of `item`: "New window" ("Open" when it is not running), "Close" and, with more than one
/// window, "Close all", then "Pin" / "Unpin", in `lang`; the groups apart by separators.
#[must_use]
pub fn menu(item: &DockItem, lang: Lang) -> Vec<MenuItem> {
    let ko = lang == Lang::Ko;
    let entry = |a: DockAction, label: &str| MenuItem { id: a.id(), label: label.into(), enabled: true, visible: true, ..MenuItem::default() };
    let separator = |id| MenuItem { id, visible: true, separator: true, ..MenuItem::default() };
    let mut items = Vec::with_capacity(6);
    match (item.running(), ko) {
        (true, false) => items.push(entry(DockAction::NewWindow, "New Window")),
        (true, true) => items.push(entry(DockAction::NewWindow, "새 창")),
        (false, false) => items.push(entry(DockAction::NewWindow, "Open")),
        (false, true) => items.push(entry(DockAction::NewWindow, "열기")),
    }
    if item.running() {
        items.push(separator(-1));
        items.push(entry(DockAction::Close, if ko { "닫기" } else { "Close" }));
        if item.windows.len() > 1 {
            let label = if ko { format!("창 {}개 모두 닫기", item.windows.len()) } else { format!("Close All {} Windows", item.windows.len()) };
            items.push(entry(DockAction::CloseAll, &label));
        }
    }
    items.push(separator(-2));
    items.push(pin_item(item.pinned, lang));
    items
}

/// The pin toggle shown both on the dock and on an app drawer tile.
#[must_use]
pub fn pin_item(pinned: bool, lang: Lang) -> MenuItem {
    let (action, label) = match (pinned, lang) {
        (false, Lang::En) => (DockAction::Pin, "Pin to dock"),
        (false, Lang::Ko) => (DockAction::Pin, "Dock에 고정"),
        (true, Lang::En) => (DockAction::Unpin, "Unpin from dock"),
        (true, Lang::Ko) => (DockAction::Unpin, "Dock에서 제거"),
    };
    MenuItem { id: action.id(), label: label.into(), enabled: true, visible: true, ..MenuItem::default() }
}

/// The action of a dock or drawer menu item.
#[must_use]
pub fn action(id: i32) -> Option<DockAction> {
    DockAction::ALL.into_iter().find(|a| a.id() == id)
}

/// The pins after dragging `items[from]` to position `to` among the items: pinned ones move within the pins; an
/// unpinned one dropped into the pinned range is pinned there. `to` is where the item ends up, counted in the items
/// as they are now (`items.len() - 1` at most); the pinned range reaches up to the first unpinned item's place, so an
/// unpinned app dragged left up to the pins is pinned after them. The pins come back without empty or duplicate
/// entries, as [`fold`] shows them.
#[must_use]
pub fn reorder(pins: &[String], items: &[DockItem], from: usize, to: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(pins.len() + 1);
    for p in pins.iter().filter(|p| !p.is_empty()) {
        if !out.iter().any(|o| same(o, p)) {
            out.push(p.clone());
        }
    }
    let Some(item) = items.get(from) else { return out };
    let n = out.len();
    match out.iter().position(|p| same(p, &item.app_id)) {
        Some(at) => {
            let pin = out.remove(at);
            out.insert(to.min(n - 1), pin);
        }
        None if to <= n && to != from => out.insert(to, item.app_id.clone()),
        None => {}
    }
    out
}

/// Where `items[from]` lands when dropped at `to` (as [`reorder`] places it): a pinned app among the pins, an
/// unpinned one at `to` when that is in the pinned range (up to the first unpinned item's place), else back where it
/// was. The dock opens the gap there while dragging.
#[must_use]
pub fn drop_at(items: &[DockItem], from: usize, to: usize) -> usize {
    let n = items.iter().filter(|i| i.pinned).count();
    match items.get(from) {
        Some(i) if i.pinned => to.min(n.saturating_sub(1)),
        Some(_) if to <= n => to,
        _ => from,
    }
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
            win(8, "waydroid.InputMethod", Some(4)),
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
        assert!(items.iter().all(|i| !i.windows.contains(&3) && !i.windows.contains(&8)), "no app id or Waydroid's keyboard: left out");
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
    fn note(id: u64, app: &str, entry: Option<&str>) -> Note {
        Note { id, app: app.into(), title: format!("t{id}"), desktop_entry: entry.map(String::from), ..Note::default() }
    }

    fn badges_of(b: &Badges, items: &[DockItem], notes: &[Note]) -> Vec<u32> {
        let mut items = items.to_vec();
        b.fill(&mut items, notes);
        items.iter().map(|i| i.badge).collect()
    }

    #[test]
    fn badges_match_the_desktop_entry_first_then_the_app_name_and_clear_on_focus() {
        let pins: Vec<String> = ["org.telegram.desktop", "firefox", "kitty"].map(String::from).into();
        let windows = [win(1, "org.telegram.desktop", Some(1)), win(2, "firefox", Some(2)), win(3, "kitty", Some(3))];
        let items = fold(&pins, &windows, None, &HashMap::new());
        let notes = vec![
            note(10, "Telegram Desktop", Some("org.telegram.desktop")),
            note(11, "Telegram Desktop", Some("ORG.Telegram.Desktop")),
            note(12, "Firefox", None),
            // the entry names no dock app: the app name still matches
            note(13, "kitty", Some("kitty-open")),
            // an entry that names a dock app wins over a name that names another
            note(14, "firefox", Some("kitty")),
            note(15, "5G", None),
        ];
        let mut b = Badges::default();
        assert!(b.update(&notes, &windows, Some(3)), "kitty is focused: its notes are read at once");
        assert_eq!(badges_of(&b, &items, &notes), [2, 1, 0]);
        // telegram gets focus: its two clear, and stay clear after it loses focus
        assert!(b.update(&notes, &windows, Some(1)));
        assert_eq!(badges_of(&b, &items, &notes), [0, 1, 0]);
        assert!(b.update(&notes, &windows, Some(2)), "firefox's own note, by its name");
        assert_eq!(badges_of(&b, &items, &notes), [0, 0, 0]);
        assert!(!b.update(&notes, &windows, None), "nothing changed");
        // a new note while another app is focused counts; replaced text under the same id counts as new
        let mut more = notes.clone();
        more.push(note(16, "Firefox", None));
        more[2].body = "again".into();
        assert!(b.update(&more, &windows, None));
        assert_eq!(badges_of(&b, &items, &more), [0, 2, 0]);
        // dismissing an unread note drops its badge
        more.pop();
        assert!(b.update(&more, &windows, None));
        assert_eq!(badges_of(&b, &items, &more), [0, 1, 0]);
        // a window without an app id clears nothing
        let anon = [win(9, "", Some(9))];
        assert!(!b.update(&more, &anon, Some(9)));
    }

    #[test]
    fn the_magnification_peaks_at_the_cursor_and_falls_off_over_two_neighbours() {
        let pitch = 60.0;
        let centres: Vec<f32> = (0..9).map(|i| 30.0 + i as f32 * pitch).collect();
        assert_eq!(magnify(&centres, None, pitch), vec![1.0; 9], "not hovered");
        let m = magnify(&centres, Some(centres[4]), pitch);
        assert!((m[4] - MAGNIFY).abs() < 1e-6);
        for i in 0..4 {
            assert!((m[4 - i] - m[4 + i]).abs() < 1e-5, "symmetric: {m:?}");
            assert!(m[4 + i] >= m[4 + i + 1], "falls off monotonically: {m:?}");
        }
        assert!(m[5] > 1.3 && m[6] > 1.05, "two neighbours grow: {m:?}");
        assert!(m[3..=5].iter().all(|&s| s > 1.0) && m[2] > 1.0);
        assert_eq!((m[1], m[7], m[0], m[8]), (1.0, 1.0, 1.0, 1.0), "three away and beyond: 1.0");
        // between two icons: both grow alike, and smoothly with the cursor
        let mid = magnify(&centres, Some(centres[4] + pitch / 2.0), pitch);
        assert!((mid[4] - mid[5]).abs() < 1e-5 && mid[4] < MAGNIFY);
        let near = magnify(&centres, Some(centres[4] + 1.0), pitch);
        assert!((near[4] - MAGNIFY).abs() < 0.01, "continuous at the peak");
        // the total growth is the same wherever the cursor is along a long dock
        let total = |c: f32| magnify(&centres, Some(c), pitch).iter().map(|s| s - 1.0).sum::<f32>();
        for c in [centres[4], centres[4] + 13.0, centres[4] + 30.0] {
            assert!((total(c) - (MAGNIFY - 1.0) * REACH).abs() < 1e-4, "{c}: {}", total(c));
        }
        assert_eq!(magnify(&centres, Some(1e9), pitch), vec![1.0; 9], "far away");
        assert_eq!(magnify(&centres, Some(f32::NAN), pitch), vec![1.0; 9]);
    }

    #[test]
    fn the_menu_follows_the_apps_state_and_maps_back_to_actions() {
        let labels = |item: &DockItem, lang| menu(item, lang).into_iter().map(|m| (m.id, m.label, m.separator)).collect::<Vec<_>>();
        let ids = |item: &DockItem| menu(item, Lang::En).into_iter().filter(|m| !m.separator).map(|m| action(m.id).unwrap()).collect::<Vec<_>>();
        let pinned_idle = DockItem { app_id: "firefox".into(), pinned: true, ..DockItem::default() };
        assert_eq!(ids(&pinned_idle), [DockAction::NewWindow, DockAction::Unpin], "not running: nothing to close");
        assert_eq!(labels(&pinned_idle, Lang::En)[0].1, "Open");
        let one = DockItem { app_id: "mpv".into(), windows: vec![4], ..DockItem::default() };
        assert_eq!(ids(&one), [DockAction::NewWindow, DockAction::Close, DockAction::Pin]);
        let two = DockItem { app_id: "kitty".into(), pinned: true, windows: vec![4, 2], ..DockItem::default() };
        assert_eq!(ids(&two), [DockAction::NewWindow, DockAction::Close, DockAction::CloseAll, DockAction::Unpin]);
        let en = labels(&two, Lang::En);
        assert_eq!(en.iter().filter(|l| l.2).count(), 2, "separators between the groups");
        assert!(en.iter().any(|l| l.1 == "Close All 2 Windows"));
        let ko = labels(&two, Lang::Ko);
        assert_eq!(ko.iter().filter(|l| !l.2).map(|l| l.1.as_str()).collect::<Vec<_>>(), ["새 창", "닫기", "창 2개 모두 닫기", "Dock에서 제거"]);
        assert!(menu(&two, Lang::En).iter().all(|m| m.visible && (m.separator || m.enabled)));
        assert_eq!(action(-1), None, "a separator does nothing");
        assert_eq!(action(99), None);
    }

    #[test]
    fn pin_menu_reflects_case_insensitive_membership_in_both_languages() {
        let pins = ["FireFox".into()];
        for (id, lang, act, label) in [
            ("firefox", Lang::En, DockAction::Unpin, "Unpin from dock"),
            ("FIREFOX", Lang::Ko, DockAction::Unpin, "Dock에서 제거"),
            ("thunar", Lang::En, DockAction::Pin, "Pin to dock"),
            ("thunar", Lang::Ko, DockAction::Pin, "Dock에 고정"),
        ] {
            let item = pin_item(is_pinned(&pins, id), lang);
            assert_eq!((action(item.id), item.label.as_str()), (Some(act), label));
        }
    }

    #[test]
    fn an_idle_app_can_be_pinned_then_unpinned_by_desktop_id() {
        let pins = ["kitty".into()];
        let updated = set_pinned(&pins, "org.gnome.Nautilus", true).unwrap();
        assert_eq!(updated, ["kitty", "org.gnome.Nautilus"]);
        let folded = fold(&updated, &[], None, &HashMap::new());
        assert!(folded[1].pinned && !folded[1].running());
        let folded = fold(&updated, &[win(7, "org.Gnome.Nautilus", Some(7))], None, &HashMap::new());
        assert_eq!(folded.iter().filter(|item| item.running()).map(|item| (&item.app_id, item.pinned)).collect::<Vec<_>>(), [(&updated[1], true)]);
        assert_eq!(set_pinned(&updated, "ORG.GNOME.NAUTILUS", true), None);
        assert_eq!(set_pinned(&updated, "ORG.GNOME.NAUTILUS", false).unwrap(), pins);
    }

    #[test]
    fn dragging_reorders_the_pins_and_pins_an_app_dropped_among_them() {
        let pins: Vec<String> = ["kitty", "firefox", "thunar", "Kitty", ""].map(String::from).into();
        let windows = [win(1, "mpv", Some(1)), win(2, "Foot", Some(2))];
        let items = fold(&pins, &windows, None, &HashMap::new());
        let ids: Vec<&str> = items.iter().map(|i| i.app_id.as_str()).collect();
        assert_eq!(ids, ["kitty", "firefox", "thunar", "mpv", "Foot"]);
        let r = |from, to| reorder(&pins, &items, from, to);
        assert_eq!(r(0, 2), ["firefox", "thunar", "kitty"], "a pin moves right");
        assert_eq!(r(2, 0), ["thunar", "kitty", "firefox"], "and left");
        assert_eq!(r(1, 1), ["kitty", "firefox", "thunar"], "in place: the pins as they show (no duplicate or empty)");
        assert_eq!(r(0, 4), ["firefox", "thunar", "kitty"], "a pin stays among the pins");
        assert_eq!(r(4, 1), ["kitty", "Foot", "firefox", "thunar"], "a running app dropped among the pins is pinned there");
        assert_eq!(r(4, 3), ["kitty", "firefox", "thunar", "Foot"], "up to the pins' end: pinned after them");
        assert_eq!(r(3, 3), ["kitty", "firefox", "thunar"], "not moved: not pinned");
        assert_eq!(r(3, 4), ["kitty", "firefox", "thunar"], "moved among the running apps: nothing changes");
        assert_eq!(r(9, 0), ["kitty", "firefox", "thunar"], "a stale index changes nothing");
        // the gap the dock opens while dragging is where the drop lands
        let at = |from, to| drop_at(&items, from, to);
        assert_eq!([at(0, 2), at(0, 4), at(4, 1), at(4, 3), at(3, 4), at(3, 3), at(9, 0)], [2, 2, 1, 3, 3, 3, 9]);
        let none = fold(&[], &windows, None, &HashMap::new());
        assert_eq!(reorder(&[], &none, 1, 0), ["Foot"], "the first pin");
    }
}
