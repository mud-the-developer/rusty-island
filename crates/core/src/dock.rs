//! The dock's state (Linux): the pinned apps, then the running unpinned ones, folded from niri's windows; and which
//! window a click focuses. The renderer is `island_draw::draw_dock`.

use crate::Icon;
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
    let _ = (pins, windows, focused, looks);
    todo!("D: the dock fold") // contract stub
}

/// The window a left click on `item` focuses; None when it is not running (launch it then). The first click (the
/// app not focused) takes its most recent window; a click while one of its windows is `focused` steps through its
/// windows in window-id order, starting after the focused one and wrapping.
#[must_use]
pub fn click_target(item: &DockItem, focused: Option<u64>) -> Option<u64> {
    let _ = (item, focused);
    todo!("D: dock click cycling") // contract stub
}
