//! The keyboard (milestone 4, W4 owns this file): sctk's `KeyboardHandler` with xkbcommon and key repeat on the
//! main loop, and `zwp_text_input_v3` (wayland-protocols `unstable`) for Korean typing in the launcher through
//! fcitx5, with the preedit shown. Key events go to the launcher or the password prompt, whichever has focus; nothing
//! else of ours ever takes keyboard focus. The prompt never enables text input (V9): it reads raw xkb keysyms.
//!
//! Frozen hooks (called from `mod.rs`): [`Keyboard::new`], [`App::keyboard_seat`], [`App::keyboard_gone`].

use super::App;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::GlobalList,
    protocol::{wl_keyboard::WlKeyboard, wl_seat::WlSeat, wl_surface::WlSurface},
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
    mods: Modifiers,
    text: Option<TextInput>,
}

/// The seat's text input: enabled while the launcher has focus; what the input method sent waits for `done`.
struct TextInput {
    ti: ZwpTextInputV3,
    enabled: bool,
    preedit: Option<String>,
    commit: Option<String>,
}

/// What a key does in the launcher or the prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Key {
    Close,
    Enter,
    Up,
    Down,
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

    /// Stops text input (the launcher closes): the input method drops its preedit.
    pub(super) fn text_off(&mut self) {
        if let Some(t) = self.text.as_mut().filter(|t| t.enabled) {
            t.ti.disable();
            t.ti.commit();
            t.enabled = false;
            t.preedit = None;
            t.commit = None;
        }
    }

    /// Tells the input method where the caret is (surface-local logical px), for its candidate window.
    pub(super) fn caret(&self, (x, y, w, h): (i32, i32, i32, i32)) {
        if let Some(t) = self.text.as_ref().filter(|t| t.enabled) {
            t.ti.set_cursor_rectangle(x, y, w, h);
            t.ti.commit();
        }
    }
}

impl App {
    /// Seat `seat` has a keyboard: take it (one seat), with key repeat on the main loop, and its text input.
    pub(super) fn keyboard_seat(&mut self, qh: &QueueHandle<App>, seat: &WlSeat) {
        if self.keyboard.wl.is_some() {
            return;
        }
        let repeat = Box::new(|app: &mut App, _: &WlKeyboard, e: KeyEvent| app.key(&e));
        match self.seats.get_keyboard_with_repeat(qh, seat, None, self.handle.clone(), repeat) {
            Ok(wl) => {
                self.keyboard.wl = Some(wl);
                self.keyboard.seat = Some(seat.clone());
                self.keyboard.text =
                    self.keyboard.manager.as_ref().map(|m| TextInput { ti: m.get_text_input(seat, qh, Own), enabled: false, preedit: None, commit: None });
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
    }

    /// A key was pressed or repeats: to the prompt or the launcher, whichever has focus.
    fn key(&mut self, e: &KeyEvent) {
        let Some(k) = action(e.keysym, e.utf8.as_deref(), self.keyboard.mods) else { return };
        let Some(focus) = self.keyboard.focus.clone() else { return };
        if self.prompt.find(&|s| s.is(&focus)) {
            self.prompt_key(k);
        } else if self.launcher.find(&|s| s.is(&focus)) {
            self.launcher_key(k);
        }
    }

    /// A text-input event; preedit and commit apply together on `done`.
    fn text_input(&mut self, e: zwp_text_input_v3::Event) {
        let Some(t) = self.keyboard.text.as_mut() else { return };
        match e {
            zwp_text_input_v3::Event::Enter { surface } => {
                // the launcher only: the password prompt takes raw keys (V9)
                if self.launcher.find(&|s| s.is(&surface)) {
                    t.ti.enable();
                    t.ti.set_content_type(ContentHint::None, ContentPurpose::Normal);
                    t.ti.commit();
                    t.enabled = true;
                    self.launcher_caret();
                }
            }
            zwp_text_input_v3::Event::Leave { .. } => {
                if t.enabled {
                    t.ti.disable();
                    t.ti.commit();
                    t.enabled = false;
                }
                t.preedit = None;
                t.commit = None;
                self.launcher_text(None, "");
            }
            zwp_text_input_v3::Event::PreeditString { text, .. } => t.preedit = text,
            zwp_text_input_v3::Event::CommitString { text } => t.commit = text,
            zwp_text_input_v3::Event::Done { .. } => {
                let (commit, preedit) = (t.commit.take(), t.preedit.take().unwrap_or_default());
                if t.enabled {
                    self.launcher_text(commit.as_deref(), &preedit);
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

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, surface: &WlSurface, _: u32) {
        if self.keyboard.focus.as_ref() == Some(surface) {
            self.keyboard.focus = None;
        }
        // the launcher closes when it loses focus; the prompt waits for an answer
        if self.launcher.find(&|s| s.is(surface)) {
            self.close_launcher();
        }
    }

    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, e: KeyEvent) {
        self.key(&e);
    }

    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, e: KeyEvent) {
        self.key(&e);
    }

    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, _: KeyEvent) {}

    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, mods: Modifiers, _: RawModifiers, _: u32) {
        self.keyboard.mods = mods;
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
