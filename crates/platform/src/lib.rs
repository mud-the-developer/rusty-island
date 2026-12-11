//! The desktop side of rusty-island. [`Island`] is shared: it holds the state, runs the reducer and the springs, and
//! draws frames. Each backend only feeds it events, copies its pixels to a surface and carries out its effects.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod win;

use island_core::{
    activity::{self, Activities},
    config::Config,
    i18n::Lang,
    island::{AppEvent, AppState, Effect, UiMode, reduce},
    spring::Spring,
};
use island_draw::{Drawn, FontSpec, Fonts, IslandView, Pixmap, draw_island, inside, open_height, shows_player};

/// The notch's sizes at 100 % scale. The compact one is as tall as WinRust's 28 px Mac menu bar; the open one grows
/// taller when it lists notifications.
pub const COMPACT: (f32, f32) = (190.0, 28.0);
pub const OPEN: (f32, f32) = (460.0, 88.0);

pub struct Island {
    pub state: AppState,
    pub config: Config,
    /// The live activities (milestone 4, W1 feeds them through `linux/activity.rs`).
    pub activities: Activities,
    lang: Lang,
    fonts: Fonts,
    scale: f32,
    w: Spring,
    h: Spring,
    pm: Pixmap,
    drawn: Drawn,
    pointer: Option<(f32, f32)>,
}

impl Island {
    #[must_use]
    pub fn new(config: Config, lang: Lang, fonts: Fonts, scale: f32) -> Self {
        let pm = canvas(scale);
        let activities = Activities::new(config.island.activities, config.ue.bler_alarm_pct);
        Self {
            state: AppState::default(),
            activities,
            config,
            lang,
            fonts,
            scale,
            w: Spring::new(COMPACT.0 * scale),
            h: Spring::new(COMPACT.1 * scale),
            pm,
            drawn: Drawn::default(),
            pointer: None,
        }
    }

    /// The surface size: room for the pill as it is and as it is going to be.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.pm.width(), self.pm.height())
    }

    #[must_use]
    pub fn lang(&self) -> Lang {
        self.lang
    }

    #[must_use]
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The island's fonts, for the Linux bar, dock and tray menu text: one font chain, loaded once.
    #[cfg(target_os = "linux")]
    pub fn fonts_mut(&mut self) -> &mut Fonts {
        &mut self.fonts
    }

    pub fn set_scale(&mut self, scale: f32) {
        if (scale - self.scale).abs() > f32::EPSILON {
            let k = scale / self.scale;
            self.scale = scale;
            self.pm = canvas(scale);
            self.w = Spring::new(self.w.value * k);
            self.h = Spring::new(self.h.value * k);
        }
    }

    /// Runs the reducer. The caller carries out the effects and asks for frames while [`Island::frame`] says so.
    pub fn event(&mut self, e: AppEvent) -> Vec<Effect> {
        if let AppEvent::Tick { now_ms } = e {
            self.activities.tick(now_ms);
        }
        let (next, effects) = reduce(&self.state, e);
        self.state = next;
        effects
    }

    /// Whether the state has a deadline the caller must wake up for with `Tick`.
    #[must_use]
    pub fn waiting(&self) -> bool {
        self.state.auto_open_until_ms.is_some() || self.state.feedback.is_some() || self.activities.waiting()
    }

    /// Advances the springs by `dt_ms` and draws. Returns true while the pill is still moving.
    pub fn frame(&mut self, dt_ms: f32) -> bool {
        // a live activity that wins over the island's state sizes the pill
        let (tw, th) = match self.activities.shown(&self.state) {
            Some(a) => activity::size(&a),
            None if self.state.mode == UiMode::Open => (OPEN.0, open_height(&self.state, OPEN.1)),
            None => COMPACT,
        };
        let moving_w = self.w.step(tw * self.scale, dt_ms);
        let moving_h = self.h.step(th * self.scale, dt_ms);
        let want = canvas_h(self.scale, self.h.value.max(th * self.scale));
        if self.pm.height() != want {
            self.pm = Pixmap::new(self.pm.width(), want).expect("a surface of a few hundred pixels");
        }
        let unix_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        let view = IslandView {
            state: &self.state,
            lang: self.lang,
            w: self.w.value,
            h: self.h.value,
            compact_h: COMPACT.1 * self.scale,
            open_h: OPEN.1 * self.scale,
            scale: self.scale,
            font_px: self.config.island.font_px,
            now: unix_ms / 1000,
            now_ms: unix_ms,
            pointer: self.pointer,
            activities: &self.activities,
        };
        self.drawn = draw_island(&mut self.pm, &mut self.fonts, &view);
        // the open player keeps drawing while the song plays: its level bars dance and its progress moves
        let playing = self.state.mode == UiMode::Open && shows_player(&self.state) && self.state.media.as_ref().is_some_and(|m| m.playing);
        moving_w || moving_h || playing || self.activities.animating(&self.state)
    }

    /// The last frame: premultiplied RGBA.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        self.pm.data()
    }

    /// Whether (x, y) on the surface is on the pill.
    #[must_use]
    pub fn hit(&self, x: f32, y: f32) -> bool {
        inside(self.drawn.rect, x, y)
    }

    /// The pointer moved to (x, y), or left (None). True when that changes what is drawn (a card lights up).
    pub fn set_pointer(&mut self, p: Option<(f32, f32)>) -> bool {
        let before = self.target(self.pointer);
        self.pointer = p;
        before != self.target(p)
    }

    /// What a click at `p` would do: close or open a card, fold a stack, clear.
    fn target(&self, p: Option<(f32, f32)>) -> Option<AppEvent> {
        let (x, y) = p?;
        self.drawn.at(x, y).cloned()
    }

    /// The event for a left click at (x, y).
    #[must_use]
    pub fn click(&self, x: f32, y: f32, now_ms: u64) -> AppEvent {
        self.target(Some((x, y))).unwrap_or(AppEvent::PrimaryClick { now_ms })
    }

    /// The event for the wheel at (x, y): it scrolls the list over the cards, else switches workspaces.
    #[must_use]
    pub fn wheel(&self, x: f32, y: f32, up: bool, now_ms: u64) -> AppEvent {
        if self.drawn.list.is_some_and(|r| inside(r, x, y)) && self.state.hovered {
            AppEvent::ScrollNotes { down: !up }
        } else if up {
            AppEvent::ScrollUp { now_ms }
        } else {
            AppEvent::ScrollDown { now_ms }
        }
    }

    /// The pill's rectangle on the surface (x, y, w, h) in the last frame; None before the first.
    #[must_use]
    pub fn pill_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let r = self.drawn.rect;
        (r.2 > 0.0 && r.3 > 0.0).then_some(r)
    }
}

fn canvas(scale: f32) -> Pixmap {
    let w = ((OPEN.0 + 2.0 * island_draw::SHOULDER) * scale).ceil() as u32 + 4;
    Pixmap::new(w, canvas_h(scale, 0.0)).expect("a surface of a few hundred pixels")
}

/// Room for a pill `h` pixels tall: the plain open card's, or more in steps of 64 px so a growing list does not
/// reallocate every frame.
fn canvas_h(scale: f32, h: f32) -> u32 {
    let min = (OPEN.1 * scale).ceil() as u32 + 4;
    let need = h.ceil() as u32 + 4;
    if need <= min { min } else { need.div_ceil(64) * 64 }
}

/// The fonts to try, regular and bold chains: a Latin UI face, then a Korean one, then symbols. On Linux the
/// configured family comes first through `linux::fonts::resolve`; this is its default.
#[must_use]
pub fn default_fonts() -> (Vec<FontSpec>, Vec<FontSpec>) {
    #[cfg(windows)]
    {
        let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        let f = |n: &str| FontSpec { path: dir.join(n), index: 0 };
        (vec![f("segoeui.ttf"), f("malgun.ttf"), f("seguisym.ttf")], vec![f("segoeuib.ttf"), f("malgunbd.ttf"), f("seguisym.ttf")])
    }
    #[cfg(target_os = "linux")]
    {
        linux::fonts::resolve(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn island() -> Island {
        Island::new(Config::default(), Lang::En, Fonts::new(&[], &[]), 1.0)
    }

    #[test]
    fn hovering_grows_the_pill_until_it_rests_open() {
        let mut i = island();
        assert!(!i.frame(16.0), "compact at rest");
        i.event(AppEvent::HoverChanged(true));
        let mut frames = 0;
        while i.frame(1000.0 / 75.0) {
            frames += 1;
            assert!(frames < 200, "the spring settles");
        }
        assert!(frames > 5, "it animates");
        assert!(i.hit(i.size().0 as f32 / 2.0, 80.0), "the open pill reaches down");
    }

    #[test]
    fn a_scale_change_keeps_the_shape() {
        let mut i = island();
        i.frame(16.0);
        i.set_scale(1.5);
        assert!(!i.frame(16.0));
        assert_eq!(i.size(), (721, 136));
    }
}

#[cfg(test)]
mod notifications {
    use super::*;
    use island_core::{Note, Snapshot};

    fn note(id: u64) -> Note {
        Note { id, app: format!("App{id}"), title: format!("job {id}"), body: "finished".into(), ..Note::default() }
    }

    #[test]
    fn the_list_opens_taller_and_its_cards_take_clicks() {
        let mut i = Island::new(Config::default(), Lang::En, Fonts::new(&[], &[]), 1.0);
        i.event(AppEvent::SnapshotUpdated { snapshot: Snapshot { notes: (1..=3).map(note).collect(), ..Snapshot::default() }, now_ms: 0 });
        i.event(AppEvent::HoverChanged(true));
        while i.frame(13.3) {}
        assert!(i.size().1 > 200, "room for three cards: {:?}", i.size());
        let (r, AppEvent::NoteClicked { id }) = i.drawn.targets[1].clone() else { panic!("{:?}", i.drawn.targets) };
        let (x, y) = (r.0 + 30.0, r.1 + 30.0);
        assert!(i.set_pointer(Some((x, y))), "the card lights up");
        assert!(!i.set_pointer(Some((x + 1.0, y))), "same card, nothing to redraw");
        assert_eq!(i.click(x, y, 5), AppEvent::NoteClicked { id });
        assert_eq!(i.wheel(x, y, false, 5), AppEvent::ScrollNotes { down: true });
        assert_eq!(i.click(2.0, 2.0, 5), AppEvent::PrimaryClick { now_ms: 5 });
        i.event(AppEvent::HoverChanged(false));
        while i.frame(13.3) {}
        assert_eq!(i.size().1, canvas_h(1.0, 0.0), "back to the small surface");
    }
}

#[cfg(test)]
mod back_to_compact {
    use super::*;

    #[test]
    fn the_notch_is_drawn_again_after_closing() {
        let mut i = Island::new(Config::default(), Lang::En, Fonts::new(&[], &[]), 1.0);
        i.event(AppEvent::HoverChanged(true));
        while i.frame(13.3) {}
        i.event(AppEvent::HoverChanged(false));
        let mut n = 0;
        while i.frame(13.3) {
            n += 1;
        }
        let w = i.size().0 as usize;
        let alpha = i.pixels()[(14 * w + w / 2) * 4 + 3];
        assert!(alpha > 240, "alpha {alpha} after {n} frames, rect {:?}", i.drawn.rect);
    }
}
