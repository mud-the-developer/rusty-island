//! Owns the seat's xkbcommon keyboard, repeat, and Wayland text input. Raw keys go to the exclusive surface with
//! keyboard focus; the launcher and drawer accept IME composition, while the Wi-Fi prompt only reads raw keys.

use super::App;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::GlobalList,
    protocol::{wl_callback::WlCallback, wl_keyboard::WlKeyboard, wl_seat::WlSeat, wl_surface::WlSurface},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
};

/// The seat's keyboard and the text-input manager.
#[derive(Default)]
pub(super) struct Keyboard {
    manager: Option<ZwpTextInputManagerV3>,
    seat: Option<WlSeat>,
    wl: Option<WlKeyboard>,
    /// The surface with keyboard focus.
    focus: Option<WlSurface>,
    drawer_focus_check: Option<WlCallback>,
    mods: Modifiers,
    text: Option<TextInput>,
}

/// Pending IME events belong to the focused search surface and apply together on `done`.
struct TextInput {
    ti: ZwpTextInputV3,
    surface: Option<WlSurface>,
    caret: Option<(i32, i32, i32, i32)>,
    preedit: Option<String>,
    commit: Option<String>,
}

/// What a key does on an exclusive keyboard surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Key {
    Close,
    Enter,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    First,
    Last,
    NextSection,
    PrevSection,
    Backspace,
    DeleteWord,
    Clear,
    Text(String),
}

/// The action of `sym` (with its text `utf8`) under `mods`; None for keys that do nothing.
pub(super) fn action(sym: Keysym, utf8: Option<&str>, mods: Modifiers) -> Option<Key> {
    let ctrl = mods.ctrl && !mods.alt && !mods.logo;
    let key = match sym {
        Keysym::Escape => Key::Close,
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Up | Keysym::KP_Up => Key::Up,
        Keysym::Down | Keysym::KP_Down => Key::Down,
        Keysym::Left | Keysym::KP_Left => Key::Left,
        Keysym::Right | Keysym::KP_Right => Key::Right,
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::PageDown,
        Keysym::Home | Keysym::KP_Home => Key::First,
        Keysym::End | Keysym::KP_End => Key::Last,
        Keysym::ISO_Left_Tab => Key::PrevSection,
        Keysym::Tab if mods.shift => Key::PrevSection,
        Keysym::Tab => Key::NextSection,
        Keysym::BackSpace if ctrl || mods.alt => Key::DeleteWord,
        Keysym::BackSpace => Key::Backspace,
        Keysym::n | Keysym::N | Keysym::j | Keysym::J if ctrl => Key::Down,
        Keysym::p | Keysym::P | Keysym::k | Keysym::K if ctrl => Key::Up,
        Keysym::w | Keysym::W if ctrl => Key::DeleteWord,
        Keysym::u | Keysym::U if ctrl => Key::Clear,
        Keysym::bracketleft | Keysym::c | Keysym::C if ctrl => Key::Close,
        _ => {
            if mods.ctrl || mods.alt || mods.logo {
                return None;
            }
            let text = utf8.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))?;
            Key::Text(text.to_string())
        }
    };
    Some(key)
}

impl Keyboard {
    /// Binds what it needs from the registry (the text-input manager) at start.
    pub(super) fn new(globals: &GlobalList, qh: &QueueHandle<App>) -> Self {
        Self { manager: globals.bind(qh, 1..=1, Own).ok(), ..Self::default() }
    }

    /// Stops text input when its search surface closes or loses focus.
    pub(super) fn text_off(&mut self) {
        if let Some(t) = self.text.as_mut()
            && t.surface.take().is_some()
        {
            t.ti.disable();
            t.ti.commit();
            t.caret = None;
            t.preedit = None;
            t.commit = None;
        }
    }

    /// Tells the input method where the caret is (surface-local logical px), for its candidate window.
    pub(super) fn caret(&mut self, rect: (i32, i32, i32, i32)) {
        if let Some(t) = self.text.as_mut().filter(|t| t.surface.is_some() && t.caret != Some(rect)) {
            let (x, y, w, h) = rect;
            t.ti.set_cursor_rectangle(x, y, w, h);
            t.caret = Some(rect);
            t.ti.commit();
        }
    }

    pub(super) fn drawer_closed(&mut self) {
        self.drawer_focus_check = None;
        self.text_off();
    }
}

impl App {
    /// Seat `seat` has a keyboard: take it (one seat), with key repeat on the main loop, and its text input.
    pub(super) fn keyboard_seat(&mut self, qh: &QueueHandle<App>, seat: &WlSeat) {
        if self.keyboard.wl.is_some() {
            return;
        }
        let repeat = Box::new(|app: &mut App, _: &WlKeyboard, e: KeyEvent| app.key(&e, true));
        match self.seats.get_keyboard_with_repeat(qh, seat, None, self.handle.clone(), repeat) {
            Ok(wl) => {
                self.keyboard.wl = Some(wl);
                self.keyboard.seat = Some(seat.clone());
                self.keyboard.text = self.keyboard.manager.as_ref().map(|m| TextInput {
                    ti: m.get_text_input(seat, qh, Own),
                    surface: None,
                    caret: None,
                    preedit: None,
                    commit: None,
                });
            }
            Err(e) => eprintln!("rusty-island: no keyboard: {e}"),
        }
    }

    /// Seat `seat` lost its keyboard.
    pub(super) fn keyboard_gone(&mut self, seat: &WlSeat) {
        if self.keyboard.seat.as_ref() != Some(seat) {
            return;
        }
        if let Some(t) = self.keyboard.text.take() {
            t.ti.destroy();
        }
        if let Some(wl) = self.keyboard.wl.take()
            && wl.version() >= 3
        {
            wl.release();
        }
        self.keyboard.seat = None;
        self.keyboard.focus = None;
        self.close_launcher();
        self.close_drawer();
    }

    /// A key was pressed or repeats: only the surface with keyboard focus sees it.
    fn key(&mut self, e: &KeyEvent, repeat: bool) {
        let Some(k) = action(e.keysym, e.utf8.as_deref(), self.keyboard.mods) else { return };
        let Some(focus) = self.keyboard.focus.clone() else { return };
        if repeat && k == Key::Close && self.drawer.focused(&focus) {
            return;
        }
        if self.drawer_popup_surface().is_some_and(|popup| self.drawer.focused(&focus) || popup == &focus) {
            if k == Key::Close {
                self.close_popup();
            }
            return;
        }
        if self.prompt.find(&|s| s.is(&focus)) {
            self.prompt_key(k);
        } else if self.launcher.focused(&focus) {
            self.launcher_key(k);
        } else if self.drawer.focused(&focus) {
            self.drawer_key(k);
        }
    }

    fn check_drawer_focus(&mut self, conn: &Connection, parent: WlSurface, settling: bool) {
        self.keyboard.drawer_focus_check = Some(conn.display().sync(&self.qh, DrawerFocusCheck { parent, settling }));
    }

    /// The old popup surface may already be destroyed by the time a keyboard leave arrives.
    pub(super) fn drawer_popup_closed(&mut self, popup: &WlSurface) {
        if let Some(parent) = self.drawer.surface()
            && (self.keyboard.focus.as_ref() == Some(popup) || self.keyboard.drawer_focus_check.is_some())
            && let Some(backend) = parent.backend().upgrade()
        {
            self.check_drawer_focus(&Connection::from_backend(backend), parent.clone(), true);
        }
    }

    /// A text-input event; preedit and commit apply together on `done`.
    fn text_input(&mut self, e: zwp_text_input_v3::Event) {
        let Some(t) = self.keyboard.text.as_mut() else { return };
        match e {
            zwp_text_input_v3::Event::Enter { surface } => {
                let drawer = self.drawer.focused(&surface);
                // The password prompt takes raw keys only.
                if drawer || self.launcher.focused(&surface) {
                    t.surface = Some(surface);
                    t.caret = None;
                    t.preedit = None;
                    t.commit = None;
                    t.ti.enable();
                    t.ti.set_content_type(ContentHint::None, ContentPurpose::Normal);
                    t.ti.commit();
                    if drawer {
                        self.drawer_caret();
                    } else {
                        self.launcher_caret();
                    }
                }
            }
            zwp_text_input_v3::Event::Leave { surface } if t.surface.as_ref() == Some(&surface) => {
                self.keyboard.text_off();
                if self.drawer.focused(&surface) {
                    self.drawer_text(None, "");
                } else if self.launcher.focused(&surface) {
                    self.launcher_text(None, "");
                }
            }
            zwp_text_input_v3::Event::PreeditString { text, .. } if t.surface.is_some() => t.preedit = text,
            zwp_text_input_v3::Event::CommitString { text } if t.surface.is_some() => t.commit = text,
            zwp_text_input_v3::Event::Done { .. } => {
                let (commit, preedit) = (t.commit.take(), t.preedit.take().unwrap_or_default());
                if let Some(surface) = &t.surface {
                    if self.drawer.focused(surface) {
                        self.drawer_text(commit.as_deref(), &preedit);
                    } else if self.launcher.focused(surface) {
                        self.launcher_text(commit.as_deref(), &preedit);
                    }
                }
            }
            // no surrounding text is sent, so there is none to delete
            _ => {}
        }
    }
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, surface: &WlSurface, _: u32, _: &[u32], _: &[Keysym]) {
        self.keyboard.focus = Some(surface.clone());
    }

    fn leave(&mut self, conn: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, surface: &WlSurface, _: u32) {
        if self.keyboard.focus.as_ref() == Some(surface) {
            self.keyboard.focus = None;
        }
        // Search surfaces close on focus loss; the password prompt waits for an answer.
        if self.launcher.focused(surface) {
            self.close_launcher();
        } else if let Some(parent) = self.drawer.surface()
            && owns_drawer_focus(parent, self.drawer_popup_surface(), Some(surface))
            && self.keyboard.drawer_focus_check.is_none()
        {
            if self.drawer_popup_surface().is_some() {
                // Leave can mean another in-client surface received focus; wait for its enter before closing.
                self.check_drawer_focus(conn, parent.clone(), false);
            } else {
                self.close_drawer();
            }
        }
    }

    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, e: KeyEvent) {
        self.key(&e, false);
    }

    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, e: KeyEvent) {
        self.key(&e, true);
    }

    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, _: KeyEvent) {}

    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, mods: Modifiers, _: RawModifiers, _: u32) {
        self.keyboard.mods = mods;
    }
}

fn owns_drawer_focus<T: PartialEq>(parent: &T, popup: Option<&T>, focused: Option<&T>) -> bool {
    focused.is_some_and(|focus| focus == parent || Some(focus) == popup)
}

struct DrawerFocusCheck {
    parent: WlSurface,
    settling: bool,
}

impl Dispatch2<WlCallback, App> for DrawerFocusCheck {
    fn event(&self, app: &mut App, callback: &WlCallback, _: <WlCallback as Proxy>::Event, conn: &Connection, _: &QueueHandle<App>) {
        if app.keyboard.drawer_focus_check.as_ref() != Some(callback) {
            return;
        }
        app.keyboard.drawer_focus_check = None;
        if !app.drawer.focused(&self.parent) || owns_drawer_focus(&self.parent, app.drawer_popup_surface(), app.keyboard.focus.as_ref()) {
            return;
        }
        if self.settling {
            // A compositor may restore layer focus at the end of the dispatch that destroyed the popup.
            app.check_drawer_focus(conn, self.parent.clone(), false);
        } else {
            app.close_drawer();
        }
    }
}

/// The user data of the text-input objects.
struct Own;

impl Dispatch2<ZwpTextInputManagerV3, App> for Own {
    fn event(&self, _: &mut App, _: &ZwpTextInputManagerV3, _: <ZwpTextInputManagerV3 as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl Dispatch2<ZwpTextInputV3, App> for Own {
    fn event(&self, app: &mut App, _: &ZwpTextInputV3, e: zwp_text_input_v3::Event, _: &Connection, _: &QueueHandle<App>) {
        app.text_input(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_transfers_within_the_drawer_but_not_to_another_surface() {
        let (drawer, menu, unrelated) = (1, 2, 3);
        assert!(owns_drawer_focus(&drawer, Some(&menu), Some(&menu)));
        assert!(owns_drawer_focus(&drawer, None, Some(&drawer)), "focus restored after closing the menu");
        assert!(!owns_drawer_focus(&drawer, Some(&menu), Some(&unrelated)));
        assert!(!owns_drawer_focus(&drawer, Some(&menu), None), "focus on another client");
        assert!(!owns_drawer_focus(&drawer, None, Some(&menu)), "a closed popup no longer owns focus");
    }

    fn m(ctrl: bool, shift: bool) -> Modifiers {
        Modifiers { ctrl, shift, ..Modifiers::default() }
    }

    #[test]
    fn keysyms_map_to_launcher_actions() {
        let none = m(false, false);
        let ctrl = m(true, false);
        assert_eq!(action(Keysym::Escape, None, none), Some(Key::Close));
        assert_eq!(action(Keysym::Return, Some("\r"), none), Some(Key::Enter));
        assert_eq!(action(Keysym::KP_Enter, Some("\r"), none), Some(Key::Enter));
        assert_eq!(action(Keysym::Up, None, none), Some(Key::Up));
        assert_eq!(action(Keysym::Down, None, none), Some(Key::Down));
        assert_eq!(action(Keysym::Left, None, none), Some(Key::Left));
        assert_eq!(action(Keysym::KP_Right, None, none), Some(Key::Right));
        assert_eq!(action(Keysym::Home, None, none), Some(Key::First));
        assert_eq!(action(Keysym::End, None, none), Some(Key::Last));
        assert_eq!(action(Keysym::Page_Up, None, none), Some(Key::PageUp));
        assert_eq!(action(Keysym::Page_Down, None, none), Some(Key::PageDown));
        assert_eq!(action(Keysym::n, Some("\u{e}"), ctrl), Some(Key::Down));
        assert_eq!(action(Keysym::p, Some("\u{10}"), ctrl), Some(Key::Up));
        assert_eq!(action(Keysym::Tab, Some("\t"), none), Some(Key::NextSection));
        assert_eq!(action(Keysym::ISO_Left_Tab, None, m(false, true)), Some(Key::PrevSection));
        assert_eq!(action(Keysym::BackSpace, Some("\u{8}"), none), Some(Key::Backspace));
        assert_eq!(action(Keysym::BackSpace, None, ctrl), Some(Key::DeleteWord));
        assert_eq!(action(Keysym::w, None, ctrl), Some(Key::DeleteWord));
        assert_eq!(action(Keysym::u, None, ctrl), Some(Key::Clear));
    }

    #[test]
    fn text_comes_from_printable_keys_without_modifiers() {
        let none = m(false, false);
        assert_eq!(action(Keysym::f, Some("f"), none), Some(Key::Text("f".into())));
        assert_eq!(action(Keysym::F, Some("F"), m(false, true)), Some(Key::Text("F".into())));
        assert_eq!(action(Keysym::equal, Some("="), none), Some(Key::Text("=".into())));
        assert_eq!(action(Keysym::space, Some(" "), none), Some(Key::Text(" ".into())));
        assert_eq!(action(Keysym::f, Some("f"), m(true, false)), None, "Ctrl+F types nothing");
        assert_eq!(action(Keysym::f, Some("f"), Modifiers { logo: true, ..none }), None);
        assert_eq!(action(Keysym::Shift_L, None, none), None);
        assert_eq!(action(Keysym::Delete, Some("\u{7f}"), none), None, "control characters are no text");
    }
}
