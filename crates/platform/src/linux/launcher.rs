//! The launcher (milestone 4, W4 owns this file): an Overlay layer surface, centred, `KeyboardInteractivity::Exclusive`
//! while open, over an output-sized transparent backdrop (1 × 1 + viewporter, Overlay, below it) whose click closes
//! it; Escape, focus loss and an action close it too (V15). Its buffer pool is its own and dropped on close.
//! Providers (`island_core::launcher`): apps from `.desktop` files (launched through niri `Spawn`), the calculator
//! (`wl-copy`), `cliphist`, commands ([`App::run_command`]), SSH hosts (`kitty ssh`), emoji (`wl-copy`). The usage
//! history is `$XDG_STATE_HOME/rusty-island/launcher.json` (`~/.local/state/...`).
//!
//! What it reads (apps, `cliphist list`, `~/.ssh/config`) is read on a short thread each time it opens and dropped
//! when it closes; app icons are looked up for the rows shown.
//!
//! Frozen hooks (called from `mod.rs`): [`Launcher::find`], [`App::toggle_launcher`], [`App::close_launcher`],
//! [`App::rescale_launcher`], [`App::launcher_configured`], [`App::launcher_pointer`], [`App::launcher_msg`],
//! [`emoji_font`].

use super::{
    App, Wheel,
    desk::DeskMsg,
    keyboard::Key,
    panels::{pixmap, scale_of},
    scale::{Map, Scale120},
    surface::Surface,
};
use island_core::{
    Icon,
    i18n::Lang,
    launcher::{self, Action, Clip, Entry, History, Sources, desktop},
};
use island_draw::{FontSpec, LauncherDrawn, LauncherView, Pixmap, clear_emoji_cache, draw_launcher, launcher_size};
use smithay_client_toolkit::{
    reexports::calloop::channel::Sender,
    seat::pointer::{BTN_LEFT, PointerEvent, PointerEventKind},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceConfigure},
    },
    shm::slot::SlotPool,
};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// How many `cliphist list` rows are read.
const CLIPS: usize = 200;
/// Larger `.desktop` and ssh config files are not read.
const MAX_FILE: u64 = 1 << 20;
/// Rows moved by Page Up / Page Down.
const PAGE: usize = 6;

/// W4's readers' messages ([`super::desk::DeskMsg::Launcher`]), tagged with the opening they belong to.
#[derive(Debug, Clone)]
pub enum LauncherMsg {
    /// The installed apps, by name.
    Apps(u64, Vec<launcher::App>),
    /// The newest `cliphist list` rows.
    Clips(u64, Vec<Clip>),
    /// `~/.ssh/config`'s hosts.
    Hosts(u64, Vec<String>),
    /// App icons at a px size, by desktop id.
    Icons(u64, u32, Vec<(String, Option<Icon>)>),
}

/// The launcher's surfaces and state; closed while it has no surface.
#[derive(Default)]
pub(super) struct Launcher {
    open: Option<Box<Open>>,
    /// The current opening: messages for an earlier one are dropped.
    generation: u64,
}

/// An open launcher (field order is drop order: the surfaces go before their buffers' pool).
struct Open {
    layer: LayerSurface,
    s: Surface,
    backdrop: Option<Backdrop>,
    pm: Option<Pixmap>,
    query: String,
    preedit: String,
    selected: usize,
    /// The first list item shown.
    top: usize,
    sources: Sources,
    history: History,
    entries: Vec<Entry>,
    /// App icons by desktop id (None: looked up, there is none), at `icon_px`.
    icons: HashMap<String, Option<Icon>>,
    asked: HashSet<String>,
    icon_px: u32,
    drawn: LauncherDrawn,
    wheel: Wheel,
    /// The pointer's last position on the panel, so a list that moves under a still pointer keeps its selection.
    pointer: Option<(f64, f64)>,
    pool: SlotPool,
}

/// The transparent full-output surface under the launcher: a click on it closes the launcher.
struct Backdrop {
    layer: LayerSurface,
    s: Surface,
}

impl Launcher {
    /// Whether one of its surfaces (the launcher, its backdrop) is the one `pick` takes.
    pub(super) fn find(&self, pick: &dyn Fn(&Surface) -> bool) -> bool {
        self.open.as_ref().is_some_and(|o| pick(&o.s) || o.backdrop.as_ref().is_some_and(|b| pick(&b.s)))
    }
}

/// NotoColorEmoji for `Fonts::set_emoji` (the text renderer's colour emoji fallback), when installed: fontconfig's
/// colour emoji face, else Arch's path.
pub(super) fn emoji_font() -> Option<FontSpec> {
    let from_fc = Command::new("fc-match")
        .args(["-f", "%{file}\t%{index}", "Noto Color Emoji:color=true"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            let text = String::from_utf8_lossy(&o.stdout).into_owned();
            let (path, index) = text.trim_end().split_once('\t')?;
            let emoji = Path::new(path).file_name()?.to_str()?.contains("Emoji");
            emoji.then(|| FontSpec { path: path.into(), index: index.trim().parse().unwrap_or(0) })
        });
    from_fc.or_else(|| {
        let p = Path::new("/usr/share/fonts/noto/NotoColorEmoji.ttf");
        p.exists().then(|| FontSpec { path: p.into(), index: 0 })
    })
}

impl App {
    /// Opens the launcher, or closes it when open (`rusty-island launcher`, Win+Space).
    pub(super) fn toggle_launcher(&mut self) {
        if self.launcher.open.is_some() {
            self.close_launcher();
        } else {
            self.open_launcher();
        }
    }

    fn open_launcher(&mut self) {
        let Some(output) = self.output.clone() else { return };
        // one keyboard surface at a time: a pending password prompt is cancelled
        self.close_prompt();
        self.close_popup();
        let info = self.outputs.info(&output);
        let scale120 = self.surface.as_ref().map_or_else(|| 120 * info.as_ref().map_or(1, |i| i.scale_factor.max(1)) as u32, |l| l.s.scale120);
        let (w, h) = launcher_size(scale_of(scale120));
        let Ok(pool) = SlotPool::new((w * h * 4 * 2) as usize, &self.shm) else {
            eprintln!("rusty-island: no shared memory for the launcher");
            return;
        };
        let qh = &self.qh;
        // R1: the surface made last stacks on top, so the backdrop comes first
        let backdrop = self.fractional.as_ref().map(|fractional| {
            let layer =
                self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Overlay, Some("rusty-island-backdrop"), Some(&output));
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            let s = Surface::new(layer.wl_surface(), Some(fractional), scale120, qh);
            layer.commit();
            Backdrop { layer, s }
        });
        let map = Map::new((w, h), scale120);
        let layer = self.layer_shell.create_layer_surface(qh, self.compositor.create_surface(qh), Layer::Overlay, Some("rusty-island-launcher"), Some(&output));
        // centred across, a little above the middle (where the eye rests on a laptop)
        let out_h = info.as_ref().and_then(|i| i.logical_size).map_or(0, |(_, h)| h.max(0) as u32);
        let top = (out_h.saturating_sub(map.logical.1) as f32 * 0.38) as i32;
        layer.set_anchor(Anchor::TOP);
        layer.set_margin(top, 0, 0, 0);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let mut s = Surface::new(layer.wl_surface(), self.fractional.as_ref(), scale120, qh);
        s.fit(map);
        layer.set_size(map.logical.0, map.logical.1);
        layer.commit();
        self.launcher.generation += 1;
        let history = std::fs::read_to_string(history_path()).map(|t| History::parse(&t)).unwrap_or_default();
        let mut open = Box::new(Open {
            layer,
            s,
            backdrop,
            pm: None,
            query: String::new(),
            preedit: String::new(),
            selected: 0,
            top: 0,
            sources: Sources::default(),
            history,
            entries: Vec::new(),
            icons: HashMap::new(),
            asked: HashSet::new(),
            icon_px: 0,
            drawn: LauncherDrawn::default(),
            wheel: Wheel::default(),
            pointer: None,
            pool,
        });
        open.sources.dnd = self.island.state.dnd;
        self.launcher.open = Some(open);
        self.launcher_search();
        read_sources(self.launcher.generation, self.island.lang(), self.ctl.sender());
    }

    /// Closes the launcher, if open.
    pub(super) fn close_launcher(&mut self) {
        if self.launcher.open.take().is_some() {
            self.keyboard.text_off();
            self.launcher.generation += 1;
            clear_emoji_cache();
        }
    }

    /// The scale of one of its surfaces changed.
    pub(super) fn rescale_launcher(&mut self, scale120: Scale120) {
        let Some(o) = self.launcher.open.as_mut().filter(|o| o.s.scale120 != scale120) else { return };
        o.s.scale120 = scale120;
        self.paint_launcher();
    }

    /// A configure of one of its layer surfaces.
    pub(super) fn launcher_configured(&mut self, layer: &LayerSurface, config: LayerSurfaceConfigure) {
        let Some(o) = self.launcher.open.as_mut() else { return };
        if o.layer.wl_surface() == layer.wl_surface() {
            o.s.configured = true;
            self.paint_launcher();
            return;
        }
        // the backdrop: one transparent pixel stretched over the output by its viewport
        let (w, h) = config.new_size;
        if let Some(b) = o.backdrop.as_mut().filter(|b| w > 0 && h > 0 && b.layer.wl_surface() == layer.wl_surface()) {
            b.s.fit(Map { logical: (w, h), buffer: (1, 1) });
            b.s.configured = true;
            b.s.present(&mut o.pool, &self.qh, &[0; 4], 1, false);
        }
    }

    /// A pointer event on one of its surfaces: the backdrop closes it, rows follow the pointer and open on a click,
    /// the wheel moves the selection.
    pub(super) fn launcher_pointer(&mut self, e: &PointerEvent) {
        let Some(o) = self.launcher.open.as_mut() else { return };
        if !o.s.is(&e.surface) {
            if matches!(e.kind, PointerEventKind::Press { .. }) {
                self.close_launcher();
            }
            return;
        }
        let (x, y) = o.s.map.to_buffer(e.position.0, e.position.1);
        let hit = o.drawn.at(x, y);
        match e.kind {
            PointerEventKind::Motion { .. } => {
                let moved = o.pointer != Some(e.position);
                o.pointer = Some(e.position);
                if moved && let Some(i) = hit.filter(|i| *i != o.selected) {
                    o.selected = i;
                    self.paint_launcher();
                }
            }
            PointerEventKind::Enter { .. } => o.pointer = Some(e.position),
            PointerEventKind::Leave { .. } => o.pointer = None,
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                if let Some(i) = hit {
                    o.selected = i;
                    self.activate();
                }
            }
            PointerEventKind::Axis { vertical, .. } => {
                let n = o.wheel.steps(&vertical);
                if n != 0 {
                    self.move_selection(n as isize);
                }
            }
            _ => {}
        }
    }

    /// One of W4's own messages.
    pub(super) fn launcher_msg(&mut self, m: LauncherMsg) {
        let generation = self.launcher.generation;
        let Some(o) = self.launcher.open.as_mut() else { return };
        match m {
            LauncherMsg::Apps(g, apps) if g == generation => o.sources.apps = apps,
            LauncherMsg::Clips(g, clips) if g == generation => o.sources.clips = clips,
            LauncherMsg::Hosts(g, hosts) if g == generation => o.sources.hosts = hosts,
            LauncherMsg::Icons(g, px, icons) if g == generation && px == o.icon_px => {
                o.icons.extend(icons);
                fill_icons(&mut o.entries, &o.icons);
                self.paint_launcher();
                return;
            }
            _ => return,
        }
        self.launcher_search();
    }

    /// A key while the launcher has focus.
    pub(super) fn launcher_key(&mut self, k: Key) {
        let Some(o) = self.launcher.open.as_mut() else { return };
        match k {
            Key::Close => return self.close_launcher(),
            Key::Enter => return self.activate(),
            Key::Up => return self.move_selection(-1),
            Key::Down => return self.move_selection(1),
            Key::PageUp => return self.move_selection(-(PAGE as isize)),
            Key::PageDown => return self.move_selection(PAGE as isize),
            Key::First => return self.move_selection(isize::MIN / 2),
            Key::Last => return self.move_selection(isize::MAX / 2),
            Key::NextSection | Key::PrevSection => {
                if let Some(i) = section_step(&o.entries, o.selected, k == Key::NextSection) {
                    o.selected = i;
                    self.paint_launcher();
                }
                return;
            }
            Key::Backspace => {
                if o.query.pop().is_none() {
                    return;
                }
            }
            Key::DeleteWord => {
                let kept = o.query.trim_end().trim_end_matches(|c: char| !c.is_whitespace()).len();
                if kept == o.query.len() {
                    return;
                }
                o.query.truncate(kept);
            }
            Key::Clear => {
                if o.query.is_empty() {
                    return;
                }
                o.query.clear();
            }
            Key::Text(t) => o.query.push_str(&t),
        }
        self.launcher_search();
    }

    /// The input method committed `commit` (Hangul composed) and shows `preedit` (being composed).
    pub(super) fn launcher_text(&mut self, commit: Option<&str>, preedit: &str) {
        let Some(o) = self.launcher.open.as_mut() else { return };
        if commit.is_none_or(str::is_empty) && o.preedit == preedit {
            return;
        }
        o.query.push_str(commit.unwrap_or(""));
        o.preedit = preedit.to_string();
        self.launcher_search();
    }

    /// Tells the input method where the caret is.
    pub(super) fn launcher_caret(&self) {
        if let Some(o) = self.launcher.open.as_ref().filter(|o| o.s.configured) {
            self.keyboard.caret(o.s.map.region(o.drawn.caret));
        }
    }

    /// The query changed: search again from the top, and draw.
    fn launcher_search(&mut self) {
        let lang = self.island.lang();
        let Some(o) = self.launcher.open.as_mut() else { return };
        // the syllable being composed counts: results follow Korean typing as it happens
        let q = format!("{}{}", o.query, o.preedit);
        o.entries = launcher::search(&q, &o.sources, &o.history, lang);
        fill_icons(&mut o.entries, &o.icons);
        o.selected = 0;
        o.top = 0;
        self.paint_launcher();
    }

    fn move_selection(&mut self, by: isize) {
        let Some(o) = self.launcher.open.as_mut().filter(|o| !o.entries.is_empty()) else { return };
        let to = (o.selected as isize).saturating_add(by).clamp(0, o.entries.len() as isize - 1) as usize;
        if to != o.selected {
            o.selected = to;
            self.paint_launcher();
        }
    }

    /// Draws the launcher and commits it; then asks for the icons of the app rows shown.
    fn paint_launcher(&mut self) {
        let lang = self.island.lang();
        let Some(o) = self.launcher.open.as_mut().filter(|o| o.s.configured) else { return };
        let scale = scale_of(o.s.scale120);
        let (w, h) = launcher_size(scale);
        let map = Map::new((w, h), o.s.scale120);
        if o.s.fit(map) {
            o.layer.set_size(map.logical.0, map.logical.1);
        }
        let Some(pm) = pixmap(&mut o.pm, w, h) else { return };
        let view = LauncherView { query: &o.query, preedit: &o.preedit, entries: &o.entries, selected: o.selected, top: o.top, scale, lang };
        o.drawn = draw_launcher(pm, self.island.fonts_mut(), &view);
        o.top = o.drawn.top;
        o.s.set_input(&self.compositor, Some(map.region(o.drawn.panel)));
        o.s.present(&mut o.pool, &self.qh, pm.data(), w as usize, false);
        // the icons of the app rows on screen, at the size they are drawn
        let px = (24.0 * scale).round() as u32;
        if px != o.icon_px {
            o.icon_px = px;
            o.icons.clear();
            o.asked.clear();
        }
        let want: Vec<(String, String)> = o
            .drawn
            .hits
            .iter()
            .filter_map(|(_, i)| match &o.entries[*i].action {
                Action::Launch(id) if !o.asked.contains(id) => {
                    let icon = o.sources.apps.iter().find(|a| &a.id == id).map_or_else(|| id.clone(), |a| a.icon.clone());
                    Some((id.clone(), icon))
                }
                _ => None,
            })
            .collect();
        if !want.is_empty() {
            o.asked.extend(want.iter().map(|w| w.0.clone()));
            read_icons(self.launcher.generation, px, want, self.ctl.sender());
        }
    }

    /// Enter on the selected row: remember it, close, and carry it out.
    fn activate(&mut self) {
        let Some(o) = self.launcher.open.as_mut() else { return };
        let Some(e) = o.entries.get(o.selected).cloned().filter(|e| e.action != Action::None) else { return };
        if let Some(key) = e.key() {
            o.history.used(&key);
            save_history(&o.history);
        }
        self.close_launcher();
        match e.action {
            Action::Launch(id) => self.ctl.dock_launch(&id),
            Action::Copy(text) => copy(text),
            Action::Clip(line) => clip(line),
            Action::Ssh(host) => super::niri::spawn_command(vec!["kitty".into(), "ssh".into(), host]),
            Action::Command(c) => self.run_command(c),
            Action::None => {}
        }
    }
}

/// The icons known so far into the app rows.
fn fill_icons(entries: &mut [Entry], icons: &HashMap<String, Option<Icon>>) {
    for e in entries {
        if let Action::Launch(id) = &e.action
            && let Some(Some(icon)) = icons.get(id)
        {
            e.icon = Some(icon.clone());
        }
    }
}

/// The first row of the next (or previous) section from `selected`, wrapping round.
fn section_step(entries: &[Entry], selected: usize, forward: bool) -> Option<usize> {
    let starts: Vec<usize> = (0..entries.len()).filter(|&i| i == 0 || entries[i].kind != entries[i - 1].kind).collect();
    if starts.len() < 2 {
        return None;
    }
    let here = starts.iter().rposition(|&s| s <= selected).unwrap_or(0);
    let next = if forward { (here + 1) % starts.len() } else { (here + starts.len() - 1) % starts.len() };
    Some(starts[next])
}

/// `$XDG_STATE_HOME/rusty-island/launcher.json`, `~/.local/state/...` by default.
fn history_path() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    state.join("rusty-island/launcher.json")
}

/// Writes the history (a temporary file renamed over the old one).
fn save_history(h: &History) {
    let path = history_path();
    let tmp = path.with_extension("json.tmp");
    let written =
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&tmp, h.to_json())).and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(e) = written {
        eprintln!("rusty-island: the launcher history {}: {e}", path.display());
    }
}

fn short(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
        eprintln!("rusty-island: no thread: {e}");
    }
}

/// Reads the apps, the SSH hosts and the clipboard rows on a short thread, each sent as it is ready.
fn read_sources(generation: u64, lang: Lang, tx: Sender<DeskMsg>) {
    short("launcher-read", move || {
        let locale = match lang {
            Lang::Ko => "ko_KR".to_string(),
            Lang::En => ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty())).unwrap_or_default(),
        };
        let env = desktop::Env::new(&locale, &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default());
        let send = |m| tx.send(DeskMsg::Launcher(m)).is_ok();
        if !send(LauncherMsg::Apps(generation, apps(&env))) || !send(LauncherMsg::Hosts(generation, ssh_hosts())) {
            return;
        }
        send(LauncherMsg::Clips(generation, clips()));
    });
}

/// Looks up `want`'s icons (desktop id, `Icon=`) at `px` on a short thread.
fn read_icons(generation: u64, px: u32, want: Vec<(String, String)>, tx: Sender<DeskMsg>) {
    short("launcher-icons", move || {
        let icons = want.into_iter().map(|(id, name)| (id, super::icons::lookup(&name, px))).collect();
        let _ = tx.send(DeskMsg::Launcher(LauncherMsg::Icons(generation, px, icons)));
    });
}

/// The apps of the XDG data dirs' `applications/*.desktop` (a desktop id in an earlier dir hides later ones), by name.
fn apps(env: &desktop::Env) -> Vec<launcher::App> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for dir in super::desktop::data_dirs() {
        let Ok(rd) = std::fs::read_dir(dir.join("applications")) else { continue };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "desktop")).collect();
        files.sort();
        for path in files {
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) else { continue };
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(text) = read_small(&path)
                && let Some(app) = desktop::parse(&id, &text, env, &installed)
            {
                out.push(app);
            }
        }
    }
    out.sort_by_cached_key(|a| a.name.to_lowercase());
    out
}

/// A file's text, unless it is large or unreadable.
fn read_small(path: &Path) -> Option<String> {
    let f = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    f.take(MAX_FILE).read_to_string(&mut text).ok()?;
    Some(text)
}

/// Whether `program` (a path, or a name on `$PATH`) is an installed file.
fn installed(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// The hosts of `~/.ssh/config` and what it includes.
fn ssh_hosts() -> Vec<String> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return Vec::new() };
    let ssh = home.join(".ssh");
    let Some(config) = read_small(&ssh.join("config")) else { return Vec::new() };
    launcher::ssh::hosts(&config, &mut |pattern| include(&home, &ssh, pattern).iter().filter_map(|p| read_small(p)).collect())
}

/// The files an `Include` argument names: `~/` is the home, a relative path is under `~/.ssh`, and its last
/// component may hold `*` / `?` (sorted, as ssh does).
fn include(home: &Path, ssh: &Path, pattern: &str) -> Vec<PathBuf> {
    let path = match pattern.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if pattern.starts_with('/') => PathBuf::from(pattern),
        None => ssh.join(pattern),
    };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return Vec::new() };
    if !name.contains(['*', '?']) {
        return vec![path];
    }
    let Some(dir) = path.parent() else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> =
        rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| glob(name, n))).collect();
    out.sort();
    out
}

/// Whether `name` matches `pattern` (`*` any run, `?` one character).
fn glob(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// The newest `cliphist list` rows (none without cliphist).
fn clips() -> Vec<Clip> {
    let Ok(mut child) = Command::new("cliphist").arg("list").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return Vec::new();
    };
    let out: Vec<Clip> =
        child.stdout.take().map_or_else(Vec::new, |o| BufReader::new(o).lines().map_while(Result::ok).take(CLIPS).filter_map(|l| clip_row(&l)).collect());
    let _ = child.kill();
    let _ = child.wait();
    out
}

/// A `cliphist list` line ("id\tpreview") as a row with a one-line preview.
fn clip_row(line: &str) -> Option<Clip> {
    let (id, preview) = line.split_once('\t')?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let preview: String = preview.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect();
    let preview = preview.split_whitespace().collect::<Vec<_>>().join(" ");
    (!preview.is_empty()).then(|| Clip { line: line.to_string(), preview })
}

/// Puts `text` on the clipboard: `wl-copy` reading it from a pipe (never an argument), on a short thread.
fn copy(text: String) {
    short("wl-copy", move || {
        let child = Command::new("wl-copy").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        match child {
            Ok(mut c) => {
                if let Some(mut stdin) = c.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                let _ = c.wait();
            }
            Err(e) => eprintln!("rusty-island: wl-copy: {e}"),
        }
    });
}

/// Puts clipboard history row `line` back on the clipboard: `cliphist decode | wl-copy`, on a short thread.
fn clip(line: String) {
    short("cliphist", move || {
        let decode = Command::new("cliphist").arg("decode").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let mut decode = match decode {
            Ok(d) => d,
            Err(e) => return eprintln!("rusty-island: cliphist: {e}"),
        };
        let copy = decode.stdout.take().map(|out| Command::new("wl-copy").stdin(Stdio::from(out)).stdout(Stdio::null()).stderr(Stdio::null()).spawn());
        if let Some(mut stdin) = decode.stdin.take() {
            let _ = writeln!(stdin, "{line}");
        }
        let _ = decode.wait();
        match copy {
            Some(Ok(mut c)) => {
                let _ = c.wait();
            }
            Some(Err(e)) => eprintln!("rusty-island: wl-copy: {e}"),
            None => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use island_core::launcher::Kind;

    #[test]
    fn globs_match_like_ssh_includes() {
        assert!(glob("*", "work.conf"));
        assert!(glob("*.conf", "work.conf"));
        assert!(!glob("*.conf", "work.conf.bak"));
        assert!(glob("lab?", "lab1"));
        assert!(!glob("lab?", "lab12"));
        assert!(glob("a*b*c", "a-x-b-y-c"));
        assert!(!glob("a*b", "a-c"));
    }

    #[test]
    fn includes_resolve_home_relative_and_globbed_paths() {
        let root = std::env::temp_dir().join(format!("ri-ssh-{}", std::process::id()));
        let ssh = root.join(".ssh");
        std::fs::create_dir_all(ssh.join("config.d")).unwrap();
        for f in ["b.conf", "a.conf", "skip.txt"] {
            std::fs::write(ssh.join("config.d").join(f), "").unwrap();
        }
        let got = include(&root, &ssh, "config.d/*.conf");
        assert_eq!(got, [ssh.join("config.d/a.conf"), ssh.join("config.d/b.conf")]);
        assert_eq!(include(&root, &ssh, "~/other"), [root.join("other")]);
        assert_eq!(include(&root, &ssh, "/etc/ssh/x"), [PathBuf::from("/etc/ssh/x")]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cliphist_rows_become_one_line_previews() {
        let c = clip_row("42\thello\tworld  again").unwrap();
        assert_eq!((c.line.as_str(), c.preview.as_str()), ("42\thello\tworld  again", "hello world again"));
        assert_eq!(clip_row("x\ty"), None);
        assert_eq!(clip_row("5\t   "), None);
        assert_eq!(clip_row("no tab"), None);
    }

    #[test]
    fn tab_jumps_between_sections() {
        let e = |kind| Entry { kind, title: String::new(), subtitle: String::new(), action: Action::None, icon: None };
        let entries = [e(Kind::App), e(Kind::App), e(Kind::Emoji), e(Kind::Clip), e(Kind::Clip)];
        assert_eq!(section_step(&entries, 0, true), Some(2));
        assert_eq!(section_step(&entries, 1, true), Some(2));
        assert_eq!(section_step(&entries, 4, true), Some(0), "wraps");
        assert_eq!(section_step(&entries, 4, false), Some(2));
        assert_eq!(section_step(&entries, 0, false), Some(3));
        assert_eq!(section_step(&entries[..2], 0, true), None);
    }
}
