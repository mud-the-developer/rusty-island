//! The desktop side of rusty-island. [`Island`] is shared: it holds the state, runs the reducer and the springs, and
//! draws frames. Each backend only feeds it events, copies its pixels to a surface and carries out its effects.

#[cfg(windows)]
pub mod win;

use island_core::{
    config::Config,
    i18n::Lang,
    island::{AppEvent, AppState, Effect, UiMode, reduce},
    spring::Spring,
};
use island_draw::{FontSpec, Fonts, IslandView, Pixmap, draw_island};

/// The notch's sizes at 100 % scale. The compact one is as tall as WinRust's 28 px Mac menu bar.
pub const COMPACT: (f32, f32) = (190.0, 28.0);
pub const OPEN: (f32, f32) = (460.0, 88.0);

pub struct Island {
    pub state: AppState,
    pub config: Config,
    lang: Lang,
    fonts: Fonts,
    scale: f32,
    w: Spring,
    h: Spring,
    pm: Pixmap,
    rect: (f32, f32, f32, f32),
}

impl Island {
    #[must_use]
    pub fn new(config: Config, lang: Lang, fonts: Fonts, scale: f32) -> Self {
        let pm = canvas(scale);
        Self {
            state: AppState::default(),
            config,
            lang,
            fonts,
            scale,
            w: Spring::new(COMPACT.0 * scale),
            h: Spring::new(COMPACT.1 * scale),
            pm,
            rect: (0.0, 0.0, 0.0, 0.0),
        }
    }

    /// The surface size: room for the open pill.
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
        let (next, effects) = reduce(&self.state, e);
        self.state = next;
        effects
    }

    /// Whether the state has a deadline the caller must wake up for with `Tick`.
    #[must_use]
    pub fn waiting(&self) -> bool {
        self.state.auto_open_until_ms.is_some() || self.state.feedback.is_some()
    }

    /// Advances the springs by `dt_ms` and draws. Returns true while the pill is still moving.
    pub fn frame(&mut self, dt_ms: f32) -> bool {
        let (tw, th) = if self.state.mode == UiMode::Open { OPEN } else { COMPACT };
        let moving_w = self.w.step(tw * self.scale, dt_ms);
        let moving_h = self.h.step(th * self.scale, dt_ms);
        let view = IslandView {
            state: &self.state,
            lang: self.lang,
            w: self.w.value,
            h: self.h.value,
            compact_h: COMPACT.1 * self.scale,
            open_h: OPEN.1 * self.scale,
            scale: self.scale,
            font_px: self.config.island.font_px,
        };
        self.rect = draw_island(&mut self.pm, &mut self.fonts, &view);
        moving_w || moving_h
    }

    /// The last frame: premultiplied RGBA.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        self.pm.data()
    }

    /// Whether (x, y) on the surface is on the pill.
    #[must_use]
    pub fn hit(&self, x: f32, y: f32) -> bool {
        let (rx, ry, rw, rh) = self.rect;
        x >= rx && x < rx + rw && y >= ry && y < ry + rh
    }
}

fn canvas(scale: f32) -> Pixmap {
    let w = ((OPEN.0 + 2.0 * island_draw::SHOULDER) * scale).ceil() as u32 + 4;
    let h = (OPEN.1 * scale).ceil() as u32 + 4;
    Pixmap::new(w, h).expect("a surface of a few hundred pixels")
}

/// The fonts to try, regular and bold chains: a Latin UI face, then a Korean one.
#[must_use]
pub fn default_fonts() -> (Vec<FontSpec>, Vec<FontSpec>) {
    let spec = |p: std::path::PathBuf, index| FontSpec { path: p, index };
    #[cfg(windows)]
    {
        let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        let f = |n: &str| spec(dir.join(n), 0);
        (vec![f("segoeui.ttf"), f("malgun.ttf"), f("seguisym.ttf")], vec![f("segoeuib.ttf"), f("malgunbd.ttf"), f("seguisym.ttf")])
    }
    #[cfg(not(windows))]
    {
        // Arch's noto-fonts and noto-fonts-cjk (KR is face 1 of the collection); the Linux backend asks fontconfig
        let f = |p: &str, i| spec(p.into(), i);
        (
            vec![f("/usr/share/fonts/noto/NotoSans-Regular.ttf", 0), f("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 1)],
            vec![f("/usr/share/fonts/noto/NotoSans-Bold.ttf", 0), f("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc", 1)],
        )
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
        assert!(alpha > 240, "alpha {alpha} after {n} frames, rect {:?}", i.rect);
    }
}
