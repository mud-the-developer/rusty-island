//! A tray item's menu (`com.canonical.dbusmenu`), as the Linux tray reader reads it and `island_draw::draw_menu`
//! draws it: a simple list, submenus inline as indented groups.

/// One entry of a menu. Labels have their `_` mnemonics stripped already.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuItem {
    /// The dbusmenu id, sent back in `Event(id, "clicked")`.
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    /// Invisible items are kept so ids stay stable; they are neither drawn nor hit.
    pub visible: bool,
    pub toggle: Toggle,
    /// A separator line (`type` "separator"); its label is empty.
    pub separator: bool,
    /// A submenu, drawn inline below this item, indented.
    pub children: Vec<MenuItem>,
}

/// A checkmark or radio mark (`toggle-type` / `toggle-state`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Toggle {
    #[default]
    None,
    Check(bool),
    Radio(bool),
}
