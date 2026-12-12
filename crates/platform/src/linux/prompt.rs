//! The Wi-Fi password prompt (milestone 4, W4 owns this file, V9): a small layer surface with keyboard focus for
//! W2's Wi-Fi join. Raw xkb keysyms only (no text-input, so no Hangul composition); the text is masked. Enter
//! answers `DeskMsg::Password { ssid, psk: Some(..) }`, Escape (or closing) `psk: None`, through `self.desk_msg`.
//! Cancel and Join buttons answer the same for the pointer. Its buffer pool is its own, dropped on close.
//!
//! Frozen hooks: [`App::ask_password`] (W2 calls it), and from `mod.rs` [`Prompt::find`], [`App::close_prompt`],
//! [`App::rescale_prompt`], [`App::prompt_configured`], [`App::prompt_pointer`].

use super::{
    App,
    desk::DeskMsg,
    keyboard::Key,
    panels::{pixmap, scale_of},
    scale::{Map, Scale120},
    surface::Surface,
};
use island_draw::{PSK_MIN, Pixmap, PromptDrawn, PromptView, draw_prompt, inside, prompt_size};
use smithay_client_toolkit::{
    seat::pointer::{BTN_LEFT, PointerEvent, PointerEventKind},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceConfigure},
    },
    shm::slot::SlotPool,
};

/// The longest passphrase (WPA: 63 characters, or 64 hex digits).
const PSK_MAX: usize = 64;

/// The prompt's surface and the text typed; closed while it has no surface.
#[derive(Default)]
pub(super) struct Prompt {
    open: Option<Box<Open>>,
}

/// An open prompt (field order is drop order: the surface goes before its buffers' pool).
struct Open {
    layer: LayerSurface,
    s: Surface,
    pm: Option<Pixmap>,
    ssid: String,
    psk: Secret,
    /// Enter came with too short a password.
    short: bool,
    drawn: PromptDrawn,
    pool: SlotPool,
}

/// A password: the one typed so far, then the answer on its way to NetworkManager. Its whole buffer is overwritten
/// when dropped (the prompt's buffer never grows: no stale copies), and it never prints.
pub struct Secret(String);

impl Secret {
    fn new() -> Self {
        Self(String::with_capacity(PSK_MAX * 4))
    }

    fn take(&mut self) -> Self {
        std::mem::replace(self, Self::new())
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

impl Clone for Secret {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        // the spare capacity too: what Backspace and Clear left behind
        bytes.clear();
        bytes.resize(bytes.capacity(), 0);
        std::hint::black_box(&bytes);
    }
}

impl Prompt {
    /// Whether its surface is the one `pick` takes.
    pub(super) fn find(&self, pick: &dyn Fn(&Surface) -> bool) -> bool {
        self.open.as_ref().is_some_and(|o| pick(&o.s))
    }
}

impl App {
    /// Asks for the password of Wi-Fi network `ssid`; the answer comes back as `DeskMsg::Password`. A prompt already
    /// open for another network is cancelled (its answer is `psk: None`).
    pub(super) fn ask_password(&mut self, ssid: String) {
        self.close_prompt();
        // one keyboard surface at a time
        self.close_launcher();
        self.close_drawer();
        let Some(output) = self.output.clone() else {
            self.desk_msg(DeskMsg::Password { ssid, psk: None });
            return;
        };
        let scale120 = self.surface.as_ref().map_or(120, |l| l.s.scale120);
        let (w, h) = prompt_size(scale_of(scale120));
        let Ok(pool) = SlotPool::new((w * h * 4 * 2) as usize, &self.shm) else {
            eprintln!("rusty-island: no shared memory for the password prompt");
            self.desk_msg(DeskMsg::Password { ssid, psk: None });
            return;
        };
        let qh = &self.qh;
        let layer = self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Overlay, Some("rusty-island-prompt"), Some(&output));
        // no anchor: centred on the output
        layer.set_anchor(Anchor::empty());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let map = Map::new((w, h), scale120);
        let mut s = Surface::new(layer.wl_surface(), self.fractional.as_ref(), scale120, qh);
        s.fit(map);
        layer.set_size(map.logical.0, map.logical.1);
        layer.commit();
        self.prompt.open = Some(Box::new(Open { layer, s, pm: None, ssid, psk: Secret::new(), short: false, drawn: PromptDrawn::default(), pool }));
    }

    /// Closes the prompt, if open (answering `psk: None`).
    pub(super) fn close_prompt(&mut self) {
        if let Some(o) = self.prompt.open.take() {
            self.desk_msg(DeskMsg::Password { ssid: o.ssid.clone(), psk: None });
        }
    }

    /// The scale of its surface changed.
    pub(super) fn rescale_prompt(&mut self, scale120: Scale120) {
        let Some(o) = self.prompt.open.as_mut().filter(|o| o.s.scale120 != scale120) else { return };
        o.s.scale120 = scale120;
        self.paint_prompt();
    }

    /// A configure of its layer surface.
    pub(super) fn prompt_configured(&mut self, layer: &LayerSurface, config: LayerSurfaceConfigure) {
        let _ = config;
        let Some(o) = self.prompt.open.as_mut().filter(|o| o.layer.wl_surface() == layer.wl_surface()) else { return };
        o.s.configured = true;
        self.paint_prompt();
    }

    /// A pointer event on its surface: Cancel and Join.
    pub(super) fn prompt_pointer(&mut self, e: &PointerEvent) {
        let Some(o) = self.prompt.open.as_ref() else { return };
        if let PointerEventKind::Press { button: BTN_LEFT, .. } = e.kind {
            let (x, y) = o.s.map.to_buffer(e.position.0, e.position.1);
            if inside(o.drawn.cancel, x, y) {
                self.close_prompt();
            } else if inside(o.drawn.join, x, y) {
                self.prompt_key(Key::Enter);
            }
        }
    }

    /// A key while the prompt has focus (raw keysyms: Hangul is not composed here).
    pub(super) fn prompt_key(&mut self, k: Key) {
        let Some(o) = self.prompt.open.as_mut() else { return };
        match k {
            Key::Close => return self.close_prompt(),
            Key::Enter => {
                if o.psk.0.chars().count() < PSK_MIN {
                    o.short = true;
                } else if let Some(mut o) = self.prompt.open.take() {
                    let psk = o.psk.take();
                    let ssid = std::mem::take(&mut o.ssid);
                    drop(o);
                    self.desk_msg(DeskMsg::Password { ssid, psk: Some(psk) });
                    return;
                }
            }
            Key::Backspace => {
                o.psk.0.pop();
            }
            Key::DeleteWord | Key::Clear => o.psk.0.clear(),
            Key::Text(t) => {
                for c in t.chars() {
                    if o.psk.0.chars().count() < PSK_MAX {
                        o.psk.0.push(c);
                    }
                }
                o.short = false;
            }
            _ => return,
        }
        self.paint_prompt();
    }

    fn paint_prompt(&mut self) {
        let lang = self.island.lang();
        let Some(o) = self.prompt.open.as_mut().filter(|o| o.s.configured) else { return };
        let scale = scale_of(o.s.scale120);
        let (w, h) = prompt_size(scale);
        let map = Map::new((w, h), o.s.scale120);
        if o.s.fit(map) {
            o.layer.set_size(map.logical.0, map.logical.1);
        }
        let Some(pm) = pixmap(&mut o.pm, w, h) else { return };
        let view = PromptView { ssid: &o.ssid, chars: o.psk.0.chars().count(), short: o.short, scale, lang };
        o.drawn = draw_prompt(pm, self.island.fonts_mut(), &view);
        o.s.set_input(&self.compositor, Some(map.region(o.drawn.panel)));
        o.s.present(&mut o.pool, &self.qh, pm.data(), w as usize, false);
    }
}
