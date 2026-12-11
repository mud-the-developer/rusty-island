//! niri's IPC (`$NIRI_SOCKET`, one JSON request per line): the event stream the island follows, folded into
//! [`super::desk::NiriState`] and the dock's window list, and the actions it sends (workspace switches, focusing a
//! window, spawning a command).

use super::desk::{DeskMsg, NiriState, NiriWorkspace, WorkspaceAction};
use island_core::dock::NiriWindow;
use serde_json::{Value, json};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

/// niri's version, for `doctor`.
pub fn version() -> Result<String, String> {
    let v = request(&json!("Version"))?;
    v.get("Version").and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("unexpected reply {v}"))
}

/// Starts the `niri` thread: follows the event stream and sends [`DeskMsg::Niri`] when what the island shows changes,
/// and [`DeskMsg::Windows`] when the window set, a window's workspace or the focus changes (not on a title change).
/// Reconnects with backoff when niri goes away. Nothing to do outside niri (`$NIRI_SOCKET` unset).
pub(super) fn spawn(tx: Sender<DeskMsg>) {
    let Some(path) = std::env::var_os("NIRI_SOCKET") else {
        eprintln!("rusty-island: NIRI_SOCKET is not set; no workspaces or focused app");
        return;
    };
    let run = move || {
        let mut last = Last::default();
        let mut wait = Duration::from_secs(1);
        loop {
            match follow(&path, &tx, &mut last) {
                Ok(Follow::Closed) => wait = Duration::from_secs(1),
                Ok(Follow::Gone) => return,
                Err(e) => eprintln!("rusty-island: niri event stream: {e}"),
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(30));
        }
    };
    if let Err(e) = std::thread::Builder::new().name("niri".into()).spawn(run) {
        eprintln!("rusty-island: no niri thread: {e}");
    }
}

enum Follow {
    /// niri closed the stream after it had started.
    Closed,
    /// The main loop is gone.
    Gone,
}

/// What was sent last, kept across reconnections.
#[derive(Default)]
struct Last {
    state: Option<NiriState>,
    windows: Option<(Vec<NiriWindow>, Option<u64>)>,
}

/// One event-stream connection, until it ends.
fn follow(path: &std::ffi::OsStr, tx: &Sender<DeskMsg>, last: &mut Last) -> Result<Follow, String> {
    let mut s = UnixStream::connect(path).map_err(|e| e.to_string())?;
    s.write_all(b"\"EventStream\"\n").map_err(|e| e.to_string())?;
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    let reply: Value = serde_json::from_str(&line).map_err(|e| format!("{e}: {line}"))?;
    if reply.get("Ok").is_none() {
        return Err(format!("refused: {}", line.trim()));
    }
    let mut fold = Fold::default();
    let mut dirty = false;
    loop {
        line.clear();
        if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Ok(Follow::Closed);
        }
        let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
        dirty |= fold.event(&event);
        // events that came together (a workspace switch and its focus change) make one state
        if !dirty || r.buffer().contains(&b'\n') {
            continue;
        }
        dirty = false;
        let state = fold.state(super::desktop::name);
        if last.state.as_ref() != Some(&state) {
            if tx.send(DeskMsg::Niri(state.clone())).is_err() {
                return Ok(Follow::Gone);
            }
            last.state = Some(state);
        }
        let windows = (fold.windows(), fold.focused);
        if last.windows.as_ref() != Some(&windows) {
            if tx.send(DeskMsg::Windows(windows.0.clone(), windows.1)).is_err() {
                return Ok(Follow::Gone);
            }
            last.windows = Some(windows);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Window {
    id: u64,
    app_id: String,
    title: String,
    workspace_id: Option<u64>,
    focus_ts: Option<Duration>,
}

/// niri's state folded from its events: the workspaces, the windows (id, app id, title, workspace, focus time) and
/// the focused one.
#[derive(Debug, Default)]
struct Fold {
    workspaces: Vec<NiriWorkspace>,
    windows: Vec<Window>,
    focused: Option<u64>,
}

impl Fold {
    /// Takes in one event; true when it was one the island follows. Unknown events are ignored.
    fn event(&mut self, e: &Value) -> bool {
        let Some((kind, body)) = e.as_object().and_then(|o| o.iter().next()) else { return false };
        match kind.as_str() {
            "WorkspacesChanged" => {
                self.workspaces = body["workspaces"].as_array().map(|a| a.iter().filter_map(workspace).collect()).unwrap_or_default();
            }
            "WorkspaceActivated" => {
                let Some(id) = body["id"].as_u64() else { return false };
                let focused = body["focused"].as_bool().unwrap_or(false);
                let Some(output) = self.workspaces.iter().find(|w| w.id == id).map(|w| w.output.clone()) else { return false };
                for w in &mut self.workspaces {
                    if w.output == output {
                        w.is_active = w.id == id;
                    }
                    if focused {
                        w.is_focused = w.id == id;
                    }
                }
            }
            "WindowsChanged" => {
                let all = body["windows"].as_array().map(Vec::as_slice).unwrap_or_default();
                self.windows = all.iter().filter_map(window).collect();
                self.focused = all.iter().find(|w| w["is_focused"].as_bool() == Some(true)).and_then(|w| w["id"].as_u64());
            }
            "WindowOpenedOrChanged" => {
                let Some(w) = window(&body["window"]) else { return false };
                if body["window"]["is_focused"].as_bool() == Some(true) {
                    self.focused = Some(w.id);
                }
                match self.windows.iter_mut().find(|o| o.id == w.id) {
                    Some(o) => *o = w,
                    None => self.windows.push(w),
                }
            }
            "WindowClosed" => {
                let id = body["id"].as_u64();
                self.windows.retain(|w| Some(w.id) != id);
                if self.focused == id {
                    self.focused = None;
                }
            }
            "WindowFocusChanged" => self.focused = body["id"].as_u64(),
            "WindowFocusTimestampChanged" => {
                let Some(w) = body["id"].as_u64().and_then(|id| self.windows.iter_mut().find(|w| w.id == id)) else { return false };
                w.focus_ts = timestamp(&body["focus_timestamp"]);
            }
            _ => return false,
        }
        true
    }

    /// The state for the island; `name` turns an app id into the app's name.
    fn state(&self, name: impl Fn(&str) -> String) -> NiriState {
        let w = self.focused.and_then(|id| self.windows.iter().find(|w| w.id == id));
        NiriState {
            workspaces: self.workspaces.clone(),
            app: w.filter(|w| !w.app_id.is_empty()).map(|w| name(&w.app_id)).unwrap_or_default(),
            title: w.map(|w| w.title.clone()).unwrap_or_default(),
            app_id: w.map(|w| w.app_id.clone()).unwrap_or_default(),
        }
    }

    /// The windows for the dock (no titles), in niri's order.
    fn windows(&self) -> Vec<NiriWindow> {
        self.windows.iter().map(|w| NiriWindow { id: w.id, app_id: w.app_id.clone(), workspace_id: w.workspace_id, focus_ts: w.focus_ts }).collect()
    }
}

fn workspace(v: &Value) -> Option<NiriWorkspace> {
    Some(NiriWorkspace {
        id: v["id"].as_u64()?,
        idx: u8::try_from(v["idx"].as_u64()?).unwrap_or(u8::MAX),
        name: v["name"].as_str().map(str::to_string),
        output: v["output"].as_str().map(str::to_string),
        is_active: v["is_active"].as_bool().unwrap_or(false),
        is_focused: v["is_focused"].as_bool().unwrap_or(false),
    })
}

fn window(v: &Value) -> Option<Window> {
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Some(Window {
        id: v["id"].as_u64()?,
        app_id: s("app_id"),
        title: s("title"),
        workspace_id: v["workspace_id"].as_u64(),
        focus_ts: timestamp(&v["focus_timestamp"]),
    })
}

/// niri's `{"secs": …, "nanos": …}` (None: null, never focused).
fn timestamp(v: &Value) -> Option<Duration> {
    let nanos = u32::try_from(v["nanos"].as_u64().unwrap_or(0)).ok()?;
    Some(Duration::new(v["secs"].as_u64()?, nanos))
}

/// Sends one request on a fresh connection and returns the `Ok` part of the reply.
fn request(req: &Value) -> Result<Value, String> {
    let path = std::env::var_os("NIRI_SOCKET").ok_or("NIRI_SOCKET is not set")?;
    let mut s = UnixStream::connect(path).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(2))).map_err(|e| e.to_string())?;
    s.write_all(format!("{req}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(|e| e.to_string())?;
    let mut reply: Value = serde_json::from_str(&line).map_err(|e| format!("{e}: {}", line.trim()))?;
    match reply.get_mut("Ok") {
        Some(ok) => Ok(ok.take()),
        None => Err(reply.get("Err").map_or_else(|| line.trim().to_string(), Value::to_string)),
    }
}

fn action(a: Value) -> Result<(), String> {
    request(&json!({ "Action": a })).map(drop)
}

/// The wheel's workspace switch, on a short thread.
pub(super) fn workspace_action(a: WorkspaceAction) {
    let a = match a {
        WorkspaceAction::Step { up: true } => json!({ "FocusWorkspaceUp": {} }),
        WorkspaceAction::Step { up: false } => json!({ "FocusWorkspaceDown": {} }),
        WorkspaceAction::Focus { id } => json!({ "FocusWorkspace": { "reference": { "Id": id } } }),
    };
    short("niri-action", move || action(a));
}

/// Focuses the most recently focused window whose app id is one of `names` (a notification's desktop entry and app
/// name, compared without case), on a short thread. Nothing when none matches.
pub(super) fn focus_app(names: Vec<String>) {
    short("niri-focus", move || {
        let windows = request(&json!("Windows"))?;
        match pick_window(&windows["Windows"], &names) {
            Some(id) => action(json!({ "FocusWindow": { "id": id } })),
            None => Ok(()),
        }
    });
}

/// Focuses window `id` (the dock's click), on a short thread.
pub(super) fn focus_window(id: u64) {
    short("niri-focus", move || action(json!({ "FocusWindow": { "id": id } })));
}

/// Launches app `app_id` from its `.desktop` `Exec=` through niri's `Spawn` (never a child of the island), on a short
/// thread.
pub(super) fn launch(app_id: String) {
    short("niri-spawn", move || {
        let argv = super::desktop::exec_argv(&app_id).ok_or_else(|| format!("no Exec= for {app_id}"))?;
        action(json!({ "Spawn": { "command": argv } }))
    });
}

/// Runs `argv` through niri's `Spawn` (never a child of the island), on a short thread.
pub(super) fn spawn_command(argv: Vec<String>) {
    short("niri-spawn", move || action(json!({ "Spawn": { "command": argv } })));
}

/// Runs niri action `a` (its JSON, as `{"ToggleOverview": {}}`) on a short thread named `name`.
pub fn act(name: &str, a: Value) {
    short(name, move || action(a));
}

fn short(name: &str, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let name = name.to_string();
    let label = name.clone();
    let run = move || {
        if let Err(e) = f() {
            eprintln!("rusty-island: {label}: {e}");
        }
    };
    if let Err(e) = std::thread::Builder::new().name(name).spawn(run) {
        eprintln!("rusty-island: no thread: {e}");
    }
}

/// The id of the window of `windows` (niri's `Windows` reply) whose app id is one of `names`, the most recently
/// focused first.
fn pick_window(windows: &Value, names: &[String]) -> Option<u64> {
    let stamp = |w: &Value| (w["focus_timestamp"]["secs"].as_u64().unwrap_or(0), w["focus_timestamp"]["nanos"].as_u64().unwrap_or(0));
    windows
        .as_array()?
        .iter()
        .filter(|w| w["app_id"].as_str().is_some_and(|a| names.iter().any(|n| !n.is_empty() && n.eq_ignore_ascii_case(a))))
        .max_by_key(|w| stamp(w))
        .and_then(|w| w["id"].as_u64())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `niri msg --json event-stream` on the X13s (niri 26.04): the opening burst, then a kitty window opened,
    /// a workspace down and up, and the window closed.
    const CAPTURED: &str = r#"{"WorkspacesChanged":{"workspaces":[{"id":1,"idx":1,"name":null,"output":"eDP-1","is_urgent":false,"is_active":true,"is_focused":true,"active_window_id":null}]}}
{"WindowsChanged":{"windows":[]}}
{"KeyboardLayoutsChanged":{"keyboard_layouts":{"names":["English (US)"],"current_idx":0}}}
{"OverviewOpenedOrClosed":{"is_open":false}}
{"ConfigLoaded":{"failed":false}}
{"CastsChanged":{"casts":[]}}
{"WorkspacesChanged":{"workspaces":[{"id":1,"idx":1,"name":null,"output":"eDP-1","is_urgent":false,"is_active":true,"is_focused":true,"active_window_id":2},{"id":2,"idx":2,"name":null,"output":"eDP-1","is_urgent":false,"is_active":false,"is_focused":false,"active_window_id":null}]}}
{"WindowOpenedOrChanged":{"window":{"id":2,"title":"ri-b-test","app_id":"kitty","pid":121293,"workspace_id":1,"is_focused":true,"is_floating":false,"is_urgent":false,"layout":{"pos_in_scrolling_layout":[1,1],"tile_size":[750.4,936.0],"window_size":[750,936],"tile_pos_in_workspace_view":null,"window_offset_in_tile":[0.0,0.0]},"focus_timestamp":{"secs":34228,"nanos":260415944}}}}
{"WorkspaceActivated":{"id":2,"focused":true}}
{"WindowFocusChanged":{"id":null}}
{"WorkspaceActivated":{"id":1,"focused":true}}
{"WindowFocusChanged":{"id":2}}
{"WindowFocusTimestampChanged":{"id":2,"focus_timestamp":{"secs":34230,"nanos":108412799}}}
{"WorkspaceActiveWindowChanged":{"workspace_id":1,"active_window_id":null}}
{"WindowClosed":{"id":2}}
{"WindowFocusChanged":{"id":null}}"#;

    fn upper(id: &str) -> String {
        id.to_uppercase()
    }

    /// The fold's state after each captured line.
    fn states() -> Vec<(bool, NiriState)> {
        let mut f = Fold::default();
        CAPTURED.lines().map(|l| (f.event(&serde_json::from_str(l).unwrap()), f.state(upper))).collect()
    }

    fn active(s: &NiriState) -> Vec<(u64, bool, bool)> {
        s.workspaces.iter().map(|w| (w.id, w.is_active, w.is_focused)).collect()
    }

    #[test]
    fn the_captured_stream_folds_into_workspaces_and_the_focused_window() {
        let s = states();
        let followed: Vec<bool> = s.iter().map(|(f, _)| *f).collect();
        assert_eq!(followed, [true, true, false, false, false, false, true, true, true, true, true, true, true, false, true, true]);
        let first = &s[0].1;
        assert_eq!(first.workspaces, vec![NiriWorkspace { id: 1, idx: 1, name: None, output: Some("eDP-1".into()), is_active: true, is_focused: true }]);
        assert_eq!((first.app.as_str(), first.title.as_str()), ("", ""));
        let opened = &s[7].1;
        assert_eq!((opened.app.as_str(), opened.title.as_str(), opened.app_id.as_str()), ("KITTY", "ri-b-test", "kitty"));
        assert_eq!(active(&s[8].1), vec![(1, false, false), (2, true, true)], "workspace down");
        assert_eq!(s[9].1.app, "", "an empty workspace has no focused window");
        assert_eq!(active(&s[10].1), vec![(1, true, true), (2, false, false)], "and up again");
        assert_eq!(s[11].1.title, "ri-b-test");
        assert_eq!(s[14].1.app, "", "closed");
        assert_eq!(s[15].1, s[14].1);
    }

    #[test]
    fn the_captured_stream_folds_into_the_docks_windows_with_their_focus_times() {
        let mut f = Fold::default();
        let windows: Vec<(Vec<NiriWindow>, Option<u64>)> = CAPTURED
            .lines()
            .map(|l| {
                f.event(&serde_json::from_str(l).unwrap());
                (f.windows(), f.focused)
            })
            .collect();
        let kitty = |secs, nanos| NiriWindow { id: 2, app_id: "kitty".into(), workspace_id: Some(1), focus_ts: Some(Duration::new(secs, nanos)) };
        assert_eq!(windows[6], (vec![], None));
        assert_eq!(windows[7], (vec![kitty(34228, 260_415_944)], Some(2)), "opened, focused");
        assert_eq!(windows[9], (vec![kitty(34228, 260_415_944)], None), "an empty workspace");
        assert_eq!(windows[11], (vec![kitty(34228, 260_415_944)], Some(2)), "focused again, the time not yet");
        assert_eq!(windows[12], (vec![kitty(34230, 108_412_799)], Some(2)), "WindowFocusTimestampChanged");
        assert_eq!(windows[13], windows[12], "WorkspaceActiveWindowChanged is not followed");
        assert_eq!(windows[14], (vec![], None), "closed");
        assert!(!f.event(&json!({"WindowFocusTimestampChanged": {"id": 99, "focus_timestamp": {"secs": 1, "nanos": 0}}})), "unknown window");
    }

    #[test]
    fn a_title_change_leaves_the_docks_windows_alone() {
        let mut f = Fold::default();
        f.event(&json!({"WindowsChanged": {"windows": [{"id": 3, "title": "a", "app_id": "kitty", "workspace_id": 1, "is_focused": true, "focus_timestamp": null}]}}));
        let before = f.windows();
        assert_eq!(before, vec![NiriWindow { id: 3, app_id: "kitty".into(), workspace_id: Some(1), focus_ts: None }]);
        f.event(&json!({"WindowOpenedOrChanged": {"window": {"id": 3, "title": "b", "app_id": "kitty", "workspace_id": 1, "is_focused": true, "focus_timestamp": null}}}));
        assert_eq!(f.windows(), before);
        f.event(&json!({"WindowOpenedOrChanged": {"window": {"id": 3, "title": "b", "app_id": "kitty", "workspace_id": 2, "is_focused": true, "focus_timestamp": null}}}));
        assert_eq!(f.windows()[0].workspace_id, Some(2), "moved to another workspace");
    }

    #[test]
    fn activation_on_another_output_leaves_this_one_alone() {
        let mut f = Fold::default();
        let ws = |id: u64, idx: u64, out: &str, active: bool, focused: bool| json!({"id": id, "idx": idx, "name": null, "output": out, "is_active": active, "is_focused": focused});
        f.event(&json!({"WorkspacesChanged": {"workspaces": [ws(1, 1, "eDP-1", true, true), ws(2, 2, "eDP-1", false, false), ws(3, 1, "HDMI-A-1", true, false), ws(4, 2, "HDMI-A-1", false, false)]}}));
        f.event(&json!({"WorkspaceActivated": {"id": 4, "focused": false}}));
        let s = f.state(upper);
        assert_eq!(active(&s), vec![(1, true, true), (2, false, false), (3, false, false), (4, true, false)]);
        f.event(&json!({"WorkspaceActivated": {"id": 3, "focused": true}}));
        assert_eq!(active(&f.state(upper)), vec![(1, true, false), (2, false, false), (3, true, true), (4, false, false)]);
        assert!(!f.event(&json!({"WorkspaceActivated": {"id": 99, "focused": true}})), "unknown workspace");
    }

    #[test]
    fn windows_without_title_or_app_id_still_count() {
        let mut f = Fold::default();
        f.event(&json!({"WindowsChanged": {"windows": [{"id": 5, "title": null, "app_id": null, "is_focused": true}, {"id": 6, "title": "t", "app_id": "a", "is_focused": false}]}}));
        let s = f.state(upper);
        assert_eq!((s.app.as_str(), s.title.as_str()), ("", ""));
        f.event(&json!({"WindowFocusChanged": {"id": 6}}));
        assert_eq!(f.state(upper).app, "A");
        f.event(&json!({"WindowOpenedOrChanged": {"window": {"id": 6, "title": "t2", "app_id": "a", "is_focused": true}}}));
        assert_eq!((f.windows.len(), f.state(upper).title.as_str()), (2, "t2"));
    }

    #[test]
    fn a_window_is_picked_by_app_id_without_case_the_latest_focused_first() {
        let windows = json!([
            {"id": 1, "app_id": "firefox", "focus_timestamp": {"secs": 10, "nanos": 0}},
            {"id": 2, "app_id": "Firefox", "focus_timestamp": {"secs": 20, "nanos": 5}},
            {"id": 3, "app_id": "kitty", "focus_timestamp": {"secs": 30, "nanos": 0}},
            {"id": 4, "app_id": null}
        ]);
        assert_eq!(pick_window(&windows, &["firefox".into()]), Some(2));
        assert_eq!(pick_window(&windows, &[String::new(), "KITTY".into()]), Some(3));
        assert_eq!(pick_window(&windows, &["".into()]), None);
        assert_eq!(pick_window(&windows, &["slack".into()]), None);
    }
}
