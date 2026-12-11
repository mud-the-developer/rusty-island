//! The control center's panel (milestone 4, W2 owns this file), its glyph and the do-not-disturb mark on the bar, and
//! the do-not-disturb mark in the compact notch. Everything pub here is exported from the crate root.
//!
//! Frozen for the other slices: the `pub(crate)` hooks below, which `draw_bar` and `draw_island` call. W2 shapes
//! `draw_control` / `control_size` / their types freely (only `linux/control.rs` calls them).
//!
//! The panel in the island's look: a solid near-black plate with the faint rim, rounded tiles for Wi-Fi, Bluetooth,
//! do not disturb and the power mode (a round switch that lights up when on), the section of one tile below them
//! (networks, paired devices, profiles), the brightness and volume sliders, and the lock button. Glyphs are vector
//! paths, as on the bar.

use crate::{
    Fonts, IslandView, Rect, Rgba, Weight, inside,
    island::{EDGE, FAINT, TEXT, baseline, fill, rrect, stroke},
};
use island_core::{
    control::{ControlHit, ControlState, Device, DeviceKind, Link, Network, Profile, Radio, Section, Slider},
    i18n::Lang,
};
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// The plate: solid, it sits over windows.
const PLATE: Rgba = Rgba(16, 16, 18, 255);
/// A tile, the section and the sliders' card.
const TILE: Rgba = Rgba(40, 40, 44, 255);
/// A tile or a row under the pointer.
const HOT: Rgba = Rgba(54, 54, 60, 255);
/// Secondary text: a tile's state, a section's heading, a slider's value.
const SUB: Rgba = Rgba(200, 200, 206, 255);
/// What cannot be used (no daemon, blocked): dimmer, still 7:1 on its tile.
const DISABLED: Rgba = Rgba(184, 184, 190, 255);
/// A switch that is off, and a list row's icon.
const SWITCH_OFF: Rgba = Rgba(72, 72, 78, 255);
/// A switch that cannot be used.
const SWITCH_DEAD: Rgba = Rgba(54, 54, 58, 255);
const BLUE: Rgba = Rgba(10, 132, 255, 255);
/// Do not disturb (the iOS focus indigo), and a lighter one for the mark on black.
const INDIGO: Rgba = Rgba(94, 92, 230, 255);
const INDIGO_LIGHT: Rgba = Rgba(150, 146, 255, 255);
const YELLOW: Rgba = Rgba(255, 204, 0, 255);
const RED: Rgba = Rgba(255, 69, 58, 255);
/// A glyph on a light switch (the power saver's yellow).
const INK: Rgba = Rgba(28, 28, 30, 255);
/// A slider's track and its filled part.
const TRACK: Rgba = Rgba(70, 70, 76, 255);
const FILLED: Rgba = Rgba(232, 232, 237, 255);
/// The bar glyph's backing while the panel is open.
const LIT: Rgba = Rgba(255, 255, 255, 46);

/// Every text colour on the plate it is drawn on (R14: each pair is at least 7:1).
#[cfg(test)]
pub(crate) const PAIRS: &[(Rgba, Rgba)] = &[(TEXT, TILE), (TEXT, HOT), (SUB, TILE), (SUB, HOT), (DISABLED, TILE)];

// The layout at 100 %.
const W: f32 = 320.0;
const PAD: f32 = 12.0;
const GAP: f32 = 10.0;
const RADIUS: f32 = 22.0;
const TILE_R: f32 = 16.0;
const TILE_H: f32 = 58.0;
const SWITCH: f32 = 34.0;
const TITLE_PX: f32 = 13.0;
const SUB_PX: f32 = 11.5;
const ROW_H: f32 = 34.0;
const HEAD_H: f32 = 26.0;
const ROW_ICON: f32 = 26.0;
const ROW_PX: f32 = 13.0;
/// At most this many networks or devices.
const MAX_ROWS: usize = 8;
const SLIDER_LABEL: f32 = 16.0;
const SLIDER_H: f32 = 22.0;
const SLIDER_ICON: f32 = 22.0;
const SLIDERS_H: f32 = 12.0 + SLIDER_LABEL + 6.0 + SLIDER_H + 12.0 + SLIDER_LABEL + 6.0 + SLIDER_H + 12.0;
const LOCK_H: f32 = 44.0;

/// How the panel is laid out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlLayout {
    pub scale: f32,
    pub lang: Lang,
}

/// Where things landed in a panel frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlDrawn {
    /// What can be clicked, in physical px; they do not overlap.
    pub hits: Vec<(Rect, ControlHit)>,
    /// The sliders' tracks (the knob's centre runs from one end's half-height to the other's).
    pub tracks: Vec<(Slider, Rect)>,
}

impl ControlDrawn {
    /// What a click at (x, y) hits.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<&ControlHit> {
        self.hits.iter().find(|(r, _)| inside(*r, x, y)).map(|h| &h.1)
    }

    /// The value (0..=100) of slider `s` with the pointer at `x`, clamped to its ends.
    #[must_use]
    pub fn value_at(&self, s: Slider, x: f32) -> Option<u8> {
        let (_, (tx, _, tw, th)) = self.tracks.iter().find(|t| t.0 == s)?;
        let run = (tw - th).max(1.0);
        Some((((x - tx - th / 2.0) / run).clamp(0.0, 1.0) * 100.0).round() as u8)
    }
}

/// `v` logical px at scale `s`, on whole physical pixels.
fn px(v: f32, s: f32) -> f32 {
    (v * s).round()
}

/// The labels.
#[derive(Clone, Copy)]
enum L {
    Wifi,
    Bluetooth,
    Dnd,
    Power,
    On,
    Off,
    Unavailable,
    Blocked,
    NotConnected,
    Connected,
    Connecting,
    Disconnecting,
    Failed,
    Known,
    Other,
    Searching,
    WifiOff,
    NetworkSettings,
    Devices,
    NoDevices,
    BtOff,
    Pair,
    Display,
    Sound,
    Muted,
    Lock,
    Saver,
    Balanced,
    Performance,
}

fn tr(lang: Lang, l: L) -> &'static str {
    let ko = lang == Lang::Ko;
    match l {
        L::Wifi => "Wi-Fi",
        L::Bluetooth if ko => "블루투스",
        L::Bluetooth => "Bluetooth",
        L::Dnd if ko => "방해 금지",
        L::Dnd => "Do Not Disturb",
        L::Power if ko => "전원 모드",
        L::Power => "Power Mode",
        L::On if ko => "켬",
        L::On => "On",
        L::Off if ko => "끔",
        L::Off => "Off",
        L::Unavailable if ko => "사용할 수 없음",
        L::Unavailable => "Unavailable",
        L::Blocked if ko => "차단됨",
        L::Blocked => "Blocked",
        L::NotConnected if ko => "연결 안 됨",
        L::NotConnected => "Not Connected",
        L::Connected if ko => "연결됨",
        L::Connected => "Connected",
        L::Connecting if ko => "연결 중…",
        L::Connecting => "Connecting…",
        L::Disconnecting if ko => "연결 해제 중…",
        L::Disconnecting => "Disconnecting…",
        L::Failed if ko => "연결 실패",
        L::Failed => "Couldn’t Connect",
        L::Known if ko => "알려진 네트워크",
        L::Known => "Known Networks",
        L::Other if ko => "다른 네트워크",
        L::Other => "Other Networks",
        L::Searching if ko => "검색 중…",
        L::Searching => "Searching…",
        L::WifiOff if ko => "Wi-Fi가 꺼져 있음",
        L::WifiOff => "Wi-Fi is off",
        L::NetworkSettings if ko => "네트워크 설정…",
        L::NetworkSettings => "Network Settings…",
        L::Devices if ko => "기기",
        L::Devices => "Devices",
        L::NoDevices if ko => "페어링된 기기 없음",
        L::NoDevices => "No paired devices",
        L::BtOff if ko => "블루투스가 꺼져 있음",
        L::BtOff => "Bluetooth is off",
        L::Pair if ko => "새 기기 페어링…",
        L::Pair => "Pair New Device…",
        L::Display if ko => "디스플레이",
        L::Display => "Display",
        L::Sound if ko => "사운드",
        L::Sound => "Sound",
        L::Muted if ko => "음소거",
        L::Muted => "Muted",
        L::Lock if ko => "화면 잠금",
        L::Lock => "Lock Screen",
        L::Saver if ko => "저전력",
        L::Saver => "Power Saver",
        L::Balanced if ko => "균형",
        L::Balanced => "Balanced",
        L::Performance if ko => "성능",
        L::Performance => "Performance",
    }
}

fn profile_label(p: Profile) -> L {
    match p {
        Profile::PowerSaver => L::Saver,
        Profile::Balanced => L::Balanced,
        Profile::Performance => L::Performance,
    }
}

/// One row of the open section.
enum Row<'a> {
    Head(L),
    Network(&'a Network),
    Device(&'a Device),
    Profile(Profile),
    /// A line of text in place of a list.
    Note(L),
    /// The settings row at the end.
    More(Section, L),
}

impl Row<'_> {
    fn h(&self, s: f32) -> f32 {
        px(if matches!(self, Row::Head(_)) { HEAD_H } else { ROW_H }, s)
    }
}

/// The rows of `st`'s open section (none while no section is open).
fn rows(st: &ControlState) -> Vec<Row<'_>> {
    let mut out = Vec::new();
    match st.section {
        None => {}
        Some(Section::Wifi) => match st.wifi.radio {
            Radio::Unknown => out.push(Row::Note(L::Searching)),
            Radio::Unavailable => out.push(Row::Note(L::Unavailable)),
            Radio::Blocked => out.push(Row::Note(L::Blocked)),
            Radio::Off => out.push(Row::Note(L::WifiOff)),
            Radio::On => {
                let nets: Vec<&Network> = st.wifi.networks.iter().take(MAX_ROWS).collect();
                let known: Vec<&Network> = nets.iter().copied().filter(|n| n.saved.is_some() || n.link != Link::Off).collect();
                let other: Vec<&Network> = nets.iter().copied().filter(|n| n.saved.is_none() && n.link == Link::Off).collect();
                if nets.is_empty() {
                    out.push(Row::Note(L::Searching));
                }
                if !known.is_empty() {
                    out.push(Row::Head(L::Known));
                    out.extend(known.into_iter().map(Row::Network));
                }
                if !other.is_empty() {
                    out.push(Row::Head(L::Other));
                    out.extend(other.into_iter().map(Row::Network));
                }
            }
        },
        Some(Section::Bluetooth) => {
            out.push(Row::Head(L::Devices));
            match st.bt.radio {
                Radio::Unknown => out.push(Row::Note(L::Searching)),
                Radio::Unavailable => out.push(Row::Note(L::Unavailable)),
                Radio::Blocked => out.push(Row::Note(L::Blocked)),
                Radio::Off => out.push(Row::Note(L::BtOff)),
                Radio::On if st.bt.devices.is_empty() => out.push(Row::Note(L::NoDevices)),
                Radio::On => out.extend(st.bt.devices.iter().take(MAX_ROWS).map(Row::Device)),
            }
        }
        Some(Section::Power) => {
            out.push(Row::Head(L::Power));
            match &st.profiles {
                None => out.push(Row::Note(L::Searching)),
                Some(p) if p.is_empty() => out.push(Row::Note(L::Unavailable)),
                Some(p) => out.extend(p.iter().map(|p| Row::Profile(*p))),
            }
        }
    }
    match st.section {
        Some(Section::Wifi) if st.wifi.radio != Radio::Unavailable => out.push(Row::More(Section::Wifi, L::NetworkSettings)),
        Some(Section::Bluetooth) if st.bt.radio != Radio::Unavailable => out.push(Row::More(Section::Bluetooth, L::Pair)),
        _ => {}
    }
    out
}

/// The open section's card height (0 without one): its rows and a little room above and below.
fn section_h(rows: &[Row], s: f32) -> f32 {
    if rows.is_empty() {
        return 0.0;
    }
    rows.iter().map(|r| r.h(s)).sum::<f32>() + 2.0 * px(6.0, s)
}

/// The panel's buffer size in physical px for `state`.
#[must_use]
pub fn control_size(fonts: &Fonts, state: &ControlState, layout: &ControlLayout) -> (u32, u32) {
    let _ = fonts; // every row has a fixed height; text is clipped to the width
    let s = layout.scale.max(0.1);
    let sec = section_h(&rows(state), s);
    let h = 2.0 * px(PAD, s)
        + 2.0 * px(TILE_H, s)
        + px(GAP, s)
        + px(SLIDERS_H, s)
        + px(LOCK_H, s)
        + 2.0 * px(GAP, s)
        + if sec > 0.0 { sec + px(GAP, s) } else { 0.0 };
    (px(W, s) as u32, h as u32)
}

/// Draws the panel into `pm` (cleared first; sized by [`control_size`]).
pub fn draw_control(pm: &mut Pixmap, fonts: &mut Fonts, state: &ControlState, layout: &ControlLayout) -> ControlDrawn {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let s = layout.scale.max(0.1);
    let lang = layout.lang;
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let sw = s.round().max(1.0);
    if let Some(p) = rrect(0.0, 0.0, w, h, px(RADIUS, s)) {
        fill(pm, &p, PLATE);
    }
    if let Some(p) = rrect(sw / 2.0, sw / 2.0, w - sw, h - sw, px(RADIUS, s) - sw / 2.0) {
        stroke(pm, &p, EDGE, sw);
    }
    let mut d = ControlDrawn::default();
    let (pad, gap) = (px(PAD, s), px(GAP, s));
    let inner = w - 2.0 * pad;
    let tw = ((inner - gap) / 2.0).floor();
    let th = px(TILE_H, s);
    let x2 = w - pad - tw;
    let mut y = pad;
    let mut cx = Cx { fonts, st: state, s, lang, d: &mut d };
    cx.wifi_tile(pm, (pad, y, tw, th));
    cx.bt_tile(pm, (x2, y, tw, th));
    y += th + gap;
    cx.dnd_tile(pm, (pad, y, tw, th));
    cx.power_tile(pm, (x2, y, tw, th));
    y += th + gap;
    let rows = rows(state);
    let sec = section_h(&rows, s);
    if sec > 0.0 {
        cx.section(pm, &rows, (pad, y, inner, sec));
        y += sec + gap;
    }
    let sh = px(SLIDERS_H, s);
    cx.sliders(pm, (pad, y, inner, sh));
    y += sh + gap;
    cx.lock(pm, (pad, y, inner, px(LOCK_H, s)));
    d
}

/// What drawing the panel needs at hand.
struct Cx<'a> {
    fonts: &'a mut Fonts,
    st: &'a ControlState,
    s: f32,
    lang: Lang,
    d: &'a mut ControlDrawn,
}

/// A round switch's look: its fill and its glyph's colour.
#[derive(Clone, Copy)]
struct Look {
    bg: Rgba,
    fg: Rgba,
}

const LOOK_OFF: Look = Look { bg: SWITCH_OFF, fg: TEXT };
const LOOK_DEAD: Look = Look { bg: SWITCH_DEAD, fg: Rgba(255, 255, 255, 110) };

fn radio_look(r: Radio, on: Rgba) -> Look {
    match r {
        Radio::On => Look { bg: on, fg: TEXT },
        Radio::Off => LOOK_OFF,
        Radio::Unknown | Radio::Unavailable | Radio::Blocked => LOOK_DEAD,
    }
}

fn profile_look(p: Option<Profile>) -> Look {
    match p {
        Some(Profile::PowerSaver) => Look { bg: YELLOW, fg: INK },
        Some(Profile::Performance) => Look { bg: RED, fg: TEXT },
        Some(Profile::Balanced) => LOOK_OFF,
        None => LOOK_DEAD,
    }
}

/// A glyph drawn centred on (cx, cy) at scale `s` in a colour.
type Glyph<'g> = &'g dyn Fn(&mut Pixmap, f32, f32, f32, Rgba);

impl Cx<'_> {
    fn hot(&self, hit: &ControlHit) -> bool {
        self.st.hover.as_ref() == Some(hit)
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, pm: &mut Pixmap, t: &str, x: f32, cy: f32, size: f32, wt: Weight, c: Rgba, room: f32) -> f32 {
        let tpx = size * self.s;
        if room <= tpx {
            return x;
        }
        let t = self.fonts.fit(t, tpx, wt, room);
        self.fonts.draw(pm, &t, x.round(), baseline(cy, tpx), tpx, wt, c)
    }

    /// A tile: its plate (lit while hovered), the round switch with `glyph`, the title and the state. `switch`:
    /// the switch's own hit (else the tile's `body` hit takes it all).
    #[allow(clippy::too_many_arguments)]
    fn tile(
        &mut self,
        pm: &mut Pixmap,
        r: Rect,
        glyph: Glyph,
        look: Look,
        title: &str,
        sub: &str,
        live: bool,
        switch: Option<ControlHit>,
        body: Option<ControlHit>,
    ) {
        let s = self.s;
        let (x, y, w, h) = r;
        let cy = y + h / 2.0;
        let d = px(SWITCH, s);
        let sx = x + px(12.0, s);
        let split = sx + d + px(6.0, s);
        let switch_hot = switch.as_ref().is_some_and(|h| self.hot(h));
        let body_hot = body.as_ref().is_some_and(|h| self.hot(h));
        if let Some(p) = rrect(x, y, w, h, px(TILE_R, s)) {
            fill(pm, &p, if body_hot { HOT } else { TILE });
        }
        if let Some(p) = PathBuilder::from_circle(sx + d / 2.0, cy, d / 2.0) {
            fill(pm, &p, if switch_hot { lighten(look.bg) } else { look.bg });
        }
        glyph(pm, sx + d / 2.0, cy, s, look.fg);
        let tx = split + px(4.0, s);
        let room = x + w - px(10.0, s) - tx;
        let (tc, sc) = if live { (TEXT, SUB) } else { (DISABLED, DISABLED) };
        self.text(pm, title, tx, cy - px(8.0, s), TITLE_PX, Weight::Bold, tc, room);
        self.text(pm, sub, tx, cy + px(9.0, s), SUB_PX, Weight::Regular, sc, room);
        match (switch, body) {
            (Some(sw), Some(b)) => {
                self.d.hits.push(((x, y, split - x, h), sw));
                self.d.hits.push(((split, y, x + w - split, h), b));
            }
            (Some(hit), None) | (None, Some(hit)) => self.d.hits.push((r, hit)),
            (None, None) => {}
        }
    }

    fn wifi_tile(&mut self, pm: &mut Pixmap, r: Rect) {
        let (st, lang) = (self.st, self.lang);
        let w = &st.wifi;
        let sub = match w.radio {
            Radio::Unknown => "…",
            Radio::Unavailable => tr(lang, L::Unavailable),
            Radio::Blocked => tr(lang, L::Blocked),
            Radio::Off => tr(lang, L::Off),
            Radio::On => match w.current() {
                Some(n) if n.link == Link::Connecting => tr(lang, L::Connecting),
                Some(n) => n.ssid.as_str(),
                None => tr(lang, L::NotConnected),
            },
        };
        let bars = w.current().filter(|n| n.link == Link::Connected).map_or(3, Network::bars);
        let blocked = w.radio == Radio::Blocked;
        let glyph = move |pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba| {
            wifi_glyph(pm, cx, cy + 1.0 * s, 0.95 * s, bars, c, Rgba(c.0, c.1, c.2, c.3 / 3));
            if blocked {
                slash(pm, cx, cy, s, c);
            }
        };
        let switch = w.radio.switchable().then_some(ControlHit::Switch(Section::Wifi));
        let body = (w.radio != Radio::Unavailable).then_some(ControlHit::Expand(Section::Wifi));
        self.tile(pm, r, &glyph, radio_look(w.radio, BLUE), tr(lang, L::Wifi), sub, w.radio != Radio::Unavailable, switch, body);
    }

    fn bt_tile(&mut self, pm: &mut Pixmap, r: Rect) {
        let (st, lang) = (self.st, self.lang);
        let b = &st.bt;
        let connected = b.devices.iter().find(|d| d.link == Link::Connected);
        let sub = match b.radio {
            Radio::Unknown => "…",
            Radio::Unavailable => tr(lang, L::Unavailable),
            Radio::Blocked => tr(lang, L::Blocked),
            Radio::Off => tr(lang, L::Off),
            Radio::On => connected.map_or(tr(lang, L::On), |d| d.name.as_str()),
        };
        let blocked = b.radio == Radio::Blocked;
        let glyph = move |pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba| {
            bt_glyph(pm, cx, cy, s, c);
            if blocked {
                slash(pm, cx, cy, s, c);
            }
        };
        // blocked: the switch lifts the block (rfkill) and powers the adapter on
        let switch = matches!(b.radio, Radio::On | Radio::Off | Radio::Blocked).then_some(ControlHit::Switch(Section::Bluetooth));
        let body = (b.radio != Radio::Unavailable).then_some(ControlHit::Expand(Section::Bluetooth));
        self.tile(pm, r, &glyph, radio_look(b.radio, BLUE), tr(lang, L::Bluetooth), sub, b.radio != Radio::Unavailable, switch, body);
    }

    fn dnd_tile(&mut self, pm: &mut Pixmap, r: Rect) {
        let (on, lang) = (self.st.dnd, self.lang);
        let look = if on { Look { bg: INDIGO, fg: TEXT } } else { LOOK_OFF };
        let glyph = |pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba| moon(pm, cx, cy, 7.0 * s, c);
        let sub = tr(lang, if on { L::On } else { L::Off });
        self.tile(pm, r, &glyph, look, tr(lang, L::Dnd), sub, true, None, Some(ControlHit::Dnd));
    }

    fn power_tile(&mut self, pm: &mut Pixmap, r: Rect) {
        let (st, lang) = (self.st, self.lang);
        let p = st.profile;
        let live = st.profiles.as_ref().is_none_or(|p| !p.is_empty());
        let sub = match (&st.profiles, p) {
            (None, _) => "…",
            (Some(list), _) if list.is_empty() => tr(lang, L::Unavailable),
            (Some(_), Some(p)) => tr(lang, profile_label(p)),
            (Some(_), None) => "…",
        };
        let glyph = move |pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba| gauge(pm, cx, cy, s, p.unwrap_or(Profile::Balanced), c);
        let look = if live { profile_look(p) } else { LOOK_DEAD };
        let body = (!st.profile_list().is_empty()).then_some(ControlHit::Expand(Section::Power));
        self.tile(pm, r, &glyph, look, tr(lang, L::Power), sub, live, None, body);
    }

    /// The open section's card and rows.
    fn section(&mut self, pm: &mut Pixmap, rows: &[Row], (x, y, w, h): Rect) {
        let s = self.s;
        let lang = self.lang;
        if let Some(p) = rrect(x, y, w, h, px(TILE_R, s)) {
            fill(pm, &p, TILE);
        }
        let inset = px(6.0, s);
        let mut ry = y + inset;
        let (rx, rw) = (x + inset, w - 2.0 * inset);
        let icon = px(ROW_ICON, s);
        let ix = rx + px(6.0, s);
        let tx = ix + icon + px(10.0, s);
        let right = rx + rw - px(10.0, s);
        for row in rows {
            let rh = row.h(s);
            let cy = ry + rh / 2.0;
            let r = (rx, ry, rw, rh);
            match row {
                Row::Head(l) => {
                    self.text(pm, tr(lang, *l), ix, cy + px(2.0, s), SUB_PX, Weight::Bold, SUB, rw);
                }
                Row::Note(l) => {
                    self.text(pm, tr(lang, *l), ix, cy, ROW_PX, Weight::Regular, DISABLED, rw);
                }
                Row::More(sec, l) => {
                    let hit = ControlHit::More(*sec);
                    self.row_plate(pm, r, &hit);
                    // a hairline between the list and it
                    if let Some(line) = tiny_skia::Rect::from_xywh(ix, ry, rw - 2.0 * px(6.0, s), s.round().max(1.0) * 0.5) {
                        let mut paint = Paint::default();
                        paint.set_color(FAINT.skia());
                        pm.fill_rect(line, &paint, Transform::identity(), None);
                    }
                    self.text(pm, tr(lang, *l), ix, cy, ROW_PX, Weight::Regular, SUB, rw - px(12.0, s));
                    self.d.hits.push((r, hit));
                }
                Row::Network(n) => {
                    let hit = ControlHit::Network(n.ssid.clone());
                    self.row_plate(pm, r, &hit);
                    let on = n.link == Link::Connected;
                    let look = if on { Look { bg: BLUE, fg: TEXT } } else { LOOK_OFF };
                    if let Some(p) = PathBuilder::from_circle(ix + icon / 2.0, cy, icon / 2.0) {
                        fill(pm, &p, look.bg);
                    }
                    let faint = Rgba(255, 255, 255, 56);
                    wifi_glyph(pm, ix + icon / 2.0, cy + 1.0 * s, 0.72 * s, n.bars(), look.fg, faint);
                    let mut end = right;
                    if n.security.locked() {
                        lock_glyph(pm, end - px(5.0, s), cy, 0.8 * s, SUB);
                        end -= px(18.0, s);
                    }
                    let state = match n.link {
                        Link::Connecting => Some(tr(lang, L::Connecting)),
                        Link::Disconnecting => Some(tr(lang, L::Disconnecting)),
                        Link::Failed => Some(tr(lang, L::Failed)),
                        Link::Off | Link::Connected => None,
                    };
                    end = self.right_text(pm, state, end, cy, tx);
                    self.text(pm, &n.ssid, tx, cy, ROW_PX, Weight::Regular, TEXT, end - px(8.0, s) - tx);
                    self.d.hits.push((r, hit));
                }
                Row::Device(dev) => {
                    let hit = ControlHit::Device(dev.path.clone());
                    self.row_plate(pm, r, &hit);
                    let on = dev.link == Link::Connected;
                    let look = if on { Look { bg: BLUE, fg: TEXT } } else { LOOK_OFF };
                    if let Some(p) = PathBuilder::from_circle(ix + icon / 2.0, cy, icon / 2.0) {
                        fill(pm, &p, look.bg);
                    }
                    device_glyph(pm, dev.kind, ix + icon / 2.0, cy, 0.85 * s, look.fg);
                    let state = match dev.link {
                        Link::Connected => Some(tr(lang, L::Connected)),
                        Link::Connecting => Some(tr(lang, L::Connecting)),
                        Link::Disconnecting => Some(tr(lang, L::Disconnecting)),
                        Link::Failed => Some(tr(lang, L::Failed)),
                        Link::Off => None,
                    };
                    let end = self.right_text(pm, state, right, cy, tx);
                    self.text(pm, &dev.name, tx, cy, ROW_PX, Weight::Regular, TEXT, end - px(8.0, s) - tx);
                    self.d.hits.push((r, hit));
                }
                Row::Profile(p) => {
                    let hit = ControlHit::Profile(*p);
                    self.row_plate(pm, r, &hit);
                    let look = profile_look(Some(*p));
                    if let Some(c) = PathBuilder::from_circle(ix + icon / 2.0, cy, icon / 2.0) {
                        fill(pm, &c, look.bg);
                    }
                    gauge(pm, ix + icon / 2.0, cy, 0.78 * s, *p, look.fg);
                    if self.st.profile == Some(*p) {
                        check(pm, right - px(6.0, s), cy, s, BLUE);
                    }
                    self.text(pm, tr(lang, profile_label(*p)), tx, cy, ROW_PX, Weight::Regular, TEXT, right - px(24.0, s) - tx);
                    self.d.hits.push((r, hit));
                }
            }
            ry += rh;
        }
    }

    /// A list row's plate while hovered.
    fn row_plate(&self, pm: &mut Pixmap, (x, y, w, h): Rect, hit: &ControlHit) {
        if self.hot(hit)
            && let Some(p) = rrect(x, y, w, h, px(9.0, self.s))
        {
            fill(pm, &p, HOT);
        }
    }

    /// A row's state text right-aligned at `end` (no further left than `min`); returns where it starts.
    fn right_text(&mut self, pm: &mut Pixmap, t: Option<&str>, end: f32, cy: f32, min: f32) -> f32 {
        let Some(t) = t else { return end };
        let tpx = SUB_PX * self.s;
        let room = (end - min) / 2.0;
        let t = self.fonts.fit(t, tpx, Weight::Regular, room);
        let tw = self.fonts.measure(&t, tpx, Weight::Regular);
        let x = (end - tw).round();
        self.fonts.draw(pm, &t, x, baseline(cy, tpx), tpx, Weight::Regular, SUB);
        x
    }

    /// The brightness and volume sliders on one card.
    fn sliders(&mut self, pm: &mut Pixmap, (x, y, w, _h): Rect) {
        let s = self.s;
        let lang = self.lang;
        if let Some(p) = rrect(x, y, w, px(SLIDERS_H, s), px(TILE_R, s)) {
            fill(pm, &p, TILE);
        }
        let ix = x + px(14.0, s);
        let mut ry = y + px(12.0, s);
        let volume = self.st.volume;
        for slider in [Slider::Brightness, Slider::Volume] {
            let value = self.st.slider_value(slider);
            let label = tr(lang, if slider == Slider::Brightness { L::Display } else { L::Sound });
            let muted = slider == Slider::Volume && volume.is_some_and(|v| v.muted);
            let lcy = ry + px(SLIDER_LABEL, s) / 2.0;
            let live = value.is_some();
            let value_text = match value {
                Some(_) if muted => tr(lang, L::Muted).to_string(),
                Some(v) => format!("{v}%"),
                None => tr(lang, L::Unavailable).to_string(),
            };
            let right = x + w - px(14.0, s);
            let vx = self.right_text_in(pm, &value_text, right, lcy, if live { SUB } else { DISABLED });
            self.text(pm, label, ix, lcy, SUB_PX, Weight::Bold, if live { TEXT } else { DISABLED }, vx - px(8.0, s) - ix);
            ry += px(SLIDER_LABEL + 6.0, s);
            let th = px(SLIDER_H, s);
            let cy = ry + th / 2.0;
            let icon_w = px(SLIDER_ICON, s);
            let icon_c = if live { TEXT } else { Rgba(255, 255, 255, 110) };
            if slider == Slider::Volume {
                let hit = ControlHit::Mute;
                if live
                    && self.hot(&hit)
                    && let Some(p) = rrect(ix - px(4.0, s), ry - px(3.0, s), icon_w + px(8.0, s), th + px(6.0, s), px(8.0, s))
                {
                    fill(pm, &p, HOT);
                }
                speaker(pm, ix + px(2.0, s), cy, 0.95 * s, value.unwrap_or(0), muted, icon_c);
                if live {
                    self.d.hits.push(((ix - px(4.0, s), ry - px(5.0, s), icon_w + px(8.0, s), th + px(10.0, s)), hit));
                }
            } else {
                sun(pm, ix + icon_w / 2.0, cy, s, icon_c);
            }
            let tx = ix + icon_w + px(10.0, s);
            let tw = right - tx;
            let track = (tx, ry, tw, th);
            if let Some(p) = rrect(tx, ry, tw, th, th / 2.0) {
                fill(pm, &p, TRACK);
            }
            if let Some(v) = value {
                let frac = f32::from(if muted { 0 } else { v }) / 100.0;
                let kx = tx + th / 2.0 + frac * (tw - th);
                if let Some(p) = rrect(tx, ry, kx - tx + th / 2.0, th, th / 2.0) {
                    fill(pm, &p, if muted { Rgba(150, 150, 156, 255) } else { FILLED });
                }
                // the knob: white, set off from the fill by a soft ring
                if let Some(p) = PathBuilder::from_circle(kx, cy, th / 2.0 + 0.5 * s) {
                    fill(pm, &p, Rgba(0, 0, 0, 70));
                }
                if let Some(p) = PathBuilder::from_circle(kx, cy, th / 2.0 - 0.5 * s) {
                    fill(pm, &p, TEXT);
                }
                self.d.tracks.push((slider, track));
                self.d.hits.push(((tx, ry - px(5.0, s), tw, th + px(10.0, s)), ControlHit::Slider(slider)));
            }
            ry += th + px(12.0, s);
        }
    }

    /// `t` right-aligned at `end`; returns where it starts.
    fn right_text_in(&mut self, pm: &mut Pixmap, t: &str, end: f32, cy: f32, c: Rgba) -> f32 {
        let tpx = SUB_PX * self.s;
        let tw = self.fonts.measure(t, tpx, Weight::Regular);
        let x = (end - tw).round();
        self.fonts.draw(pm, t, x, baseline(cy, tpx), tpx, Weight::Regular, c);
        x
    }

    /// The lock button: a wide tile with the padlock and its label centred.
    fn lock(&mut self, pm: &mut Pixmap, r: Rect) {
        let s = self.s;
        let (x, y, w, h) = r;
        let hit = ControlHit::Lock;
        if let Some(p) = rrect(x, y, w, h, px(TILE_R, s)) {
            fill(pm, &p, if self.hot(&hit) { HOT } else { TILE });
        }
        let label = tr(self.lang, L::Lock);
        let tpx = TITLE_PX * s;
        let lw = self.fonts.measure(label, tpx, Weight::Bold);
        let gw = px(14.0, s);
        let total = gw + px(8.0, s) + lw;
        let gx = (x + (w - total) / 2.0).round();
        let cy = y + h / 2.0;
        lock_glyph(pm, gx + gw / 2.0, cy, 1.05 * s, TEXT);
        self.fonts.draw(pm, label, gx + gw + px(8.0, s), baseline(cy, tpx), tpx, Weight::Bold, TEXT);
        self.d.hits.push((r, hit));
    }
}

/// A switch's fill under the pointer: a little lighter.
fn lighten(c: Rgba) -> Rgba {
    let l = |v: u8| (u16::from(v) + (255 - u16::from(v)) / 7) as u8;
    Rgba(l(c.0), l(c.1), l(c.2), c.3)
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c.skia());
    p.anti_alias = true;
    p
}

fn line(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() }
}

fn stroke_path(pm: &mut Pixmap, b: PathBuilder, c: Rgba, width: f32) {
    if let Some(p) = b.finish() {
        pm.stroke_path(&p, &paint(c), &line(width), Transform::identity(), None);
    }
}

/// An arc of a circle around (cx, cy) from angle `a0` to `a1` (radians, y down; either way round), in cubic
/// quarters at most; `start` moves to its first point, else it goes on from the pen.
fn arc(b: &mut PathBuilder, (cx, cy, r): (f32, f32, f32), a0: f32, a1: f32, start: bool) {
    let parts = ((a1 - a0).abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = (a1 - a0) / parts as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |t: f32| (cx + r * t.cos(), cy + r * t.sin());
    let (x0, y0) = at(a0);
    if start {
        b.move_to(x0, y0);
    } else {
        b.line_to(x0, y0);
    }
    for i in 0..parts {
        let (t0, t1) = (a0 + step * i as f32, a0 + step * (i + 1) as f32);
        let ((x0, y0), (x1, y1)) = (at(t0), at(t1));
        b.cubic_to(x0 - k * r * t0.sin(), y0 + k * r * t0.cos(), x1 + k * r * t1.sin(), y1 - k * r * t1.cos(), x1, y1);
    }
}

/// Wi-Fi: a dot and three arcs, the first `bars` arcs in `c`, the rest in `dim`.
fn wifi_glyph(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, bars: u8, c: Rgba, dim: Rgba) {
    let by = cy + 4.5 * s;
    let (a0, a1) = (-135f32.to_radians(), -45f32.to_radians());
    if let Some(p) = PathBuilder::from_circle(cx, by - 0.4 * s, 1.7 * s) {
        fill(pm, &p, c);
    }
    for (i, r) in [4.6f32, 8.2, 11.8].into_iter().enumerate() {
        let mut b = PathBuilder::new();
        arc(&mut b, (cx, by, r * s), a0, a1, true);
        stroke_path(pm, b, if (i as u8) < bars { c } else { dim }, 1.9 * s);
    }
}

/// The Bluetooth rune.
fn bt_glyph(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba) {
    let (u, v) = (4.2 * s, 8.0 * s);
    let mut b = PathBuilder::new();
    b.move_to(cx - u, cy - v / 2.0);
    b.line_to(cx + u, cy + v / 2.0);
    b.line_to(cx, cy + v);
    b.line_to(cx, cy - v);
    b.line_to(cx + u, cy - v / 2.0);
    b.line_to(cx - u, cy + v / 2.0);
    stroke_path(pm, b, c, 1.7 * s);
}

/// A diagonal stroke over a glyph (blocked).
fn slash(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba) {
    let r = 9.0 * s;
    let mut b = PathBuilder::new();
    b.move_to(cx - r * 0.8, cy - r * 0.8);
    b.line_to(cx + r * 0.8, cy + r * 0.8);
    stroke_path(pm, b, c, 1.8 * s);
}

/// A crescent moon of radius `r`, lit on its lower left.
fn moon(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgba) {
    // the outer circle less a second one up and to the right: their intersections bound both arcs
    let (ox, oy, r2) = (cx + 0.52 * r, cy - 0.42 * r, 0.8 * r);
    let (dx, dy) = (ox - cx, oy - cy);
    let d = dx.hypot(dy);
    let along = (d * d + r * r - r2 * r2) / (2.0 * d);
    let beta = (along / r).clamp(-1.0, 1.0).acos();
    let alpha = dy.atan2(dx);
    let (p_from, p_to) = (alpha + beta, alpha + std::f32::consts::TAU - beta);
    let pt = |t: f32| (cx + r * t.cos(), cy + r * t.sin());
    let angle_on_inner = |(x, y): (f32, f32)| (y - oy).atan2(x - ox);
    let (i_from, mut i_to) = (angle_on_inner(pt(p_to)), angle_on_inner(pt(p_from)));
    // the inner arc runs back through the side facing the outer circle's centre
    let facing = alpha + std::f32::consts::PI;
    let norm = |a: f32| a.rem_euclid(std::f32::consts::TAU);
    let mid_ok = |from: f32, to: f32| {
        let mid = norm(from + (to - from) / 2.0);
        let off = (mid - norm(facing)).abs();
        off.min(std::f32::consts::TAU - off) < std::f32::consts::FRAC_PI_2
    };
    while i_to < i_from {
        i_to += std::f32::consts::TAU;
    }
    if !mid_ok(i_from, i_to) {
        i_to -= std::f32::consts::TAU;
    }
    let mut b = PathBuilder::new();
    arc(&mut b, (cx, cy, r), p_from, p_to, true);
    arc(&mut b, (ox, oy, r2), i_from, i_to, false);
    b.close();
    if let Some(p) = b.finish() {
        fill(pm, &p, c);
    }
}

/// A gauge whose needle points left (power saver), up (balanced) or right (performance).
fn gauge(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, p: Profile, c: Rgba) {
    let r = 7.5 * s;
    let cy = cy + 2.0 * s;
    let mut b = PathBuilder::new();
    arc(&mut b, (cx, cy, r), 150f32.to_radians(), 390f32.to_radians(), true);
    stroke_path(pm, b, c, 1.8 * s);
    let a = match p {
        Profile::PowerSaver => 215f32,
        Profile::Balanced => 270.0,
        Profile::Performance => 325.0,
    }
    .to_radians();
    let mut b = PathBuilder::new();
    b.move_to(cx, cy);
    b.line_to(cx + 5.2 * s * a.cos(), cy + 5.2 * s * a.sin());
    stroke_path(pm, b, c, 1.8 * s);
    if let Some(p) = PathBuilder::from_circle(cx, cy, 1.9 * s) {
        fill(pm, &p, c);
    }
}

/// A padlock.
fn lock_glyph(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba) {
    let (bw, bh) = (10.0 * s, 7.5 * s);
    let top = cy - 0.5 * s;
    if let Some(p) = rrect(cx - bw / 2.0, top, bw, bh, 1.8 * s) {
        fill(pm, &p, c);
    }
    let r = 3.1 * s;
    let mut b = PathBuilder::new();
    b.move_to(cx - r, top);
    b.line_to(cx - r, top - 2.4 * s);
    arc(&mut b, (cx, top - 2.4 * s, r), std::f32::consts::PI, std::f32::consts::TAU, false);
    b.line_to(cx + r, top);
    stroke_path(pm, b, c, 1.6 * s);
}

/// A checkmark.
fn check(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba) {
    let mut b = PathBuilder::new();
    b.move_to(cx - 5.0 * s, cy + 0.2 * s);
    b.line_to(cx - 1.6 * s, cy + 3.6 * s);
    b.line_to(cx + 5.0 * s, cy - 4.2 * s);
    stroke_path(pm, b, c, 2.0 * s);
}

/// The sun: a disc and eight rays.
fn sun(pm: &mut Pixmap, cx: f32, cy: f32, s: f32, c: Rgba) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, 3.4 * s) {
        fill(pm, &p, c);
    }
    let mut b = PathBuilder::new();
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        b.move_to(cx + 5.6 * s * a.cos(), cy + 5.6 * s * a.sin());
        b.line_to(cx + 7.6 * s * a.cos(), cy + 7.6 * s * a.sin());
    }
    stroke_path(pm, b, c, 1.6 * s);
}

/// The speaker from its left edge `x`: waves by the volume, a cross when muted.
fn speaker(pm: &mut Pixmap, x: f32, cy: f32, s: f32, pct: u8, muted: bool, c: Rgba) {
    let mut b = PathBuilder::new();
    b.move_to(x + 1.0 * s, cy - 2.8 * s);
    b.line_to(x + 4.0 * s, cy - 2.8 * s);
    b.line_to(x + 8.5 * s, cy - 6.5 * s);
    b.line_to(x + 8.5 * s, cy + 6.5 * s);
    b.line_to(x + 4.0 * s, cy + 2.8 * s);
    b.line_to(x + 1.0 * s, cy + 2.8 * s);
    b.close();
    if let Some(p) = b.finish() {
        fill(pm, &p, c);
    }
    if muted {
        let (mx, r) = (x + 14.0 * s, 3.0 * s);
        let mut b = PathBuilder::new();
        b.move_to(mx - r, cy - r);
        b.line_to(mx + r, cy + r);
        b.move_to(mx + r, cy - r);
        b.line_to(mx - r, cy + r);
        stroke_path(pm, b, c, 1.6 * s);
        return;
    }
    let waves = match pct {
        0 => 0,
        1..50 => 1,
        _ => 2,
    };
    for (i, r) in [4.5f32, 8.5].into_iter().enumerate() {
        let mut b = PathBuilder::new();
        arc(&mut b, (x + 8.5 * s, cy, r * s), -50f32.to_radians(), 50f32.to_radians(), true);
        stroke_path(pm, b, if i < waves { c } else { Rgba(c.0, c.1, c.2, c.3 / 3) }, 1.6 * s);
    }
}

/// A Bluetooth device's glyph by its kind.
fn device_glyph(pm: &mut Pixmap, kind: DeviceKind, cx: f32, cy: f32, s: f32, c: Rgba) {
    let w = 1.6 * s;
    match kind {
        DeviceKind::Headphones => {
            let r = 6.0 * s;
            let mut b = PathBuilder::new();
            arc(&mut b, (cx, cy + 1.0 * s, r), std::f32::consts::PI, std::f32::consts::TAU, true);
            stroke_path(pm, b, c, w);
            for x in [cx - r - 0.8 * s, cx + r - 2.4 * s] {
                if let Some(p) = rrect(x, cy + 0.5 * s, 3.2 * s, 6.0 * s, 1.2 * s) {
                    fill(pm, &p, c);
                }
            }
        }
        DeviceKind::Keyboard => {
            if let Some(p) = rrect(cx - 7.0 * s, cy - 4.5 * s, 14.0 * s, 9.0 * s, 1.8 * s) {
                stroke(pm, &p, c, w);
            }
            let mut b = PathBuilder::new();
            b.move_to(cx - 3.5 * s, cy + 1.8 * s);
            b.line_to(cx + 3.5 * s, cy + 1.8 * s);
            for i in 0..4 {
                let x = cx - 4.2 * s + i as f32 * 2.8 * s;
                b.move_to(x, cy - 1.4 * s);
                b.line_to(x + 0.1 * s, cy - 1.4 * s);
            }
            stroke_path(pm, b, c, w);
        }
        DeviceKind::Mouse => {
            if let Some(p) = rrect(cx - 4.0 * s, cy - 6.5 * s, 8.0 * s, 13.0 * s, 4.0 * s) {
                stroke(pm, &p, c, w);
            }
            let mut b = PathBuilder::new();
            b.move_to(cx, cy - 4.5 * s);
            b.line_to(cx, cy - 2.0 * s);
            stroke_path(pm, b, c, w);
        }
        DeviceKind::Phone => {
            if let Some(p) = rrect(cx - 4.0 * s, cy - 7.0 * s, 8.0 * s, 14.0 * s, 2.0 * s) {
                stroke(pm, &p, c, w);
            }
            let mut b = PathBuilder::new();
            b.move_to(cx - 1.2 * s, cy + 4.6 * s);
            b.line_to(cx + 1.2 * s, cy + 4.6 * s);
            stroke_path(pm, b, c, w);
        }
        DeviceKind::Computer => {
            if let Some(p) = rrect(cx - 7.0 * s, cy - 5.5 * s, 14.0 * s, 9.0 * s, 1.5 * s) {
                stroke(pm, &p, c, w);
            }
            let mut b = PathBuilder::new();
            b.move_to(cx - 4.0 * s, cy + 6.0 * s);
            b.line_to(cx + 4.0 * s, cy + 6.0 * s);
            stroke_path(pm, b, c, w);
        }
        DeviceKind::Other => bt_glyph(pm, cx, cy, 0.85 * s, c),
    }
}

/// The control-center glyph's content width on the bar in physical px at scale `s`; 0 leaves it out.
pub(crate) fn bar_glyph_width(s: f32) -> f32 {
    px(16.0, s)
}

/// Draws the control-center glyph with its left edge at `x`, centred on `cy`; `open`: the panel is open.
pub(crate) fn draw_bar_glyph(pm: &mut Pixmap, x: f32, cy: f32, s: f32, open: bool) {
    let w = px(16.0, s);
    if open && let Some(p) = rrect(x - px(5.0, s), (cy - px(11.0, s)).round(), w + px(10.0, s), px(22.0, s), px(6.0, s)) {
        fill(pm, &p, LIT);
    }
    // two switches: the upper one off (knob left), the lower one on (filled, knob right in the strip's colour)
    let (tw, th) = (w - 1.0 * s, 6.4 * s);
    let x = x + 0.5 * s;
    for (row, on) in [(-4.0f32, false), (4.0, true)] {
        let ty = cy + row * s - th / 2.0;
        let kcy = ty + th / 2.0;
        if on {
            if let Some(p) = rrect(x, ty, tw, th, th / 2.0) {
                fill(pm, &p, TEXT);
            }
            if let Some(p) = PathBuilder::from_circle(x + tw - th / 2.0, kcy, th / 2.0 - 1.3 * s) {
                fill(pm, &p, crate::bar::BAR);
            }
        } else {
            if let Some(p) = rrect(x + 0.6 * s, ty + 0.6 * s, tw - 1.2 * s, th - 1.2 * s, th / 2.0) {
                stroke(pm, &p, TEXT, 1.2 * s);
            }
            if let Some(p) = PathBuilder::from_circle(x + th / 2.0, kcy, th / 2.0 - 1.3 * s) {
                fill(pm, &p, TEXT);
            }
        }
    }
}

/// The do-not-disturb moon's content width on the bar (drawn only while it is on); 0 leaves it out.
pub(crate) fn bell_width(s: f32) -> f32 {
    px(13.0, s)
}

/// Draws the do-not-disturb moon with its left edge at `x`, centred on `cy`.
pub(crate) fn draw_bell(pm: &mut Pixmap, x: f32, cy: f32, s: f32) {
    moon(pm, x + px(13.0, s) / 2.0, cy, 6.0 * s, TEXT);
}

/// Marks do not disturb in the compact notch body `rect` at opacity `a` (only called while it is on): a small
/// indigo moon left of the status dot's place.
pub(crate) fn draw_dnd_mark(pm: &mut Pixmap, v: &IslandView, rect: Rect, a: f32) {
    let s = v.scale;
    let (x, y, w, h) = rect;
    let right = x + w - 12.0 * s;
    // the status dot (recording, attention) sits at the right edge; the moon goes left of it when it shows
    let dot = crate::Accent::of(v.state) != crate::Accent::Idle;
    let cx = if dot { right - 7.0 * s - 9.0 * s } else { right - 4.5 * s };
    moon(pm, cx, y + h / 2.0, 4.6 * s, INDIGO_LIGHT.with_alpha(a));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use island_core::{
        bar::Volume,
        control::{Bluetooth, RawAp, Wifi, networks},
    };

    fn layout(scale: f32, lang: Lang) -> ControlLayout {
        ControlLayout { scale, lang }
    }

    /// Wi-Fi on with its list open, Bluetooth off, do not disturb on, power saver.
    fn sample() -> ControlState {
        let ap =
            |path: &str, ssid: &str, strength: u8, rsn: u32| RawAp { path: path.into(), ssid: ssid.into(), strength, flags: u32::from(rsn != 0), wpa: 0, rsn };
        let aps = [
            ap("/1", "lab-5G", 82, 0x100),
            ap("/2", "eduroam", 70, 0x200),
            ap("/3", "Cafe Mondo Guest Network With A Long Name", 64, 0x100),
            ap("/4", "free-wifi", 40, 0),
            ap("/5", "home", 30, 0x100),
        ];
        let saved = [("lab-5G".to_string(), "/S/1".to_string()), ("home".to_string(), "/S/2".to_string())];
        ControlState {
            wifi: Wifi { radio: Radio::On, device: Some("/d".into()), networks: networks(&aps, &saved, Some(("/1", Link::Connected))) },
            bt: Bluetooth {
                radio: Radio::Off,
                adapter: None,
                devices: vec![Device { path: "/b/1".into(), name: "WH-1000XM5".into(), kind: DeviceKind::Headphones, link: Link::Off }],
            },
            profiles: Some(Profile::ALL.to_vec()),
            profile: Some(Profile::PowerSaver),
            dnd: true,
            brightness: Some(62),
            volume: Some(Volume { pct: 40, muted: false }),
            section: Some(Section::Wifi),
            hover: Some(ControlHit::Network("eduroam".into())),
            drag: None,
        }
    }

    fn draw(st: &ControlState, fonts: &mut Fonts, l: &ControlLayout) -> (Pixmap, ControlDrawn) {
        let (w, h) = control_size(fonts, st, l);
        let mut pm = Pixmap::new(w, h).unwrap();
        let d = draw_control(&mut pm, fonts, st, l);
        (pm, d)
    }

    fn assert_sane(d: &ControlDrawn, pm: &Pixmap) {
        for (i, (a, _)) in d.hits.iter().enumerate() {
            assert!(a.0 >= 0.0 && a.1 >= 0.0 && a.0 + a.2 <= pm.width() as f32 + 0.01 && a.1 + a.3 <= pm.height() as f32 + 0.01, "inside: {a:?}");
            for (b, hb) in &d.hits[i + 1..] {
                let apart = a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1;
                assert!(apart, "no overlap: {a:?} {:?} / {b:?} {hb:?}", d.hits[i].1);
            }
        }
    }

    #[test]
    fn the_size_follows_the_open_section() {
        let fonts = Fonts::new(&[], &[]);
        let mut st = sample();
        st.section = None;
        let (w, h0) = control_size(&fonts, &st, &layout(1.0, Lang::En));
        assert_eq!(w, 320);
        assert_eq!(h0 as f32, 2.0 * PAD + 2.0 * TILE_H + 3.0 * GAP + SLIDERS_H + LOCK_H);
        st.section = Some(Section::Wifi);
        let (_, h1) = control_size(&fonts, &st, &layout(1.0, Lang::En));
        // two headings, five networks and the settings row, with the card's room and a gap
        assert_eq!(h1 - h0, (2.0 * HEAD_H + 6.0 * ROW_H + 12.0 + GAP) as u32);
        st.section = Some(Section::Power);
        let (_, h2) = control_size(&fonts, &st, &layout(1.0, Lang::En));
        assert_eq!(h2 - h0, (HEAD_H + 3.0 * ROW_H + 12.0 + GAP) as u32);
        let (w, _) = control_size(&fonts, &st, &layout(1.25, Lang::En));
        assert_eq!(w, 400);
        // the list is capped
        st.section = Some(Section::Wifi);
        let many: Vec<RawAp> = (0..40).map(|i| RawAp { path: format!("/{i}"), ssid: format!("n{i}"), strength: 50, ..RawAp::default() }).collect();
        st.wifi.networks = networks(&many, &[], None);
        let (_, h3) = control_size(&fonts, &st, &layout(1.0, Lang::En));
        assert_eq!(h3 - h0, (HEAD_H + (MAX_ROWS as f32 + 1.0) * ROW_H + 12.0 + GAP) as u32);
    }

    #[test]
    fn hits_land_on_their_tiles_rows_and_sliders() {
        let mut fonts = Fonts::new(&[], &[]);
        let st = sample();
        let l = layout(1.25, Lang::En);
        let (pm, d) = draw(&st, &mut fonts, &l);
        assert_sane(&d, &pm);
        let s = 1.25;
        let (pad, th, gap) = (px(PAD, s), px(TILE_H, s), px(GAP, s));
        // the Wi-Fi tile: its switch on the left, its body on the right
        assert_eq!(d.at(pad + px(20.0, s), pad + th / 2.0), Some(&ControlHit::Switch(Section::Wifi)));
        assert_eq!(d.at(pad + px(120.0, s), pad + th / 2.0), Some(&ControlHit::Expand(Section::Wifi)));
        // Bluetooth off: a switch and a body too; do not disturb and power are one hit each
        let right = pm.width() as f32 - pad - 2.0;
        assert_eq!(d.at(right, pad + 4.0), Some(&ControlHit::Expand(Section::Bluetooth)));
        assert_eq!(d.at(pad + 2.0, pad + th + gap + 2.0), Some(&ControlHit::Dnd));
        assert_eq!(d.at(right, pad + th + gap + 2.0), Some(&ControlHit::Expand(Section::Power)));
        assert_eq!(d.at(pad + 2.0, pad + th + 1.0), None, "the gap between tiles is no tile");
        for hit in
            [ControlHit::Network("lab-5G".into()), ControlHit::Network("home".into()), ControlHit::More(Section::Wifi), ControlHit::Lock, ControlHit::Mute]
        {
            assert!(d.hits.iter().any(|h| h.1 == hit), "{hit:?}");
        }
        // the connected network heads the known ones, the unsaved follow
        let y_of = |hit: ControlHit| d.hits.iter().find(|h| h.1 == hit).unwrap().0.1;
        assert!(y_of(ControlHit::Network("lab-5G".into())) < y_of(ControlHit::Network("home".into())));
        assert!(y_of(ControlHit::Network("home".into())) < y_of(ControlHit::Network("eduroam".into())));
        assert!(y_of(ControlHit::More(Section::Wifi)) < y_of(ControlHit::Slider(Slider::Brightness)));
        assert!(y_of(ControlHit::Slider(Slider::Volume)) < y_of(ControlHit::Lock));
        // a slider maps the pointer onto 0..=100 between the knob's ends
        let (_, (tx, ty, tw, tth)) = *d.tracks.iter().find(|t| t.0 == Slider::Volume).unwrap();
        assert_eq!(d.at(tx + tw / 2.0, ty + tth / 2.0), Some(&ControlHit::Slider(Slider::Volume)));
        assert_eq!(d.value_at(Slider::Volume, tx), Some(0));
        assert_eq!(d.value_at(Slider::Volume, tx + tth / 2.0 + (tw - tth) / 2.0), Some(50));
        assert_eq!(d.value_at(Slider::Volume, tx + tw + 50.0), Some(100));
        // the hovered row is lit
        let (r, _) = d.hits.iter().find(|h| h.1 == ControlHit::Network("eduroam".into())).unwrap();
        let c = pm.pixel((r.0 + r.2 * 0.6) as u32, (r.1 + 3.0) as u32).unwrap();
        assert_eq!((c.red(), c.green(), c.blue()), (HOT.0, HOT.1, HOT.2));
    }

    #[test]
    fn missing_sources_draw_dimmed_without_their_hits() {
        let mut fonts = Fonts::new(&[], &[]);
        let st = ControlState { section: Some(Section::Bluetooth), ..ControlState::default() };
        let (pm, d) = draw(&st, &mut fonts, &layout(1.0, Lang::Ko));
        assert_sane(&d, &pm);
        let hits: Vec<&ControlHit> = d.hits.iter().map(|h| &h.1).collect();
        assert!(!hits.iter().any(|h| matches!(h, ControlHit::Slider(_) | ControlHit::Mute | ControlHit::Switch(_))), "nothing to switch or slide: {hits:?}");
        assert!(d.tracks.is_empty());
        assert!(hits.contains(&&ControlHit::Lock) && hits.contains(&&ControlHit::Dnd));
        // unavailable: no tile body either
        let st = ControlState {
            wifi: Wifi { radio: Radio::Unavailable, ..Wifi::default() },
            bt: Bluetooth { radio: Radio::Blocked, ..Bluetooth::default() },
            profiles: Some(vec![]),
            ..ControlState::default()
        };
        let (_, d) = draw(&st, &mut fonts, &layout(1.0, Lang::En));
        let hits: Vec<&ControlHit> = d.hits.iter().map(|h| &h.1).collect();
        assert!(
            !hits.iter().any(|h| matches!(h, ControlHit::Switch(Section::Wifi) | ControlHit::Expand(Section::Wifi) | ControlHit::Expand(Section::Power))),
            "{hits:?}"
        );
        assert!(hits.contains(&&ControlHit::Switch(Section::Bluetooth)), "blocked Bluetooth can be unblocked");
    }

    #[test]
    fn every_text_colour_has_seven_to_one_on_its_plate() {
        for (fg, bg) in PAIRS {
            assert_eq!(bg.3, 255);
            let c = testkit::contrast(*fg, *bg);
            assert!(c >= 7.0, "{fg:?} on {bg:?}: {c:.2}:1");
        }
    }

    #[test]
    fn render_smoke_at_every_scale_and_state() {
        let mut fonts = testkit::system_fonts().unwrap_or_else(|| Fonts::new(&[], &[]));
        let mut st = sample();
        for section in [None, Some(Section::Wifi), Some(Section::Bluetooth), Some(Section::Power)] {
            st.section = section;
            for s in [1.0, 1.25, 2.0] {
                for lang in [Lang::En, Lang::Ko] {
                    let (pm, d) = draw(&st, &mut fonts, &layout(s, lang));
                    assert_sane(&d, &pm);
                    // the corners are clear, the plate is solid
                    assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 0);
                    assert_eq!(pm.pixel(pm.width() / 2, 2).unwrap().alpha(), 255);
                }
            }
        }
        // the bar's glyph and moon, the notch's mark
        let mut pm = Pixmap::new(60, 35).unwrap();
        draw_bar_glyph(&mut pm, 10.0, 17.5, 1.25, true);
        draw_bell(&mut pm, 40.0, 17.5, 1.25);
        assert!(pm.pixels().iter().any(|p| p.alpha() == 255));
        assert!(bar_glyph_width(1.25) > 0.0 && bell_width(1.25) > 0.0);
    }

    #[test]
    fn preview() {
        let Some(mut fonts) = testkit::system_fonts() else { return };
        let st = sample();
        for (s, lang, name) in [(1.25, Lang::Ko, "control-1.25.png"), (1.25, Lang::En, "control-en-1.25.png"), (1.0, Lang::En, "control-1.0.png")] {
            let (pm, _) = draw(&st, &mut fonts, &layout(s, lang));
            testkit::shot(name, &pm);
        }
        let mut alt = sample();
        alt.wifi.radio = Radio::Off;
        alt.bt = Bluetooth {
            radio: Radio::On,
            adapter: None,
            devices: vec![
                Device { path: "/b/1".into(), name: "WH-1000XM5".into(), kind: DeviceKind::Headphones, link: Link::Connected },
                Device { path: "/b/2".into(), name: "MX Keys".into(), kind: DeviceKind::Keyboard, link: Link::Connecting },
                Device { path: "/b/3".into(), name: "MX Master 3S".into(), kind: DeviceKind::Mouse, link: Link::Off },
                Device { path: "/b/4".into(), name: "Galaxy S24".into(), kind: DeviceKind::Phone, link: Link::Failed },
            ],
        };
        alt.section = Some(Section::Bluetooth);
        alt.dnd = false;
        alt.profile = Some(Profile::Performance);
        alt.volume = Some(Volume { pct: 0, muted: true });
        alt.brightness = None;
        alt.hover = Some(ControlHit::Switch(Section::Bluetooth));
        let (pm, _) = draw(&alt, &mut fonts, &layout(1.25, Lang::Ko));
        testkit::shot("control-bt-1.25.png", &pm);
        alt.section = Some(Section::Power);
        alt.bt.radio = Radio::Blocked;
        alt.wifi.radio = Radio::Unavailable;
        alt.profile = Some(Profile::Balanced);
        let (pm, _) = draw(&alt, &mut fonts, &layout(1.25, Lang::En));
        testkit::shot("control-power-1.25.png", &pm);
        // the bar's right end, closed and open, and the notch with do not disturb on
        let s = 1.25;
        let mut bar = Pixmap::new(260, 35).unwrap();
        bar.fill(crate::bar::BAR.skia());
        draw_bell(&mut bar, 20.0, 17.5, s);
        draw_bar_glyph(&mut bar, 80.0, 17.5, s, false);
        draw_bar_glyph(&mut bar, 140.0, 17.5, s, true);
        testkit::shot("control-bar-1.25.png", &bar);
        let st = island_core::island::AppState { app: "Firefox".into(), workspaces: vec!["1".into(), "2".into()], dnd: true, ..Default::default() };
        let mut pm = Pixmap::new(300, 35).unwrap();
        let v = crate::IslandView {
            state: &st,
            lang: Lang::En,
            w: 190.0 * s,
            h: 35.0,
            compact_h: 35.0,
            open_h: 88.0 * s,
            scale: s,
            font_px: 13.0,
            now: 0,
            now_ms: 0,
            pointer: None,
            activities: &island_core::activity::Activities::default(),
        };
        crate::draw_island(&mut pm, &mut fonts, &v);
        testkit::shot("control-notch-1.25.png", &pm);
    }
}
