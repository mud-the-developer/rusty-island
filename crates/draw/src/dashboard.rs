//! The companion's dashboard: Paseo's sessions in one column, sorted the way Paseo's own sidebar sorts them (what
//! needs you, what failed, what works, what changed today), each a two-line row: the title and when, then where it
//! works or what it waits for. Sessions older than a day fold into one row that opens on a click. Drawn only when it
//! opens or something changes; it scrolls when it is taller than the screen allows.

use crate::island::{baseline, fill, rrect, stroke};
use crate::{Fonts, Rgba, Weight};
use island_core::{
    companion::{Bucket, Section},
    i18n::Lang,
    paseo::{Agent, Status, short_model},
};
use tiny_skia::{PathBuilder, Pixmap, PixmapPaint, Rect, Transform};

const W: f32 = 400.0;
const PAD: f32 = 14.0;
const HEAD_H: f32 = 58.0;
const LABEL_H: f32 = 28.0;
const ROW_H: f32 = 50.0;
const MORE_H: f32 = 38.0;
const GAP: f32 = 10.0;
const RADIUS: f32 = 12.0;

const BG: Rgba = Rgba(22, 22, 26, 246);
const EDGE: Rgba = Rgba(255, 255, 255, 28);
const GROUP: Rgba = Rgba(255, 255, 255, 13);
const LINE: Rgba = Rgba(255, 255, 255, 18);
const TEXT: Rgba = Rgba(255, 255, 255, 240);
const DIM: Rgba = Rgba(255, 255, 255, 150);
const FAINT: Rgba = Rgba(255, 255, 255, 90);
const BLUE: Rgba = Rgba(10, 132, 255, 255);
const GREEN: Rgba = Rgba(48, 209, 88, 255);
const AMBER: Rgba = Rgba(255, 179, 64, 255);
const RED: Rgba = Rgba(255, 99, 88, 255);

pub struct DashView<'a> {
    pub sections: &'a [Section<'a>],
    /// The sessions older than a day are listed, not folded.
    pub show_old: bool,
    /// Unix seconds now, for "3 min ago".
    pub now: i64,
    pub scale: f32,
    pub lang: Lang,
    /// How far the list is scrolled, in pixels.
    pub scroll: f32,
    pub connected: bool,
}

/// Where things are, for clicks and the wheel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DashHits {
    pub close: (f32, f32, f32, f32),
    /// Each row and its agent's id.
    pub rows: Vec<((f32, f32, f32, f32), String)>,
    /// The row that folds or unfolds the old sessions.
    pub more: Option<(f32, f32, f32, f32)>,
    /// The furthest the list scrolls.
    pub max_scroll: f32,
}

fn ko(lang: Lang) -> bool {
    lang == Lang::Ko
}

/// One line of the list, in order.
enum Item<'a> {
    Label(Bucket, usize),
    /// `index` of `count` rows in one rounded group.
    Row {
        agent: &'a Agent,
        index: usize,
        count: usize,
    },
    More {
        count: usize,
        open: bool,
    },
    Gap,
}

impl Item<'_> {
    fn height(&self) -> f32 {
        match self {
            Item::Label(..) => LABEL_H,
            Item::Row { .. } => ROW_H,
            Item::More { .. } => MORE_H,
            Item::Gap => GAP,
        }
    }
}

fn items<'a>(sections: &'a [Section<'a>], show_old: bool) -> Vec<Item<'a>> {
    let mut out = Vec::new();
    for s in sections {
        let count = s.agents.len();
        let rows = s.agents.iter().enumerate().map(move |(index, agent)| Item::Row { agent, index, count });
        if s.bucket == Bucket::Older {
            out.push(Item::More { count, open: show_old });
            if show_old {
                out.push(Item::Gap);
                out.extend(rows);
            }
        } else {
            out.push(Item::Label(s.bucket, count));
            out.extend(rows);
        }
        out.push(Item::Gap);
    }
    out.pop(); // no gap after the last section
    out
}

fn content_h(sections: &[Section], show_old: bool, s: f32) -> f32 {
    (items(sections, show_old).iter().map(Item::height).sum::<f32>() * s).max(56.0 * s)
}

/// The panel's size: as tall as its list, at most `max_h`.
#[must_use]
pub fn dashboard_size(sections: &[Section], show_old: bool, scale: f32, max_h: u32) -> (u32, u32) {
    let h = HEAD_H * scale + content_h(sections, show_old, scale) + PAD * scale;
    ((W * scale).ceil() as u32, (h.ceil() as u32).min(max_h.max(200)))
}

/// "3분 전" / "3m ago"; "3분" / "3m" when `short`.
#[must_use]
pub fn ago(now: i64, then: Option<i64>, lang: Lang) -> String {
    let Some(t) = then else { return String::new() };
    let d = (now - t).max(0);
    let (n, ko_unit, en_unit) = match d {
        0..60 => return (if ko(lang) { "방금" } else { "now" }).into(),
        60..3600 => (d / 60, "분", "m"),
        3600..86_400 => (d / 3600, "시간", "h"),
        _ => (d / 86_400, "일", "d"),
    };
    if ko(lang) { format!("{n}{ko_unit} 전") } else { format!("{n}{en_unit} ago") }
}

fn label_of(b: Bucket, lang: Lang) -> (&'static str, Rgba) {
    let k = ko(lang);
    match b {
        Bucket::NeedsInput => (if k { "승인 필요" } else { "Needs approval" }, AMBER),
        Bucket::Failed => (if k { "오류" } else { "Failed" }, RED),
        Bucket::Running => (if k { "작업 중" } else { "Working" }, BLUE),
        Bucket::Recent => (if k { "최근 24시간" } else { "Last 24 hours" }, DIM),
        Bucket::Older => (if k { "이전" } else { "Older" }, DIM),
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
    // the list, drawn into its own strip so it is cut cleanly under the header and above the bottom edge
    let top = HEAD_H * s;
    let view_h = (h - top - PAD * s).max(1.0);
    let total = content_h(v.sections, v.show_old, s);
    hits.max_scroll = (total - view_h).max(0.0);
    let scroll = v.scroll.clamp(0.0, hits.max_scroll);
    if let Some(mut strip) = Pixmap::new(w as u32, view_h as u32) {
        let (x, iw) = (PAD * s, w - 2.0 * PAD * s);
        if v.sections.is_empty() {
            let msg = match (v.connected, k) {
                (false, true) => "Paseo에 연결되지 않았어요",
                (false, false) => "Not connected to Paseo",
                (true, true) => "세션이 없어요",
                (true, false) => "No sessions",
            };
            fonts.draw(&mut strip, msg, x, baseline(24.0 * s, 13.0 * s), 13.0 * s, Weight::Regular, DIM);
        }
        let mut y = -scroll;
        for item in items(v.sections, v.show_old) {
            let ih = item.height() * s;
            let visible = y + ih > 0.0 && y < view_h;
            match item {
                Item::Label(b, n) if visible => {
                    let (text, color) = label_of(b, v.lang);
                    let by = baseline(y + ih * 0.55, 12.0 * s);
                    let end = fonts.draw(&mut strip, text, x + 4.0 * s, by, 12.0 * s, Weight::Bold, color);
                    fonts.draw(&mut strip, &n.to_string(), end + 6.0 * s, by, 12.0 * s, Weight::Regular, FAINT);
                }
                Item::Row { agent, index, count } => {
                    if visible {
                        if index == 0
                            && let Some(p) = rrect(x, y, iw, count as f32 * ih, RADIUS * s)
                        {
                            fill(&mut strip, &p, GROUP);
                        }
                        row(&mut strip, fonts, agent, (x, y, iw, ih), index > 0, v);
                    } else if index == 0 && y < view_h && y + count as f32 * ih > 0.0 {
                        // the group starts above the view but reaches into it
                        if let Some(p) = rrect(x, y, iw, count as f32 * ih, RADIUS * s) {
                            fill(&mut strip, &p, GROUP);
                        }
                    }
                    hits.rows.push(((x, y + top, iw, ih), agent.id.clone()));
                }
                Item::More { count, open } => {
                    if visible {
                        more(&mut strip, fonts, count, open, (x, y, iw, ih), v);
                    }
                    hits.more = Some((x, y + top, iw, ih));
                }
                _ => {}
            }
            y += ih;
        }
        pm.draw_pixmap(0, top as i32, strip.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        let inside = |(_, ry, _, rh): (f32, f32, f32, f32)| ry + rh > top && ry < top + view_h;
        hits.rows.retain(|(r, _)| inside(*r));
        hits.more = hits.more.filter(|r| inside(*r));
    }
    header(pm, fonts, v, w);
    hits.close = close_button(pm, w, s);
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

/// "Paseo" with a connection dot, and a line of counts.
fn header(pm: &mut Pixmap, fonts: &mut Fonts, v: &DashView, w: f32) {
    let s = v.scale;
    let k = ko(v.lang);
    let x = PAD * s + 4.0 * s;
    let end = fonts.draw(pm, "Paseo", x, baseline(22.0 * s, 15.0 * s), 15.0 * s, Weight::Bold, TEXT);
    if let Some(p) = PathBuilder::from_circle(end + 9.0 * s, 22.0 * s, 3.5 * s) {
        fill(pm, &p, if v.connected { GREEN } else { FAINT });
    }
    let count = |b: Bucket| v.sections.iter().find(|x| x.bucket == b).map_or(0, |x| x.agents.len());
    let total: usize = v.sections.iter().map(|x| x.agents.len()).sum();
    let mut parts = Vec::new();
    for (b, ko_word, en_word) in
        [(Bucket::NeedsInput, "승인 필요", "need approval"), (Bucket::Failed, "오류", "failed"), (Bucket::Running, "작업 중", "working")]
    {
        let n = count(b);
        if n > 0 {
            parts.push(if k { format!("{ko_word} {n}") } else { format!("{n} {en_word}") });
        }
    }
    parts.push(if k { format!("전체 {total}") } else { format!("{total} sessions") });
    let line = fonts.fit(&parts.join(" · "), 12.0 * s, Weight::Regular, w - x - 60.0 * s);
    fonts.draw(pm, &line, x, baseline(42.0 * s, 12.0 * s), 12.0 * s, Weight::Regular, DIM);
}

fn close_button(pm: &mut Pixmap, w: f32, s: f32) -> (f32, f32, f32, f32) {
    let c = 26.0 * s;
    let close = (w - PAD * s - c, 16.0 * s, c, c);
    let (cx, cy, r) = (close.0 + c / 2.0, close.1 + c / 2.0, 4.5 * s);
    if let Some(p) = PathBuilder::from_circle(cx, cy, c / 2.0) {
        fill(pm, &p, GROUP);
    }
    let mut b = PathBuilder::new();
    b.move_to(cx - r, cy - r);
    b.line_to(cx + r, cy + r);
    b.move_to(cx + r, cy - r);
    b.line_to(cx - r, cy + r);
    if let Some(p) = b.finish() {
        stroke(pm, &p, DIM, 1.5 * s);
    }
    close
}

/// The dot before a row: filled for what moves or waits, a ring for a finished turn, nothing for a closed session.
fn dot(pm: &mut Pixmap, a: &Agent, cx: f32, cy: f32, s: f32) {
    let filled = if !a.pending.is_empty() {
        Some(AMBER)
    } else if a.status == Status::Error {
        Some(RED)
    } else if a.status.busy() {
        Some(BLUE)
    } else {
        None
    };
    match filled {
        Some(c) => {
            if let Some(p) = PathBuilder::from_circle(cx, cy, 4.0 * s) {
                fill(pm, &p, c);
            }
        }
        None if a.status != Status::Closed => {
            if let Some(p) = PathBuilder::from_circle(cx, cy, 3.5 * s) {
                stroke(pm, &p, DIM, 1.3 * s);
            }
        }
        None => {}
    }
}

/// The second line: what it waits for, what went wrong, or where it works (project · model · branch).
fn detail(a: &Agent) -> (String, String, Rgba) {
    if let Some(p) = a.pending.first() {
        let what = if p.title.is_empty() { p.tool.clone() } else { format!("{} · {}", p.tool, p.title) };
        return (String::new(), what, AMBER);
    }
    if let Some(e) = a.last_error.as_ref().filter(|_| a.status == Status::Error) {
        return (String::new(), e.clone(), RED);
    }
    let project = if a.project.is_empty() { a.folder.clone() } else { a.project.clone() };
    let branch = Some(a.branch.as_str()).filter(|b| !b.is_empty() && !matches!(*b, "main" | "master") && *b != project);
    let rest = [Some(short_model(&a.model)).filter(|m| !m.is_empty()), branch.map(|b| format!("⎇ {b}"))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    (project, rest, FAINT)
}

fn row(pm: &mut Pixmap, fonts: &mut Fonts, a: &Agent, (x, y, w, h): (f32, f32, f32, f32), line_above: bool, v: &DashView) {
    let s = v.scale;
    if line_above && let Some(r) = Rect::from_xywh(x + 30.0 * s, y, w - 42.0 * s, 1.0) {
        fill(pm, &PathBuilder::from_rect(r), LINE);
    }
    let (l1, l2) = (y + h * 0.36, y + h * 0.70);
    dot(pm, a, x + 16.0 * s, l1, s);
    let tx = x + 30.0 * s;
    let right = x + w - 12.0 * s;
    let when = ago(v.now, a.updated, v.lang);
    let ww = fonts.measure(&when, 11.0 * s, Weight::Regular);
    fonts.draw(pm, &when, right - ww, baseline(l1, 11.0 * s), 11.0 * s, Weight::Regular, FAINT);
    let quiet = matches!(Bucket::of(a, v.now), Bucket::Recent | Bucket::Older);
    let (weight, color) = match (quiet, a.status == Status::Closed) {
        (false, _) => (Weight::Bold, TEXT),
        (true, false) => (Weight::Regular, TEXT),
        (true, true) => (Weight::Regular, DIM),
    };
    let title = fonts.fit(&a.title, 13.0 * s, weight, right - ww - 10.0 * s - tx);
    fonts.draw(pm, &title, tx, baseline(l1, 13.0 * s), 13.0 * s, weight, color);
    let (project, rest, rest_color) = detail(a);
    let mut cx = tx;
    let room = right - tx;
    if !project.is_empty() {
        let p = fonts.fit(&project, 11.5 * s, Weight::Regular, room * 0.6);
        cx = fonts.draw(pm, &p, cx, baseline(l2, 11.5 * s), 11.5 * s, Weight::Regular, DIM);
        if !rest.is_empty() {
            cx = fonts.draw(pm, "  ·  ", cx, baseline(l2, 11.5 * s), 11.5 * s, Weight::Regular, FAINT);
        }
    }
    if !rest.is_empty() {
        let r = fonts.fit(&rest, 11.5 * s, Weight::Regular, right - cx);
        fonts.draw(pm, &r, cx, baseline(l2, 11.5 * s), 11.5 * s, Weight::Regular, rest_color);
    }
}

/// The row that stands for the sessions older than a day.
fn more(pm: &mut Pixmap, fonts: &mut Fonts, count: usize, open: bool, (x, y, w, h): (f32, f32, f32, f32), v: &DashView) {
    let s = v.scale;
    if let Some(p) = rrect(x, y, w, h, RADIUS * s) {
        fill(pm, &p, GROUP);
    }
    let text = match (ko(v.lang), open) {
        (true, false) => format!("이전 세션 {count}개"),
        (true, true) => format!("이전 세션 {count}개 접기"),
        (false, false) => format!("{count} older sessions"),
        (false, true) => format!("Hide {count} older sessions"),
    };
    let cy = y + h / 2.0;
    fonts.draw(pm, &text, x + 30.0 * s, baseline(cy, 12.5 * s), 12.5 * s, Weight::Regular, DIM);
    // a chevron: › folded, ⌄ open
    let (cx, r) = (x + w - 18.0 * s, 3.5 * s);
    let mut b = PathBuilder::new();
    if open {
        b.move_to(cx - r, cy - r / 2.0);
        b.line_to(cx, cy + r / 2.0);
        b.line_to(cx + r, cy - r / 2.0);
    } else {
        b.move_to(cx - r / 2.0, cy - r);
        b.line_to(cx + r / 2.0, cy);
        b.line_to(cx - r / 2.0, cy + r);
    }
    if let Some(p) = b.finish() {
        stroke(pm, &p, DIM, 1.5 * s);
    }
    // three faint dots where a row's status dot would be
    for i in 0..3 {
        if let Some(p) = PathBuilder::from_circle(x + 12.0 * s + i as f32 * 4.0 * s, cy, 1.2 * s) {
            fill(pm, &p, FAINT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use island_core::paseo::Permission;

    fn agent(id: &str, status: Status, updated: i64) -> Agent {
        Agent { id: id.into(), title: id.into(), status, provider: "claude".into(), updated: Some(updated), ..Agent::default() }
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!(ago(1000, Some(990), Lang::Ko), "방금");
        assert_eq!(ago(1000, Some(820), Lang::Ko), "3분 전");
        assert_eq!(ago(10_000, Some(2_000), Lang::En), "2h ago");
        assert_eq!(ago(1000, None, Lang::En), "");
    }

    #[test]
    fn rows_list_by_section_fold_the_old_ones_and_scroll() {
        let now = 1_000_000;
        let mut ask = agent("c", Status::Running, now - 5);
        ask.pending.push(Permission { id: "p".into(), tool: "Bash".into(), title: "ls".into(), detail: String::new() });
        let (a, b, old1, old2) =
            (agent("a", Status::Idle, now - 60), agent("b", Status::Running, now - 9), agent("o1", Status::Closed, 1), agent("o2", Status::Idle, 2));
        let sections = vec![
            Section { bucket: Bucket::NeedsInput, agents: vec![&ask] },
            Section { bucket: Bucket::Running, agents: vec![&b] },
            Section { bucket: Bucket::Recent, agents: vec![&a] },
            Section { bucket: Bucket::Older, agents: vec![&old1, &old2] },
        ];
        let mut fonts = Fonts::new(&[], &[]);
        let draw = |show_old: bool, max_h: u32, scroll: f32, fonts: &mut Fonts| {
            let (w, h) = dashboard_size(&sections, show_old, 1.0, max_h);
            let mut pm = Pixmap::new(w, h).unwrap();
            let v = DashView { sections: &sections, show_old, now, scale: 1.0, lang: Lang::Ko, scroll, connected: true };
            draw_dashboard(&mut pm, fonts, &v)
        };
        let folded = draw(false, 2000, 0.0, &mut fonts);
        let ids: Vec<_> = folded.rows.iter().map(|(_, id)| id.as_str()).collect();
        assert_eq!(ids, ["c", "b", "a"], "old sessions are folded");
        assert!(folded.more.is_some());
        assert_eq!(folded.max_scroll, 0.0, "it all fits");
        let open = draw(true, 2000, 0.0, &mut fonts);
        assert_eq!(open.rows.len(), 5);
        assert!(open.rows[4].0.1 > open.more.unwrap().1, "old rows come under the fold row");
        // a short panel scrolls to the end
        let short = draw(true, 220, 9999.0, &mut fonts);
        assert!(short.max_scroll > 0.0);
        assert!(short.rows.iter().any(|(_, id)| id == "o2"));
        assert!(!short.rows.iter().any(|(_, id)| id == "c"), "scrolled past the top");
    }
}
