//! The companion's dashboard: Paseo's sessions grouped by project, one card per agent (what it is, where it works,
//! what it does now, when it last changed). Drawn only when it opens or something changes; it scrolls when it is
//! taller than the screen allows.

use crate::island::{baseline, fill, rrect, stroke};
use crate::{Fonts, Rgba, Weight};
use island_core::{
    companion::Group,
    i18n::Lang,
    paseo::{Agent, Status},
};
use tiny_skia::{PathBuilder, Pixmap, PixmapPaint, Transform};

const COLS: usize = 3;
const CARD_W: f32 = 232.0;
const CARD_H: f32 = 96.0;
const GAP: f32 = 10.0;
const PAD: f32 = 16.0;
const HEAD_H: f32 = 60.0;
const GROUP_H: f32 = 32.0;

const BG: Rgba = Rgba(24, 24, 28, 244);
const EDGE: Rgba = Rgba(255, 255, 255, 30);
const CARD: Rgba = Rgba(255, 255, 255, 16);
const TEXT: Rgba = Rgba(255, 255, 255, 255);
const DIM: Rgba = Rgba(255, 255, 255, 150);
const FAINT: Rgba = Rgba(255, 255, 255, 70);
const BLUE: Rgba = Rgba(10, 132, 255, 255);
const GREEN: Rgba = Rgba(48, 209, 88, 255);
const AMBER: Rgba = Rgba(255, 179, 64, 255);
const RED: Rgba = Rgba(255, 99, 88, 255);

pub struct DashView<'a> {
    pub groups: &'a [Group<'a>],
    /// Unix seconds now, for "3 min ago".
    pub now: i64,
    pub scale: f32,
    pub lang: Lang,
    /// How far the cards are scrolled, in pixels.
    pub scroll: f32,
    pub connected: bool,
}

/// Where things are, for clicks and the wheel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DashHits {
    pub close: (f32, f32, f32, f32),
    /// Each card and its agent's id.
    pub cards: Vec<((f32, f32, f32, f32), String)>,
    /// The furthest the cards scroll.
    pub max_scroll: f32,
}

fn ko(lang: Lang) -> bool {
    lang == Lang::Ko
}

fn content_h(groups: &[Group], s: f32) -> f32 {
    let rows: f32 = groups.iter().map(|g| (GROUP_H + g.agents.len().div_ceil(COLS) as f32 * (CARD_H + GAP)) * s).sum();
    rows.max(64.0 * s)
}

/// The panel's size: as tall as its cards, at most `max_h`.
#[must_use]
pub fn dashboard_size(groups: &[Group], scale: f32, max_h: u32) -> (u32, u32) {
    let w = (2.0 * PAD + COLS as f32 * CARD_W + (COLS - 1) as f32 * GAP) * scale;
    let h = (HEAD_H + 8.0) * scale + content_h(groups, scale) + PAD * scale;
    (w.ceil() as u32, (h.ceil() as u32).min(max_h.max(200)))
}

fn status_of(a: &Agent, lang: Lang) -> (Rgba, String) {
    let k = ko(lang);
    if !a.pending.is_empty() {
        let n = a.pending.len();
        return (AMBER, if k { format!("승인 대기 {n}") } else { format!("Needs approval · {n}") });
    }
    match a.status {
        Status::Running => (BLUE, (if k { "작업 중" } else { "Working" }).into()),
        Status::Initializing => (BLUE, (if k { "준비 중" } else { "Starting" }).into()),
        Status::Error => (RED, (if k { "오류" } else { "Error" }).into()),
        Status::Closed => (FAINT, (if k { "종료됨" } else { "Closed" }).into()),
        Status::Idle => (GREEN, (if k { "대기" } else { "Idle" }).into()),
    }
}

/// "3분 전" / "3m ago".
#[must_use]
pub fn ago(now: i64, then: Option<i64>, lang: Lang) -> String {
    let Some(t) = then else { return String::new() };
    let d = (now - t).max(0);
    let k = ko(lang);
    match d {
        0..60 => (if k { "방금" } else { "just now" }).into(),
        60..3600 => {
            if k {
                format!("{}분 전", d / 60)
            } else {
                format!("{}m ago", d / 60)
            }
        }
        3600..86_400 => {
            if k {
                format!("{}시간 전", d / 3600)
            } else {
                format!("{}h ago", d / 3600)
            }
        }
        _ => {
            if k {
                format!("{}일 전", d / 86_400)
            } else {
                format!("{}d ago", d / 86_400)
            }
        }
    }
}

/// Draws the panel into `pm` (its size from [`dashboard_size`]), cleared first.
pub fn draw_dashboard(pm: &mut Pixmap, fonts: &mut Fonts, v: &DashView) -> DashHits {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let s = v.scale;
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let k = ko(v.lang);
    if let Some(p) = rrect(0.5, 0.5, w - 1.0, h - 1.0, 18.0 * s) {
        fill(pm, &p, BG);
        stroke(pm, &p, EDGE, 1.0);
    }
    let mut hits = DashHits::default();
    // the cards, drawn into their own strip so they are cut cleanly under the header and above the bottom edge
    let top = (HEAD_H + 8.0) * s;
    let view_h = (h - top - PAD * s).max(1.0);
    let total = content_h(v.groups, s);
    hits.max_scroll = (total - view_h).max(0.0);
    let scroll = v.scroll.clamp(0.0, hits.max_scroll);
    if let Some(mut strip) = Pixmap::new(w as u32, view_h as u32) {
        let mut y = -scroll;
        if v.groups.is_empty() {
            let msg = if !v.connected {
                if k { "Paseo에 연결되지 않았어요" } else { "Not connected to Paseo" }
            } else if k {
                "실행 중인 세션이 없어요"
            } else {
                "No sessions"
            };
            fonts.draw(&mut strip, msg, PAD * s, baseline(24.0 * s, 13.0 * s), 13.0 * s, Weight::Regular, DIM);
        }
        for g in v.groups {
            group(&mut strip, fonts, g, PAD * s, y, s);
            y += GROUP_H * s;
            for (i, a) in g.agents.iter().enumerate() {
                let (col, row) = (i % COLS, i / COLS);
                let r = (PAD * s + col as f32 * (CARD_W + GAP) * s, y + row as f32 * (CARD_H + GAP) * s, CARD_W * s, CARD_H * s);
                if r.1 + r.3 > 0.0 && r.1 < view_h {
                    card(&mut strip, fonts, a, r, v, s);
                }
                hits.cards.push(((r.0, r.1 + top, r.2, r.3), a.id.clone()));
            }
            y += g.agents.len().div_ceil(COLS) as f32 * (CARD_H + GAP) * s;
        }
        pm.draw_pixmap(0, top as i32, strip.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        hits.cards.retain(|((_, cy, _, ch), _)| cy + ch > top && *cy < top + view_h);
    }
    // the header: title, counts, close
    let agents: Vec<&Agent> = v.groups.iter().flat_map(|g| g.agents.iter().copied()).collect();
    let working = agents.iter().filter(|a| a.status.busy()).count();
    let asks: usize = agents.iter().map(|a| a.pending.len()).sum();
    fonts.draw(pm, if k { "Paseo 세션" } else { "Paseo sessions" }, PAD * s, baseline(24.0 * s, 16.0 * s), 16.0 * s, Weight::Bold, TEXT);
    let summary = if k {
        format!("작업 중 {working} · 승인 대기 {asks} · 전체 {} · 프로젝트 {}", agents.len(), v.groups.len())
    } else {
        format!("{working} working · {asks} need approval · {} total · {} projects", agents.len(), v.groups.len())
    };
    fonts.draw(pm, &summary, PAD * s, baseline(46.0 * s, 12.0 * s), 12.0 * s, Weight::Regular, DIM);
    let c = 26.0 * s;
    let close = (w - PAD * s - c, 14.0 * s, c, c);
    if let Some(p) = PathBuilder::from_circle(close.0 + c / 2.0, close.1 + c / 2.0, c / 2.0) {
        fill(pm, &p, CARD);
    }
    let (cx, cy, r) = (close.0 + c / 2.0, close.1 + c / 2.0, 5.0 * s);
    let mut b = PathBuilder::new();
    b.move_to(cx - r, cy - r);
    b.line_to(cx + r, cy + r);
    b.move_to(cx + r, cy - r);
    b.line_to(cx - r, cy + r);
    if let Some(p) = b.finish() {
        stroke(pm, &p, DIM, 1.6 * s);
    }
    hits.close = close;
    // a hint that there is more below or above
    if hits.max_scroll > 0.0 {
        let frac = scroll / hits.max_scroll;
        let bar_h = (view_h * view_h / total).max(24.0 * s);
        if let Some(p) = rrect(w - 6.0 * s, top + frac * (view_h - bar_h), 3.0 * s, bar_h, 1.5 * s) {
            fill(pm, &p, FAINT);
        }
    }
    hits
}

fn group(pm: &mut Pixmap, fonts: &mut Fonts, g: &Group, x: f32, y: f32, s: f32) {
    let needs = g.agents.iter().any(|a| !a.pending.is_empty());
    let busy = g.agents.iter().any(|a| a.status.busy());
    let cy = y + GROUP_H * s / 2.0 + 2.0 * s;
    if (needs || busy)
        && let Some(p) = PathBuilder::from_circle(x + 4.0 * s, cy, 4.0 * s)
    {
        fill(pm, &p, if needs { AMBER } else { BLUE });
    }
    let tx = x + if needs || busy { 14.0 * s } else { 0.0 };
    let name = fonts.fit(g.name, 14.0 * s, Weight::Bold, 520.0 * s);
    let end = fonts.draw(pm, &name, tx, baseline(cy, 14.0 * s), 14.0 * s, Weight::Bold, TEXT);
    fonts.draw(pm, &g.agents.len().to_string(), end + 8.0 * s, baseline(cy, 12.0 * s), 12.0 * s, Weight::Regular, FAINT);
}

fn card(pm: &mut Pixmap, fonts: &mut Fonts, a: &Agent, (x, y, w, h): (f32, f32, f32, f32), v: &DashView, s: f32) {
    let (color, label) = status_of(a, v.lang);
    if let Some(p) = rrect(x, y, w, h, 12.0 * s) {
        fill(pm, &p, CARD);
        if !a.pending.is_empty() || a.status == Status::Error {
            stroke(pm, &p, color.with_alpha(0.8), 1.5 * s);
        }
    }
    let pad = 12.0 * s;
    let room = w - 2.0 * pad;
    // status dot + title
    if let Some(p) = PathBuilder::from_circle(x + pad + 4.0 * s, y + pad + 7.0 * s, 4.0 * s) {
        fill(pm, &p, color);
    }
    let title = fonts.fit(&a.title, 13.0 * s, Weight::Bold, room - 14.0 * s);
    fonts.draw(pm, &title, x + pad + 14.0 * s, baseline(y + pad + 7.0 * s, 13.0 * s), 13.0 * s, Weight::Bold, TEXT);
    // provider · model
    let who = [a.provider.as_str(), a.model.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
    let line2 = fonts.fit(&who, 12.0 * s, Weight::Regular, room);
    fonts.draw(pm, &line2, x + pad, baseline(y + pad + 27.0 * s, 12.0 * s), 12.0 * s, Weight::Regular, DIM);
    // where (branch, workspace), or the error / the pending request
    let (line3, c3) = if let Some(p) = a.pending.first() {
        (if p.title.is_empty() { p.tool.clone() } else { format!("{} · {}", p.tool, p.title) }, AMBER)
    } else if let Some(e) = a.last_error.as_ref().filter(|_| a.status == Status::Error) {
        (e.clone(), RED)
    } else {
        let where_ = [a.branch.as_str(), a.workspace.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
        (if where_.is_empty() { a.folder.clone() } else { format!("⎇ {where_}") }, FAINT)
    };
    let line3 = fonts.fit(&line3, 12.0 * s, Weight::Regular, room);
    fonts.draw(pm, &line3, x + pad, baseline(y + pad + 46.0 * s, 12.0 * s), 12.0 * s, Weight::Regular, c3);
    // the state and when
    let by = y + h - pad - 2.0 * s;
    fonts.draw(pm, &label, x + pad, baseline(by, 12.0 * s), 12.0 * s, Weight::Bold, color);
    let when = ago(v.now, a.updated, v.lang);
    let ww = fonts.measure(&when, 12.0 * s, Weight::Regular);
    fonts.draw(pm, &when, x + w - pad - ww, baseline(by, 12.0 * s), 12.0 * s, Weight::Regular, FAINT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use island_core::paseo::Permission;

    fn agent(id: &str, status: Status) -> Agent {
        Agent { id: id.into(), title: id.into(), status, provider: "claude".into(), updated: Some(100), ..Agent::default() }
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!(ago(1000, Some(990), Lang::Ko), "방금");
        assert_eq!(ago(1000, Some(820), Lang::Ko), "3분 전");
        assert_eq!(ago(10_000, Some(2_000), Lang::En), "2h ago");
        assert_eq!(ago(1000, None, Lang::En), "");
    }

    #[test]
    fn cards_are_laid_out_in_rows_and_scroll() {
        let mut ask = agent("c", Status::Running);
        ask.pending.push(Permission { id: "p".into(), tool: "Bash".into(), title: "ls".into(), detail: String::new() });
        let (a, b, d, e) = (agent("a", Status::Idle), agent("b", Status::Running), agent("d", Status::Error), agent("e", Status::Idle));
        let groups = vec![Group { key: "1", name: "rusty-island", agents: vec![&ask, &a, &b, &d] }, Group { key: "2", name: "paseo", agents: vec![&e] }];
        let (w, h) = dashboard_size(&groups, 1.0, 2000);
        let mut pm = Pixmap::new(w, h).unwrap();
        let mut fonts = Fonts::new(&[], &[]);
        let v = DashView { groups: &groups, now: 400, scale: 1.0, lang: Lang::Ko, scroll: 0.0, connected: true };
        let hits = draw_dashboard(&mut pm, &mut fonts, &v);
        assert_eq!(hits.cards.len(), 5);
        assert_eq!(hits.max_scroll, 0.0, "it all fits");
        let (r0, r3) = (hits.cards[0].0, hits.cards[3].0);
        assert!(r3.1 > r0.1 && (r3.0 - r0.0).abs() < 0.5, "the fourth card starts the next row");
        // a short panel scrolls
        let (w, h) = dashboard_size(&groups, 1.0, 260);
        assert_eq!(h, 260);
        let mut pm = Pixmap::new(w, h).unwrap();
        let hits = draw_dashboard(&mut pm, &mut fonts, &DashView { scroll: 9999.0, ..v });
        assert!(hits.max_scroll > 0.0);
        assert!(hits.cards.iter().any(|(_, id)| id == "e"), "scrolled to the end");
    }
}
