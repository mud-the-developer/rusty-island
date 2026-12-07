//! The desktop companion: the user's character (PNG frames per state, see docs/companion-art.md) or, until there is
//! art, a drawn blob with a face, plus the speech bubble with the agent's permission request and Allow / Deny.
//! Frames are scaled to the character's on-screen size once, when loaded, so many large PNGs cost little memory.

use crate::island::{baseline, fill, rrect, stroke};
use crate::{Fonts, Rgba, Weight};
use island_core::{
    companion::Mode,
    config::{Anim, Art},
    i18n::Lang,
};
use std::path::Path;
use tiny_skia::{FilterQuality, PathBuilder, Pixmap, PixmapPaint, Transform};

/// What the character does: the companion's mode, or what the mouse does to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Look {
    Idle,
    Working,
    Ask,
    Done,
    Error,
    Offline,
    Drag,
    Poke,
}

impl Look {
    const ALL: [Look; 8] = [Look::Idle, Look::Working, Look::Ask, Look::Done, Look::Error, Look::Offline, Look::Drag, Look::Poke];

    #[must_use]
    pub fn of(m: Mode) -> Self {
        match m {
            Mode::Offline => Self::Offline,
            Mode::Idle => Self::Idle,
            Mode::Working => Self::Working,
            Mode::Ask => Self::Ask,
            Mode::Done => Self::Done,
            Mode::Error => Self::Error,
        }
    }

    /// The art folder's sub-folder.
    #[must_use]
    pub fn dir(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Ask => "ask",
            Self::Done => "done",
            Self::Error => "error",
            Self::Offline => "offline",
            Self::Drag => "drag",
            Self::Poke => "poke",
        }
    }

    /// The state whose frames stand in for a missing optional one.
    fn fallback(self) -> Option<Self> {
        match self {
            Self::Offline | Self::Drag => Some(Self::Idle),
            Self::Poke => Some(Self::Done),
            _ => None,
        }
    }

    fn anim(self, art: &Art) -> Anim {
        match self {
            Self::Idle => art.idle,
            Self::Working => art.working,
            Self::Ask => art.ask,
            Self::Done => art.done,
            Self::Error => art.error,
            Self::Offline => art.offline,
            Self::Drag => art.drag,
            Self::Poke => art.poke,
        }
    }
}

/// The character's frames, already at their on-screen size.
pub struct Sprites {
    px: u32,
    art: Art,
    frames: Vec<(Look, Vec<Pixmap>)>,
}

impl Sprites {
    /// Loads `<dir>/<state>/*.png` (sorted by name), scaled to `px` square. A missing folder is fine: the drawn
    /// character stands in for states without frames.
    #[must_use]
    pub fn load(dir: Option<&Path>, art: Art, px: u32) -> Self {
        let px = px.clamp(24, 512);
        let mut raw = Vec::new();
        if let Some(dir) = dir {
            for look in Look::ALL {
                let Ok(rd) = std::fs::read_dir(dir.join(look.dir())) else { continue };
                let mut files: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png"))).collect();
                files.sort();
                let list: Vec<Pixmap> = files.iter().take(48).filter_map(|f| Pixmap::load_png(f).ok()).collect();
                if !list.is_empty() {
                    raw.push((look, list));
                }
            }
        }
        // Art is often drawn small on a big transparent canvas; cut the margin every frame shares (one box for all,
        // so the character doesn't jump between states) and let the character itself fill the size.
        let shared = raw.iter().flat_map(|(_, l)| l).filter_map(opaque_box).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        let frames = raw
            .into_iter()
            .map(|(look, list)| {
                let list = list
                    .into_iter()
                    .map(|p| {
                        let cut = shared.and_then(|(x0, y0, x1, y1)| p.clone_rect(tiny_skia::IntRect::from_ltrb(x0 as i32, y0 as i32, x1 as i32, y1 as i32)?));
                        fit(cut.as_ref().unwrap_or(&p), px)
                    })
                    .collect();
                (look, list)
            })
            .collect();
        Self { px, art, frames }
    }

    /// The character's size on screen.
    #[must_use]
    pub fn px(&self) -> u32 {
        self.px
    }

    /// Whether the user's art has frames for any state.
    #[must_use]
    pub fn has_art(&self) -> bool {
        !self.frames.is_empty()
    }

    fn frames(&self, look: Look) -> Option<(&[Pixmap], Anim)> {
        let mut l = Some(look);
        while let Some(x) = l {
            if let Some((_, f)) = self.frames.iter().find(|(k, _)| *k == x) {
                return Some((f, x.anim(&self.art)));
            }
            l = x.fallback();
        }
        None
    }

    /// How often `look` needs a new frame (ms), for the caller's timer.
    #[must_use]
    pub fn frame_ms(&self, look: Look) -> u32 {
        // the drawn character moves slowly when nothing happens: every frame is a full redraw and a window update
        let drawn = match look {
            Look::Offline => 3.0,
            Look::Idle | Look::Drag => 6.0,
            _ => 10.0,
        };
        let fps = self.frames(look).map_or(drawn, |(_, a)| a.fps);
        (1000.0 / fps.clamp(1.0, 30.0)) as u32
    }

    /// How long a state that plays once stays up (ms); 0 for looping ones.
    #[must_use]
    pub fn hold_ms(&self, look: Look) -> u64 {
        let a = look.anim(&self.art);
        if a.looped { 0 } else { a.hold_ms }
    }
}

/// `src` scaled into a `px` square, centred, aspect kept.
/// The box around a frame's visible pixels (left, top, right, bottom; exclusive), with a pixel of room for soft edges.
fn opaque_box(p: &Pixmap) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = (p.width(), p.height());
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (i, c) in p.pixels().iter().enumerate() {
        if c.alpha() > 8 {
            let (x, y) = (i as u32 % w, i as u32 / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    (x1 > x0).then(|| (x0.saturating_sub(1), y0.saturating_sub(1), (x1 + 1).min(w), (y1 + 1).min(h)))
}

fn fit(src: &Pixmap, px: u32) -> Pixmap {
    let mut out = Pixmap::new(px, px).expect("a small square");
    let k = px as f32 / src.width().max(src.height()) as f32;
    let (dx, dy) = ((px as f32 - src.width() as f32 * k) / 2.0, px as f32 - src.height() as f32 * k); // bottom-aligned: the feet stay put
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..PixmapPaint::default() };
    out.draw_pixmap(0, 0, src.as_ref(), &paint, Transform::from_row(k, 0.0, 0.0, k, dx, dy), None);
    out
}

/// What the speech bubble says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bubble {
    /// A permission request: `index` of `count` pending.
    Ask { agent: String, tool: String, text: String, detail: String, index: usize, count: usize },
    /// A finished (Done) or failed (Error) turn.
    Note { mode: Mode, agent: String, text: String },
    /// A line about the connection.
    Info { text: String },
}

pub struct CompanionView<'a> {
    pub look: Look,
    /// Milliseconds since the look began, for the animation.
    pub t_ms: u64,
    pub bubble: Option<&'a Bubble>,
    /// The bubble goes under the character (it sits near the top of the screen).
    pub below: bool,
    pub scale: f32,
    pub lang: Lang,
}

/// Where things are in the frame, for clicks.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Hits {
    pub body: (f32, f32, f32, f32),
    pub bubble: Option<(f32, f32, f32, f32)>,
    pub allow: Option<(f32, f32, f32, f32)>,
    pub deny: Option<(f32, f32, f32, f32)>,
    /// The "1/3" counter: shows the next request.
    pub next: Option<(f32, f32, f32, f32)>,
}

const BUBBLE_W: f32 = 290.0;
const BUBBLE_H: f32 = 112.0;
const GAP: f32 = 10.0;
const BG: Rgba = Rgba(28, 28, 32, 238);
const EDGE: Rgba = Rgba(255, 255, 255, 34);
const TEXT: Rgba = Rgba(255, 255, 255, 255);
const DIM: Rgba = Rgba(255, 255, 255, 160);
const BLUE: Rgba = Rgba(10, 132, 255, 255);
const GREY: Rgba = Rgba(255, 255, 255, 40);
const GREEN: Rgba = Rgba(48, 209, 88, 255);
const RED: Rgba = Rgba(255, 69, 58, 255);

/// The surface size for a character of `px` (already scaled) at `scale`: room for the bubble above or below it.
#[must_use]
pub fn companion_size(px: u32, scale: f32) -> (u32, u32) {
    let w = (BUBBLE_W * scale).max(px as f32).ceil() as u32 + 4;
    let h = px + ((BUBBLE_H + GAP) * scale).ceil() as u32 + 4;
    (w, h)
}

/// The character's top-left corner in a surface of `companion_size` (so the window can keep it still on screen).
#[must_use]
pub fn body_origin(pm_w: u32, pm_h: u32, px: u32, below: bool) -> (f32, f32) {
    let x = ((pm_w - px) / 2) as f32;
    let y = if below { 2.0 } else { (pm_h - px - 2) as f32 };
    (x, y)
}

/// Draws one frame into `pm` (cleared first).
pub fn draw_companion(pm: &mut Pixmap, fonts: &mut Fonts, sprites: &Sprites, v: &CompanionView) -> Hits {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let px = sprites.px;
    let (bx, by) = body_origin(pm.width(), pm.height(), px, v.below);
    let mut hits = Hits { body: (bx, by, px as f32, px as f32), ..Hits::default() };
    match sprites.frames(v.look) {
        Some((frames, _)) => {
            let (i, lift) = pose(sprites, v.look, v.t_ms).unwrap_or((0, 0));
            pm.draw_pixmap(bx as i32, by as i32 - lift, frames[i].as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        None => blob(pm, v.look, v.t_ms, bx, by, px as f32),
    }
    if let Some(b) = v.bubble {
        bubble(pm, fonts, b, v, (bx, by, px as f32), &mut hits);
    }
    hits
}

/// Which of the user's frames shows at `t_ms` and how far it is lifted. Two equal poses draw the same character, so
/// the caller can skip the redraw; None for the drawn stand-in, which changes every frame.
#[must_use]
pub fn pose(sprites: &Sprites, look: Look, t_ms: u64) -> Option<(usize, i32)> {
    let (frames, anim) = sprites.frames(look)?;
    let step = (t_ms as f32 * anim.fps.max(0.1) / 1000.0) as usize;
    let i = if anim.looped { step % frames.len() } else { step.min(frames.len() - 1) };
    // a single still frame gets a little life: whole-pixel bobs, so pixel art stays crisp and nothing is resampled
    let lift = if frames.len() == 1 { bob(look, t_ms, sprites.px as f32) } else { 0 };
    Some((i, lift))
}

/// How many pixels a single-frame character is lifted at `t_ms`: a slow breath, a hop when it asks or is happy.
fn bob(look: Look, t_ms: u64, px: f32) -> i32 {
    let t = t_ms as f32 / 1000.0;
    let tau = std::f32::consts::TAU;
    let h = match look {
        Look::Idle | Look::Working | Look::Offline => (px / 128.0) * (1.0 + (t * tau / 3.2).sin()),
        Look::Ask => (px / 128.0) * 6.0 * (t * tau * 1.2).sin().abs(),
        Look::Done | Look::Poke => (px / 128.0) * 10.0 * (t * tau * 2.0).sin().abs() * (1.0 - (t / 1.5).min(1.0)),
        Look::Error => 0.0,
        Look::Drag => (px / 128.0) * 2.0 * (t * tau * 3.0).sin().abs(),
    };
    h.round() as i32
}

/// The stand-in character: a soft round body whose colour and face follow the look.
fn blob(pm: &mut Pixmap, look: Look, t_ms: u64, x: f32, y: f32, px: f32) {
    let t = t_ms as f32 / 1000.0;
    let tau = std::f32::consts::TAU;
    let (body, face) = match look {
        Look::Idle | Look::Poke | Look::Drag => (Rgba(176, 150, 255, 255), Rgba(40, 24, 80, 255)),
        Look::Working => (Rgba(96, 165, 255, 255), Rgba(10, 30, 70, 255)),
        Look::Ask => (Rgba(255, 184, 64, 255), Rgba(80, 40, 0, 255)),
        Look::Done => (Rgba(88, 214, 141, 255), Rgba(0, 60, 30, 255)),
        Look::Error => (Rgba(255, 110, 100, 255), Rgba(80, 10, 10, 255)),
        Look::Offline => (Rgba(150, 150, 160, 220), Rgba(50, 50, 60, 255)),
    };
    // breathing, a hop when it asks or is happy, a wobble when dragged
    let breathe = 1.0 + 0.025 * (t * tau / 3.2).sin();
    let hop = match look {
        Look::Ask => ((t * tau * 1.4).sin().abs()) * 0.10,
        Look::Done | Look::Poke => ((t * tau * 2.2).sin().abs()) * 0.08 * (1.0 - (t / 1.5).min(1.0)),
        _ => 0.0,
    };
    let r = px * 0.36;
    let cx = x + px / 2.0 + if look == Look::Drag { (t * tau * 2.0).sin() * px * 0.03 } else { 0.0 };
    let cy = y + px - r * 1.05 - hop * px;
    // shadow
    if let Some(p) = PathBuilder::from_oval(
        tiny_skia::Rect::from_xywh(cx - r * 0.8, y + px - r * 0.18, r * 1.6, r * 0.22).unwrap_or(tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0).expect("unit")),
    ) {
        fill(pm, &p, Rgba(0, 0, 0, 60));
    }
    let (rw, rh) = (r * breathe, r / breathe);
    if let Some(rect) = tiny_skia::Rect::from_xywh(cx - rw, cy - rh, rw * 2.0, rh * 2.0)
        && let Some(p) = PathBuilder::from_oval(rect)
    {
        fill(pm, &p, body);
        stroke(pm, &p, Rgba(255, 255, 255, 90), (px / 64.0).max(1.0));
    }
    // a highlight
    if let Some(rect) = tiny_skia::Rect::from_xywh(cx - rw * 0.55, cy - rh * 0.7, rw * 0.5, rh * 0.32)
        && let Some(p) = PathBuilder::from_oval(rect)
    {
        fill(pm, &p, Rgba(255, 255, 255, 70));
    }
    // eyes
    let (ex, ey, es) = (r * 0.36, cy - r * 0.08, r * 0.16);
    let look_x = if look == Look::Working { (t * tau / 2.4).sin() * es * 0.6 } else { 0.0 };
    let blink = look == Look::Idle && (t % 3.7) < 0.14;
    let w = (px / 40.0).max(1.5);
    for side in [-1.0f32, 1.0] {
        let x0 = cx + side * ex + look_x;
        let mut b = PathBuilder::new();
        match look {
            Look::Done | Look::Poke => {
                // happy arcs
                b.move_to(x0 - es, ey + es * 0.3);
                b.quad_to(x0, ey - es * 1.2, x0 + es, ey + es * 0.3);
                if let Some(p) = b.finish() {
                    stroke(pm, &p, face, w * 1.3);
                }
            }
            Look::Error => {
                b.move_to(x0 - es * 0.8, ey - es * 0.8);
                b.line_to(x0 + es * 0.8, ey + es * 0.8);
                b.move_to(x0 + es * 0.8, ey - es * 0.8);
                b.line_to(x0 - es * 0.8, ey + es * 0.8);
                if let Some(p) = b.finish() {
                    stroke(pm, &p, face, w * 1.2);
                }
            }
            Look::Offline => {
                b.move_to(x0 - es, ey);
                b.line_to(x0 + es, ey);
                if let Some(p) = b.finish() {
                    stroke(pm, &p, face, w);
                }
            }
            _ if blink => {
                b.move_to(x0 - es, ey);
                b.line_to(x0 + es, ey);
                if let Some(p) = b.finish() {
                    stroke(pm, &p, face, w);
                }
            }
            _ => {
                let big = if look == Look::Ask { 1.25 } else { 1.0 };
                if let Some(p) = PathBuilder::from_circle(x0, ey, es * big) {
                    fill(pm, &p, face);
                }
                if let Some(p) = PathBuilder::from_circle(x0 + es * 0.35, ey - es * 0.4, es * 0.32 * big) {
                    fill(pm, &p, Rgba(255, 255, 255, 230));
                }
            }
        }
    }
    // mouth
    let my = cy + r * 0.3;
    let mut b = PathBuilder::new();
    match look {
        Look::Done | Look::Poke => {
            b.move_to(cx - r * 0.22, my - r * 0.04);
            b.quad_to(cx, my + r * 0.22, cx + r * 0.22, my - r * 0.04);
        }
        Look::Error => {
            b.move_to(cx - r * 0.18, my + r * 0.08);
            b.quad_to(cx, my - r * 0.1, cx + r * 0.18, my + r * 0.08);
        }
        Look::Ask => {
            if let Some(p) = PathBuilder::from_circle(cx, my + r * 0.02, r * 0.08) {
                fill(pm, &p, face);
            }
        }
        _ => {
            b.move_to(cx - r * 0.12, my);
            b.quad_to(cx, my + r * 0.08, cx + r * 0.12, my);
        }
    }
    if let Some(p) = b.finish() {
        stroke(pm, &p, face, w);
    }
    // extras: busy dots, a "!" for a question, z's when asleep
    match look {
        Look::Working => {
            for i in 0..3 {
                let a = t * tau / 1.6 + i as f32 * tau / 3.0;
                if let Some(p) = PathBuilder::from_circle(cx + a.cos() * r * 1.25, cy - r * 0.2 + a.sin() * r * 0.35, r * 0.07) {
                    fill(pm, &p, Rgba(255, 255, 255, 200));
                }
            }
        }
        Look::Ask => {
            let (bx, by) = (cx + r * 0.95, cy - r * 1.0);
            if let Some(p) = rrect(bx - r * 0.07, by - r * 0.35, r * 0.14, r * 0.42, r * 0.07) {
                fill(pm, &p, Rgba(255, 255, 255, 240));
            }
            if let Some(p) = PathBuilder::from_circle(bx, by + r * 0.22, r * 0.08) {
                fill(pm, &p, Rgba(255, 255, 255, 240));
            }
        }
        Look::Offline => {
            let k = (t / 1.5) % 1.0;
            let (zx, zy, zs) = (cx + r * (0.8 + k * 0.3), cy - r * (0.9 + k * 0.5), r * 0.22);
            let mut b = PathBuilder::new();
            b.move_to(zx, zy);
            b.line_to(zx + zs, zy);
            b.line_to(zx, zy + zs);
            b.line_to(zx + zs, zy + zs);
            if let Some(p) = b.finish() {
                stroke(pm, &p, Rgba(255, 255, 255, (200.0 * (1.0 - k)) as u8), w * 0.8);
            }
        }
        Look::Done => {
            for i in 0..4 {
                let a = i as f32 * tau / 4.0 + t * 1.5;
                let (sx, sy) = (cx + a.cos() * r * 1.35, cy - r * 0.3 + a.sin() * r * 0.9);
                let s = r * 0.1 * (1.0 + (t * 6.0 + i as f32).sin()) * 0.6;
                let mut b = PathBuilder::new();
                b.move_to(sx - s, sy);
                b.line_to(sx + s, sy);
                b.move_to(sx, sy - s);
                b.line_to(sx, sy + s);
                if let Some(p) = b.finish() {
                    stroke(pm, &p, Rgba(255, 240, 160, 230), w * 0.8);
                }
            }
        }
        _ => {}
    }
}

fn label(lang: Lang, en: &'static str, ko: &'static str) -> &'static str {
    if lang == Lang::Ko { ko } else { en }
}

fn bubble(pm: &mut Pixmap, fonts: &mut Fonts, b: &Bubble, v: &CompanionView, (bx, by, px): (f32, f32, f32), hits: &mut Hits) {
    let s = v.scale;
    let w = BUBBLE_W * s;
    let h = match b {
        Bubble::Ask { .. } => BUBBLE_H * s,
        Bubble::Note { text, .. } if text.is_empty() => 44.0 * s,
        Bubble::Note { .. } => 64.0 * s,
        Bubble::Info { .. } => 44.0 * s,
    };
    let x = ((pm.width() as f32 - w) / 2.0).round();
    let y = if v.below { by + px + GAP * s } else { by - GAP * s - h };
    let r = 14.0 * s;
    // the body with a small tail pointing at the character
    let mut pb = PathBuilder::new();
    if let Some(p) = rrect(x, y, w, h, r) {
        pb.push_path(&p);
    }
    let tx = bx + px / 2.0;
    let (ty0, ty1) = if v.below { (y + 1.0, y - 8.0 * s) } else { (y + h - 1.0, y + h + 8.0 * s) };
    pb.move_to(tx - 8.0 * s, ty0);
    pb.line_to(tx, ty1);
    pb.line_to(tx + 8.0 * s, ty0);
    pb.close();
    if let Some(p) = pb.finish() {
        fill(pm, &p, BG);
    }
    if let Some(p) = rrect(x + 0.5, y + 0.5, w - 1.0, h - 1.0, r) {
        stroke(pm, &p, EDGE, 1.0);
    }
    hits.bubble = Some((x, y, w, h));
    let pad = 14.0 * s;
    let fpx = 13.0 * s;
    let room = w - 2.0 * pad;
    match b {
        Bubble::Ask { agent, tool, text, detail, index, count } => {
            let mut right = x + w - pad;
            if *count > 1 {
                let c = format!("{}/{}", index + 1, count);
                let cw = fonts.measure(&c, fpx, Weight::Bold) + 12.0 * s;
                let (cx0, cy0) = (right - cw, y + pad - 3.0 * s);
                if let Some(p) = rrect(cx0, cy0, cw, 20.0 * s, 10.0 * s) {
                    fill(pm, &p, GREY);
                }
                fonts.draw(pm, &c, cx0 + 6.0 * s, baseline(cy0 + 10.0 * s, fpx), fpx, Weight::Bold, DIM);
                hits.next = Some((cx0, cy0, cw, 20.0 * s));
                right = cx0 - 6.0 * s;
            }
            let line1 = fonts.fit(agent, fpx, Weight::Bold, right - x - pad);
            fonts.draw(pm, &line1, x + pad, baseline(y + pad + 7.0 * s, fpx), fpx, Weight::Bold, TEXT);
            let what = if text.is_empty() { tool.clone() } else { format!("{tool} · {text}") };
            let line2 = fonts.fit(&what, fpx, Weight::Regular, room);
            fonts.draw(pm, &line2, x + pad, baseline(y + pad + 28.0 * s, fpx), fpx, Weight::Regular, TEXT);
            if !detail.is_empty() {
                let line3 = fonts.fit(detail, fpx * 0.92, Weight::Regular, room);
                fonts.draw(pm, &line3, x + pad, baseline(y + pad + 47.0 * s, fpx * 0.92), fpx * 0.92, Weight::Regular, DIM);
            }
            // Deny and Allow at the bottom right
            let (bw, bh) = (84.0 * s, 28.0 * s);
            let byy = y + h - pad - bh + 4.0 * s;
            let allow = (x + w - pad - bw, byy, bw, bh);
            let deny = (allow.0 - 8.0 * s - bw, byy, bw, bh);
            for ((rx, ry, rw, rh), color, text) in [(deny, GREY, label(v.lang, "Deny", "거절")), (allow, BLUE, label(v.lang, "Allow", "허용"))] {
                if let Some(p) = rrect(rx, ry, rw, rh, rh / 2.0) {
                    fill(pm, &p, color);
                }
                let tw = fonts.measure(text, fpx, Weight::Bold);
                fonts.draw(pm, text, rx + (rw - tw) / 2.0, baseline(ry + rh / 2.0, fpx), fpx, Weight::Bold, TEXT);
            }
            hits.allow = Some(allow);
            hits.deny = Some(deny);
        }
        Bubble::Note { mode, agent, text } => {
            let (dot, what) = if *mode == Mode::Error { (RED, label(v.lang, "failed", "오류")) } else { (GREEN, label(v.lang, "done", "완료")) };
            let ly = if text.is_empty() { y + h / 2.0 } else { y + pad + 7.0 * s }; // one line: centred
            if let Some(p) = PathBuilder::from_circle(x + pad + 4.0 * s, ly, 4.0 * s) {
                fill(pm, &p, dot);
            }
            let tag_w = fonts.measure(what, fpx, Weight::Regular);
            let name = fonts.fit(agent, fpx, Weight::Bold, room - 16.0 * s - tag_w - 8.0 * s);
            let end = fonts.draw(pm, &name, x + pad + 14.0 * s, baseline(ly, fpx), fpx, Weight::Bold, TEXT);
            fonts.draw(pm, what, end + 6.0 * s, baseline(ly, fpx), fpx, Weight::Regular, DIM);
            if !text.is_empty() {
                let line = fonts.fit(text, fpx, Weight::Regular, room);
                fonts.draw(pm, &line, x + pad, baseline(y + pad + 28.0 * s, fpx), fpx, Weight::Regular, DIM);
            }
        }
        Bubble::Info { text } => {
            let line = fonts.fit(text, fpx, Weight::Regular, room);
            fonts.draw(pm, &line, x + pad, baseline(y + h / 2.0, fpx), fpx, Weight::Regular, TEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view<'a>(look: Look, bubble: Option<&'a Bubble>, below: bool) -> CompanionView<'a> {
        CompanionView { look, t_ms: 400, bubble, below, scale: 1.0, lang: Lang::En }
    }

    #[test]
    fn the_drawn_character_stands_in_without_art() {
        let sprites = Sprites::load(None, Art::default(), 128);
        assert!(!sprites.has_art());
        let (w, h) = companion_size(128, 1.0);
        let mut pm = Pixmap::new(w, h).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        for look in Look::ALL {
            let hits = draw_companion(&mut pm, &mut fonts, &sprites, &view(look, None, false));
            let (bx, by, bw, bh) = hits.body;
            let centre = pm.pixel((bx + bw / 2.0) as u32, (by + bh * 0.62) as u32).unwrap();
            assert!(centre.alpha() > 200, "{look:?} draws a body");
            assert_eq!(pm.pixel(1, 1).unwrap().alpha(), 0, "{look:?}: no bubble, a clear corner");
        }
    }

    #[test]
    fn the_bubble_sits_above_or_below_and_has_its_buttons() {
        let sprites = Sprites::load(None, Art::default(), 128);
        let (w, h) = companion_size(128, 1.0);
        let mut pm = Pixmap::new(w, h).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let ask = Bubble::Ask { agent: "rusty-island".into(), tool: "Bash".into(), text: "npm test".into(), detail: String::new(), index: 0, count: 2 };
        let up = draw_companion(&mut pm, &mut fonts, &sprites, &view(Look::Ask, Some(&ask), false));
        let (_, uy, _, uh) = up.bubble.unwrap();
        assert!(uy + uh < up.body.1, "above the character");
        assert!(up.allow.is_some() && up.deny.is_some() && up.next.is_some());
        let down = draw_companion(&mut pm, &mut fonts, &sprites, &view(Look::Ask, Some(&ask), true));
        assert!(down.bubble.unwrap().1 > down.body.1 + down.body.3, "below the character");
    }

    #[test]
    fn frames_play_and_fall_back() {
        let dir = std::env::temp_dir().join(format!("rusty-island-art-{}", std::process::id()));
        let idle = dir.join("idle");
        std::fs::create_dir_all(&idle).unwrap();
        for (i, c) in [(0u8, 255u8), (1, 128)] {
            let mut p = Pixmap::new(64, 64).unwrap();
            p.fill(tiny_skia::Color::from_rgba8(c, 0, 0, 255));
            p.save_png(idle.join(format!("{i:03}.png"))).unwrap();
        }
        let sprites = Sprites::load(Some(&dir), Art::default(), 32);
        assert!(sprites.has_art());
        assert!(sprites.frames(Look::Drag).is_some(), "drag falls back to idle");
        assert!(sprites.frames(Look::Working).is_none(), "working has no frames: the drawn one");
        assert_eq!(sprites.frame_ms(Look::Idle), 166);
        assert_eq!(sprites.hold_ms(Look::Done), 3000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
