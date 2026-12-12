//! The Linux subcommands: `install --user`, `uninstall --user`, `doctor`, `dismiss`, `clear`, `launcher`, `apps`, `osd`.

use super::{
    desk::{Control, OsdKind},
    fonts, mpris, niri, notify,
};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write as _},
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::Command as Process,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_output::WlOutput, wl_registry::WlRegistry},
};
use zbus::zvariant::{OwnedValue, Value};

pub const USAGE: &str = "usage: rusty-island [--demo]
       rusty-island dismiss | clear          close the newest notification / all of them
       rusty-island launcher                 open or close the launcher (bind it to Win+Space)
       rusty-island apps                     open or close the app drawer (bind it to Win+A)
       rusty-island osd volume|brightness    show the level in the notch
       rusty-island install --user [--force] run at login (systemd) and be the notification server
       rusty-island uninstall --user         undo install
       rusty-island doctor                   check the session (and the bar's sources)";

/// The first line of every file `install` writes: `install` replaces and `uninstall` removes only these.
pub const MARKER: &str = "# Written by `rusty-island install --user`; `rusty-island uninstall --user` removes it.";

const NAME: &str = "org.freedesktop.Notifications";
const UNIT: &str = "rusty-island.service";

/// What the command line asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// The island itself (`--demo`: made-up notifications now and then).
    Run {
        demo: bool,
    },
    Dismiss,
    Clear,
    /// Toggle the running island's launcher.
    Launcher,
    /// Toggle the running island's app drawer.
    Apps,
    /// Show the running island's OSD of this level.
    Osd(OsdKind),
    Install {
        force: bool,
    },
    Uninstall,
    Doctor,
    Help,
}

/// The command for the arguments after the program's name.
pub fn parse<S: AsRef<str>>(args: &[S]) -> Result<Command, String> {
    let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
    let user = |rest: &[&str], force_ok: bool| {
        let mut user = false;
        let mut force = false;
        for a in rest {
            match *a {
                "--user" => user = true,
                "--force" if force_ok => force = true,
                other => return Err(format!("unknown option {other}")),
            }
        }
        if user { Ok(force) } else { Err("only --user is supported: the island runs in your session".into()) }
    };
    match args.as_slice() {
        [] => Ok(Command::Run { demo: false }),
        ["--demo"] => Ok(Command::Run { demo: true }),
        ["dismiss"] => Ok(Command::Dismiss),
        ["clear"] => Ok(Command::Clear),
        ["launcher"] => Ok(Command::Launcher),
        ["apps"] => Ok(Command::Apps),
        ["osd", kind] => OsdKind::parse(kind).map(Command::Osd).ok_or_else(|| format!("no OSD {kind:?}: volume or brightness")),
        ["doctor"] => Ok(Command::Doctor),
        ["install", rest @ ..] => user(rest, true).map(|force| Command::Install { force }),
        ["uninstall", rest @ ..] => user(rest, false).map(|_| Command::Uninstall),
        ["help" | "--help" | "-h"] => Ok(Command::Help),
        _ => Err(format!("unknown arguments: {}", args.join(" "))),
    }
}

/// `~/.config/rusty-island` (or under `$XDG_CONFIG_HOME`).
#[must_use]
pub fn config_dir() -> Option<PathBuf> {
    config_home().map(|d| d.join("rusty-island"))
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

fn xdg(var: &str, default: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| home().map(|h| h.join(default)))
}

fn config_home() -> Option<PathBuf> {
    xdg("XDG_CONFIG_HOME", ".config")
}

/// The two files `install` writes.
fn unit_path() -> Option<PathBuf> {
    config_home().map(|d| d.join("systemd/user").join(UNIT))
}

fn dbus_path() -> Option<PathBuf> {
    xdg("XDG_DATA_HOME", ".local/share").map(|d| d.join("dbus-1/services").join(format!("{NAME}.service")))
}

/// The systemd user unit: started with the graphical session, a D-Bus service for the notification name. Exit 3
/// (another server has the name) is final: restarting would only hit the start limit.
#[must_use]
pub fn unit_file(exe: &Path) -> String {
    format!(
        "{MARKER}
[Unit]
Description=rusty-island: the notch, notifications and music
Documentation=https://github.com/mud-the-developer/rusty-island
PartOf=graphical-session.target
After=graphical-session.target
Requisite=graphical-session.target

[Service]
Type=dbus
BusName={NAME}
ExecStart={}
Restart=on-failure
RestartSec=2
RestartPreventExitStatus=3
Slice=app.slice

[Install]
WantedBy=graphical-session.target
",
        quote(exe, true)
    )
}

/// The D-Bus activation file: a notification sent while the island is down starts its unit.
#[must_use]
pub fn dbus_file(exe: &Path) -> String {
    format!(
        "{MARKER}
[D-BUS Service]
Name={NAME}
Exec={}
SystemdService={UNIT}
",
        quote(exe, false)
    )
}

/// A path as one word of a command line in a unit (`systemd`: `%` and `$` are its own syntax) or a D-Bus service file.
fn quote(path: &Path, systemd: bool) -> String {
    let s = path.to_string_lossy();
    let plain = s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+@=,~".contains(c));
    let mut out = String::with_capacity(s.len() + 2);
    if !plain {
        out.push('"');
    }
    for c in s.chars() {
        match c {
            '"' | '\\' if !plain => {
                out.push('\\');
                out.push(c);
            }
            '%' | '$' if systemd => {
                out.push(c);
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    if !plain {
        out.push('"');
    }
    out
}

/// What `install` does with a file that may be there already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    Create,
    /// Already as it should be.
    Keep,
    /// An older one of ours (or `--force`).
    Replace,
    /// Someone else's: left alone without `--force`.
    Refuse,
}

#[must_use]
pub fn decide(existing: Option<&str>, new: &str, force: bool) -> Write {
    match existing {
        None => Write::Create,
        Some(old) if old == new => Write::Keep,
        Some(old) if ours(old) || force => Write::Replace,
        Some(_) => Write::Refuse,
    }
}

/// Whether `install` wrote this file.
#[must_use]
pub fn ours(text: &str) -> bool {
    text.lines().next() == Some(MARKER)
}

/// A binary in a cargo `target/` directory: `cargo clean` or the next build pulls it from under the unit.
#[must_use]
pub fn in_target(exe: &Path) -> bool {
    exe.components().any(|c| c.as_os_str() == "target")
}

/// Whether niri's config starts mako itself (`spawn-at-startup "mako"`): that one is not systemd's to stop.
#[must_use]
pub fn spawns_mako(kdl: &str) -> bool {
    kdl.lines().any(|line| {
        let line = line.split("//").next().unwrap_or_default().trim();
        let Some(rest) = line.strip_prefix("spawn-at-startup").or_else(|| line.strip_prefix("spawn-sh-at-startup")) else { return false };
        let program = rest.trim().trim_start_matches('"').split(['"', ' ']).next().unwrap_or_default();
        program == "mako" || program.ends_with("/mako")
    })
}

/// The session variables the island needs that `systemctl --user show-environment` lacks.
#[must_use]
pub fn missing_env(show_environment: &str) -> Vec<&'static str> {
    ["WAYLAND_DISPLAY", "NIRI_SOCKET"]
        .into_iter()
        .filter(|v| !show_environment.lines().any(|l| l.strip_prefix(v).is_some_and(|rest| rest.starts_with('='))))
        .collect()
}

/// The directories dbus-broker reads activation files from, first wins: the runtime dir, `$XDG_DATA_HOME`, then
/// `$XDG_DATA_DIRS`.
fn activation_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).into_iter().collect();
    dirs.extend(xdg("XDG_DATA_HOME", ".local/share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(data_dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
    dirs.into_iter().map(|d| d.join("dbus-1/services")).collect()
}

/// The activation file the bus uses for `name`: the first in `dirs` (in order, files by name) that declares it.
#[must_use]
pub fn active_activation(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().find_map(|d| {
        let mut files: Vec<PathBuf> =
            fs::read_dir(d).ok()?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "service")).collect();
        files.sort();
        files.into_iter().find(|f| fs::read_to_string(f).is_ok_and(|t| t.lines().any(|l| l.trim().strip_prefix("Name=").is_some_and(|n| n.trim() == name))))
    })
}

/// `rusty-island dismiss` / `clear` / `launcher` / `osd`.
#[must_use]
pub fn control(c: Control) -> i32 {
    match notify::control(c) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("rusty-island: the island did not answer (is it running?): {e}");
            1
        }
    }
}

fn systemctl(args: &[&str]) -> Result<String, String> {
    let out = Process::new("systemctl").arg("--user").args(args).output().map_err(|e| format!("systemctl: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if out.status.success() { Ok(text) } else { Err(format!("systemctl --user {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim())) }
}

/// `systemctl --user is-active` / `is-enabled`: the state word, whatever the exit code says.
fn unit_state(query: &str, unit: &str) -> String {
    Process::new("systemctl")
        .args(["--user", query, unit])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|e| format!("unknown ({e})"))
}

fn bus() -> Result<zbus::blocking::Connection, String> {
    zbus::blocking::Connection::session().map_err(|e| e.to_string())
}

/// The pid holding `name` on the session bus `conn` (None: nobody).
fn holder(conn: &zbus::blocking::Connection, name: &str) -> Result<Option<u32>, String> {
    let dbus = zbus::blocking::fdo::DBusProxy::new(conn).map_err(|e| e.to_string())?;
    let name = zbus::names::BusName::try_from(name).map_err(|e| e.to_string())?;
    if !dbus.name_has_owner(name.clone()).map_err(|e| e.to_string())? {
        return Ok(None);
    }
    dbus.get_connection_unix_process_id(name).map(Some).map_err(|e| e.to_string())
}

/// The process's name, as `ps` shows it.
fn comm(pid: u32) -> String {
    fs::read_to_string(format!("/proc/{pid}/comm")).map_or_else(|_| "?".into(), |c| c.trim().to_owned())
}

fn reload_bus() -> Result<(), String> {
    let conn = bus()?;
    let dbus = zbus::blocking::fdo::DBusProxy::new(&conn).map_err(|e| e.to_string())?;
    dbus.reload_config().map_err(|e| e.to_string())
}

fn niri_config() -> Option<String> {
    std::env::var_os("NIRI_CONFIG").map(PathBuf::from).or_else(|| config_home().map(|d| d.join("niri/config.kdl"))).and_then(|p| fs::read_to_string(p).ok())
}

/// The session checks `install` and `doctor` share: (problem, what to do).
fn session_warnings() -> Vec<String> {
    let mut out = Vec::new();
    if niri_config().is_some_and(|k| spawns_mako(&k)) {
        out.push("niri's config has spawn-at-startup \"mako\": remove it, or mako takes the notification name at login".into());
    }
    let target = unit_state("is-active", "graphical-session.target");
    if target != "active" {
        out.push(format!("graphical-session.target is {target}: start niri through niri-session (or niri.service) so the unit starts with it"));
    }
    match systemctl(&["show-environment"]) {
        Ok(env) => {
            let missing = missing_env(&env);
            if !missing.is_empty() {
                out.push(format!("the systemd user environment lacks {}: niri-session imports them", missing.join(" and ")));
            }
        }
        Err(e) => out.push(e),
    }
    out
}

/// `rusty-island install --user`: the unit and the activation file for this binary, then mako out and the island in.
#[must_use]
pub fn install(force: bool) -> i32 {
    let exe = match std::env::current_exe().and_then(fs::canonicalize) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("rusty-island: where is this binary? {e}");
            return 1;
        }
    };
    if in_target(&exe) {
        println!("warn  {} is a build in target/: `cargo install --path app` puts it in ~/.cargo/bin, out of cargo clean's way", exe.display());
    }
    let (Some(unit), Some(dbus)) = (unit_path(), dbus_path()) else {
        eprintln!("rusty-island: no $HOME");
        return 1;
    };
    let files = [(unit, unit_file(&exe)), (dbus, dbus_file(&exe))];
    let plans: Vec<Write> = files.iter().map(|(p, text)| decide(fs::read_to_string(p).ok().as_deref(), text, force)).collect();
    let mut refused = false;
    for ((path, _), w) in files.iter().zip(&plans) {
        if *w == Write::Refuse {
            eprintln!("rusty-island: {} was not written by rusty-island; --force replaces it", path.display());
            refused = true;
        }
    }
    if refused {
        return 1;
    }
    for ((path, text), w) in files.iter().zip(&plans) {
        if *w == Write::Keep {
            println!("ok    {} is up to date", path.display());
            continue;
        }
        if let Err(e) = path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(path, text)) {
            eprintln!("rusty-island: {}: {e}", path.display());
            return 1;
        }
        println!("ok    wrote {}", path.display());
    }
    let mut failed = false;
    let mut step = |what: &str, r: Result<String, String>| match r {
        Ok(_) => println!("ok    {what}"),
        Err(e) => {
            println!("fail  {what}: {e}");
            failed = true;
        }
    };
    step("systemctl --user daemon-reload", systemctl(&["daemon-reload"]));
    step("the session bus reloaded its activation files", reload_bus().map(|()| String::new()));
    if unit_state("is-active", "mako.service") == "active" {
        step("stopped mako.service", systemctl(&["stop", "mako.service"]));
    }
    if plans[0] == Write::Replace {
        step("restarted rusty-island.service if it ran", systemctl(&["try-restart", UNIT]));
    }
    step("enabled and started rusty-island.service", systemctl(&["enable", "--now", UNIT]));
    match owner_after_start() {
        Ok(line) => println!("ok    {line}"),
        Err(line) => {
            println!("fail  {line}");
            failed = true;
        }
    }
    for w in session_warnings() {
        println!("warn  {w}");
    }
    i32::from(failed)
}

/// Who holds the notification name once the unit started: the unit's process, or (Err) who else.
fn owner_after_start() -> Result<String, String> {
    let conn = bus()?;
    let main_pid = || systemctl(&["show", "-p", "MainPID", "--value", UNIT]).ok().and_then(|p| p.parse::<u32>().ok()).filter(|p| *p != 0);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let held = holder(&conn, NAME)?;
        match (held, main_pid()) {
            (Some(pid), Some(main)) if pid == main => return Ok(format!("{NAME} is the island's (pid {pid})")),
            (Some(pid), _) if Instant::now() >= until => {
                return Err(format!("{NAME} is held by pid {pid} ({}): stop it (`kill {pid}`), then `systemctl --user restart {UNIT}`", comm(pid)));
            }
            (None, _) if Instant::now() >= until => return Err(format!("nobody holds {NAME}: see `journalctl --user -u {UNIT}`")),
            _ => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// `rusty-island uninstall --user`: stops and disables the unit and removes the files `install` wrote.
#[must_use]
pub fn uninstall() -> i32 {
    let mut failed = false;
    match systemctl(&["disable", "--now", UNIT]) {
        Ok(_) => println!("ok    stopped and disabled {UNIT}"),
        Err(e) => println!("warn  {e}"),
    }
    for path in [unit_path(), dbus_path()].into_iter().flatten() {
        match fs::read_to_string(&path) {
            Ok(text) if ours(&text) => match fs::remove_file(&path) {
                Ok(()) => println!("ok    removed {}", path.display()),
                Err(e) => {
                    println!("fail  {}: {e}", path.display());
                    failed = true;
                }
            },
            Ok(_) => println!("warn  left {} alone: rusty-island did not write it", path.display()),
            Err(_) => println!("ok    {} is not there", path.display()),
        }
    }
    for (what, r) in
        [("systemctl --user daemon-reload", systemctl(&["daemon-reload"]).map(|_| ())), ("the session bus reloaded its activation files", reload_bus())]
    {
        match r {
            Ok(()) => println!("ok    {what}"),
            Err(e) => {
                println!("fail  {what}: {e}");
                failed = true;
            }
        }
    }
    println!("      the next notification starts the system's notification server (mako) through D-Bus");
    i32::from(failed)
}

/// One doctor line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Default)]
struct Doctor {
    failed: bool,
}

impl Doctor {
    fn say(&mut self, level: Level, what: &str, detail: impl std::fmt::Display) {
        let tag = match level {
            Level::Ok => "ok  ",
            Level::Warn => "warn",
            Level::Fail => {
                self.failed = true;
                "fail"
            }
        };
        println!("{tag}  {what}: {detail}");
    }
}

/// The outputs as Wayland names them, for `doctor`.
#[derive(Default)]
struct Probe {
    outputs: Vec<(String, i32)>,
}

impl Dispatch<WlRegistry, GlobalListContents> for Probe {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as wayland_client::Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlOutput, usize> for Probe {
    fn event(probe: &mut Self, _: &WlOutput, e: <WlOutput as wayland_client::Proxy>::Event, i: &usize, _: &Connection, _: &QueueHandle<Self>) {
        use wayland_client::protocol::wl_output::Event;
        match e {
            Event::Name { name } => probe.outputs[*i].0 = name,
            Event::Scale { factor } => probe.outputs[*i].1 = factor,
            _ => {}
        }
    }
}

/// `rusty-island doctor`: one line per check; exit 1 when one failed.
#[must_use]
pub fn doctor() -> i32 {
    let mut d = Doctor::default();
    let config = check_config(&mut d);
    check_wayland(&mut d, config.as_ref().and_then(|c| c.island.output.as_deref()));
    match niri::version() {
        Ok(v) => d.say(Level::Ok, "niri", v),
        Err(e) => d.say(Level::Warn, "niri", format!("{e} (no workspaces or focused app without it)")),
    }
    check_bus(&mut d);
    match mpris::players() {
        Ok(p) if p.is_empty() => d.say(Level::Ok, "music players", "none playing now"),
        Ok(p) => d.say(Level::Ok, "music players", p.join(", ")),
        Err(e) => d.say(Level::Warn, "music players", e),
    }
    check_bar(&mut d, config.as_ref());
    let (regular, _) = fonts::resolve(config.as_ref().and_then(|c| c.island.font.as_deref()));
    let found: Vec<String> = regular.iter().filter(|f| f.path.is_file()).map(|f| format!("{} #{}", f.path.display(), f.index)).collect();
    if found.is_empty() {
        d.say(Level::Fail, "fonts", "none found: install noto-fonts and noto-fonts-cjk");
    } else {
        d.say(Level::Ok, "fonts", found.join(", "));
    }
    let (enabled, active) = (unit_state("is-enabled", UNIT), unit_state("is-active", UNIT));
    let level = if enabled == "enabled" && active == "active" { Level::Ok } else { Level::Warn };
    d.say(level, UNIT, format!("{enabled}, {active}{}", if level == Level::Ok { "" } else { " (rusty-island install --user)" }));
    let mako = unit_state("is-active", "mako.service");
    d.say(if mako == "active" { Level::Warn } else { Level::Ok }, "mako.service", mako);
    for w in session_warnings() {
        d.say(Level::Warn, "session", w);
    }
    i32::from(d.failed)
}

fn check_config(d: &mut Doctor) -> Option<island_core::config::Config> {
    let Some(path) = config_dir().map(|c| c.join("config.toml")) else {
        d.say(Level::Warn, "config", "no $HOME: the defaults");
        return Some(island_core::config::Config::default());
    };
    match fs::read_to_string(&path) {
        Err(_) => {
            d.say(Level::Ok, "config", format!("{} is not there: the defaults", path.display()));
            Some(island_core::config::Config::default())
        }
        Ok(text) => match island_core::config::Config::parse(&text) {
            Ok(c) => {
                d.say(Level::Ok, "config", path.display());
                Some(c)
            }
            Err(e) => {
                d.say(Level::Fail, "config", format!("{}: {e}", path.display()));
                None
            }
        },
    }
}

fn check_wayland(d: &mut Doctor, want: Option<&str>) {
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    if display.is_empty() {
        d.say(Level::Fail, "wayland", "WAYLAND_DISPLAY is not set: run this in the niri session");
        return;
    }
    let probe = Connection::connect_to_env().map_err(|e| e.to_string()).and_then(|conn| {
        let (globals, mut queue) = registry_queue_init::<Probe>(&conn).map_err(|e| e.to_string())?;
        let list = globals.contents().clone_list();
        let mut probe = Probe::default();
        for g in list.iter().filter(|g| g.interface == "wl_output") {
            probe.outputs.push((String::new(), 1));
            let _: WlOutput = globals.registry().bind(g.name, g.version.min(4), &queue.handle(), probe.outputs.len() - 1);
        }
        queue.roundtrip(&mut probe).map_err(|e| e.to_string())?;
        Ok((list.into_iter().map(|g| g.interface).collect::<Vec<_>>(), probe))
    });
    let (interfaces, probe) = match probe {
        Ok(p) => p,
        Err(e) => {
            d.say(Level::Fail, "wayland", format!("{display}: {e}"));
            return;
        }
    };
    d.say(Level::Ok, "wayland", format!("connected to {display}"));
    let has = |i: &str| interfaces.iter().any(|g| g == i);
    if has("zwlr_layer_shell_v1") {
        d.say(Level::Ok, "layer shell", "zwlr_layer_shell_v1");
    } else {
        d.say(Level::Fail, "layer shell", "the compositor has no zwlr_layer_shell_v1");
    }
    if has("wp_fractional_scale_manager_v1") && has("wp_viewporter") {
        d.say(Level::Ok, "scaling", "fractional scale and viewporter");
    } else {
        d.say(Level::Warn, "scaling", "no fractional scale or viewporter: whole-number scales only, 125 % is upscaled");
    }
    for (i, what) in [("wp_cursor_shape_manager_v1", "cursor shape"), ("xdg_activation_v1", "activation (raising a notification's app)")] {
        d.say(if has(i) { Level::Ok } else { Level::Warn }, what, if has(i) { i.to_owned() } else { format!("no {i}") });
    }
    // wl_output's scale is a whole number (2 at 125 %); the island asks for the fractional one per surface
    let names: Vec<String> = probe.outputs.iter().map(|(n, s)| format!("{n} (whole-number scale {s})")).collect();
    match want {
        Some(w) if !probe.outputs.iter().any(|(n, _)| n == w) => {
            d.say(Level::Warn, "outputs", format!("{}; island.output = {w:?} is not one of them, the first one is used", names.join(", ")));
        }
        _ if names.is_empty() => d.say(Level::Warn, "outputs", "none"),
        _ => d.say(Level::Ok, "outputs", names.join(", ")),
    }
}

fn check_bus(d: &mut Doctor) {
    let conn = match bus() {
        Ok(c) => c,
        Err(e) => {
            d.say(Level::Fail, "session bus", e);
            return;
        }
    };
    d.say(Level::Ok, "session bus", std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_else(|_| "connected".into()));
    let owner = notify::owner();
    match (owner, holder(&conn, NAME)) {
        (Ok(Some(owner)), Ok(Some(pid))) => {
            let name = comm(pid);
            let level = if name == "rusty-island" { Level::Ok } else { Level::Warn };
            d.say(level, NAME, owner);
        }
        (Ok(None), _) | (_, Ok(None)) => d.say(Level::Warn, NAME, "nobody: the next notification starts the activation file's server"),
        (Err(e), _) | (_, Err(e)) => d.say(Level::Fail, NAME, e),
    }
    match active_activation(&activation_dirs(), NAME) {
        Some(p) => {
            let mine = fs::read_to_string(&p).is_ok_and(|t| ours(&t));
            let level = if mine { Level::Ok } else { Level::Warn };
            d.say(level, "activation", format!("{}{}", p.display(), if mine { "" } else { " (not the island's: rusty-island install --user)" }));
        }
        None => d.say(Level::Warn, "activation", format!("no file names {NAME}: nothing starts on a notification")),
    }
}

/// The bar's sources (with `[bar] enabled`): UPower, NetworkManager, pactl / wpctl, fcitx5, who owns the tray's
/// watcher name, and the UE dashboard. A missing one only hides its item: warnings, never failures.
fn check_bar(d: &mut Doctor, config: Option<&island_core::config::Config>) {
    let defaults = island_core::config::Config::default();
    let config = config.unwrap_or(&defaults);
    if !config.bar.enabled {
        d.say(Level::Ok, "bar", "off ([bar] enabled = false)");
        return;
    }
    match zbus::blocking::connection::Builder::system().and_then(|b| b.method_timeout(Duration::from_secs(3)).build()) {
        Ok(sys) => {
            check_battery(d, &sys);
            check_wifi(d, &sys);
        }
        Err(e) => d.say(Level::Warn, "system bus", format!("{e} (no battery or Wi-Fi item)")),
    }
    check_volume(d);
    // the session bus's own failure is reported above
    if let Ok(conn) = bus() {
        check_fcitx(d, &conn);
        check_watcher(d, &conn);
    }
    check_ue(d, &config.ue.url);
}

/// `GetAll` of `iface` on `dest` `path`.
fn props(conn: &zbus::blocking::Connection, dest: &str, path: &str, iface: &str) -> Result<HashMap<String, OwnedValue>, String> {
    conn.call_method(Some(dest), path, Some("org.freedesktop.DBus.Properties"), "GetAll", &iface)
        .and_then(|m| m.body().deserialize())
        .map_err(|e| e.to_string())
}

/// Property `name` of `props`, out of its variants.
fn prop<'a>(props: &'a HashMap<String, OwnedValue>, name: &str) -> Option<&'a Value<'static>> {
    let mut v: &Value = props.get(name)?;
    while let Value::Value(inner) = v {
        v = inner;
    }
    Some(v)
}

fn check_battery(d: &mut Doctor, sys: &zbus::blocking::Connection) {
    let p = match props(sys, "org.freedesktop.UPower", "/org/freedesktop/UPower/devices/DisplayDevice", "org.freedesktop.UPower.Device") {
        Ok(p) => p,
        Err(e) => return d.say(Level::Warn, "battery", format!("UPower: {e} (the item is hidden)")),
    };
    if !matches!(prop(&p, "IsPresent"), Some(Value::Bool(true))) {
        return d.say(Level::Ok, "battery", "UPower: no battery (the item is hidden)");
    }
    let pct = match prop(&p, "Percentage") {
        Some(Value::F64(f)) => *f,
        _ => 0.0,
    };
    let state = match prop(&p, "State") {
        Some(Value::U32(1)) => "charging",
        Some(Value::U32(2)) => "discharging",
        Some(Value::U32(3)) => "empty",
        Some(Value::U32(4)) => "fully charged",
        Some(Value::U32(5)) => "pending charge",
        Some(Value::U32(6)) => "pending discharge",
        _ => "state unknown",
    };
    d.say(Level::Ok, "battery", format!("UPower: {pct:.0} %, {state}"));
}

fn check_wifi(d: &mut Doctor, sys: &zbus::blocking::Connection) {
    const NM: &str = "org.freedesktop.NetworkManager";
    const PATH: &str = "/org/freedesktop/NetworkManager";
    let version = match props(sys, NM, PATH, NM) {
        Ok(p) => match prop(&p, "Version") {
            Some(Value::Str(v)) => v.to_string(),
            _ => "?".into(),
        },
        Err(e) => return d.say(Level::Warn, "Wi-Fi", format!("NetworkManager: {e} (the item is hidden)")),
    };
    let devices: Vec<zbus::zvariant::OwnedObjectPath> =
        sys.call_method(Some(NM), PATH, Some(NM), "GetDevices", &()).and_then(|m| m.body().deserialize()).unwrap_or_default();
    // R9: the Wi-Fi device (DeviceType 2) and its access point, whatever the primary connection is
    let wifi = devices
        .iter()
        .find(|dev| props(sys, NM, dev.as_str(), "org.freedesktop.NetworkManager.Device").is_ok_and(|p| matches!(prop(&p, "DeviceType"), Some(Value::U32(2)))));
    let link = match wifi {
        None => "no Wi-Fi device (the item is hidden)".to_owned(),
        Some(dev) => {
            let ap = props(sys, NM, dev.as_str(), "org.freedesktop.NetworkManager.Device.Wireless").ok().and_then(|p| match prop(&p, "ActiveAccessPoint") {
                Some(Value::ObjectPath(ap)) if ap.as_str() != "/" => Some(ap.to_string()),
                _ => None,
            });
            match ap.map(|ap| props(sys, NM, &ap, "org.freedesktop.NetworkManager.AccessPoint")) {
                None => "offline (no access point)".to_owned(),
                Some(Err(e)) => format!("the access point: {e}"),
                Some(Ok(p)) => {
                    let ssid: Vec<u8> = match prop(&p, "Ssid") {
                        Some(Value::Array(a)) => a.inner().iter().filter_map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect(),
                        _ => Vec::new(),
                    };
                    let strength = match prop(&p, "Strength") {
                        Some(Value::U8(s)) => *s,
                        _ => 0,
                    };
                    format!("{} at {strength} %", String::from_utf8_lossy(&ssid))
                }
            }
        }
    };
    d.say(Level::Ok, "Wi-Fi", format!("NetworkManager {version}: {link}"));
}

fn check_volume(d: &mut Doctor) {
    let run = |cmd: &str, args: &[&str]| -> Result<String, String> {
        let o = Process::new(cmd).args(args).env("LC_ALL", "C").output().map_err(|e| format!("{cmd}: {e}"))?;
        if o.status.success() {
            Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
        } else {
            Err(format!("{cmd} {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim()))
        }
    };
    let server = run("pactl", &["info"]).map(|i| i.lines().find_map(|l| l.strip_prefix("Server Name: ")).unwrap_or("?").to_owned());
    let volume = run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]);
    match (server, volume) {
        (Ok(server), Ok(volume)) => d.say(Level::Ok, "volume", format!("{volume} (pactl: {server})")),
        (Err(e), _) | (_, Err(e)) => d.say(Level::Warn, "volume", format!("{e} (the item is hidden; pipewire-pulse and wireplumber give pactl and wpctl)")),
    }
}

fn check_fcitx(d: &mut Doctor, conn: &zbus::blocking::Connection) {
    let im = conn
        .call_method(Some("org.fcitx.Fcitx5"), "/controller", Some("org.fcitx.Fcitx.Controller1"), "CurrentInputMethod", &())
        .and_then(|m| m.body().deserialize::<String>());
    match im {
        Ok(im) => d.say(Level::Ok, "fcitx5", format!("{im} (the bar shows {})", if im == "hangul" { "한" } else { "EN" })),
        Err(e) => d.say(Level::Warn, "fcitx5", format!("{e} (the 한/EN item is hidden)")),
    }
}

fn check_watcher(d: &mut Doctor, conn: &zbus::blocking::Connection) {
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    match holder(conn, WATCHER) {
        Ok(None) => d.say(Level::Ok, "tray", format!("nobody owns {WATCHER}: the island takes it when it starts")),
        Ok(Some(pid)) => {
            let who = comm(pid);
            let items = props(conn, WATCHER, "/StatusNotifierWatcher", WATCHER).ok().and_then(|p| match prop(&p, "RegisteredStatusNotifierItems") {
                Some(Value::Array(a)) => Some(format!(", {} items", a.len())),
                _ => None,
            });
            let items = items.unwrap_or_default();
            if who == "rusty-island" {
                d.say(Level::Ok, "tray", format!("{WATCHER}: rusty-island (pid {pid}){items}"));
            } else {
                d.say(Level::Warn, "tray", format!("{WATCHER} is {who}'s (pid {pid}){items}: the island shows no tray"));
            }
        }
        Err(e) => d.say(Level::Warn, "tray", e),
    }
}

/// The most of a `/data` reply the bar's reader takes, as here.
const UE_CAP: u64 = 256 * 1024;

fn check_ue(d: &mut Doctor, url: &str) {
    if url.is_empty() {
        return d.say(Level::Ok, "UE dashboard", "off ([ue] url is empty)");
    }
    match ue_fetch(url).and_then(|reply| ue_status(&reply).map(|s| (s, reply.len()))) {
        Ok((None, n)) => d.say(Level::Ok, "UE dashboard", format!("{url}: idle, status empty (the item is hidden); {n} bytes")),
        Ok((Some(fields), n)) => d.say(Level::Ok, "UE dashboard", format!("{url}: {fields} status fields; {n} bytes of {} KiB", UE_CAP / 1024)),
        Err(e) => d.say(Level::Warn, "UE dashboard", format!("{url}: {e} (the item is hidden)")),
    }
}

/// The whole HTTP/1.1 reply to `GET <url>/data` (1 s timeouts, at most [`UE_CAP`]).
fn ue_fetch(url: &str) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("http://").ok_or("only http:// URLs")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = path.trim_end_matches('/');
    let target = if host.contains(':') { host.to_owned() } else { format!("{host}:80") };
    let addr = target.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let wait = Some(Duration::from_secs(1));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).map_err(|e| e.to_string())?;
    s.set_read_timeout(wait).and_then(|()| s.set_write_timeout(wait)).map_err(|e| e.to_string())?;
    let path = if path.is_empty() { String::new() } else { format!("/{path}") };
    s.write_all(format!("GET {path}/data HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut reply = Vec::new();
    s.take(UE_CAP + 1).read_to_end(&mut reply).map_err(|e| e.to_string())?;
    if reply.len() as u64 > UE_CAP {
        return Err(format!("/data is over {} KiB", UE_CAP / 1024));
    }
    Ok(reply)
}

/// The dashboard's `status` in an HTTP reply to `GET /data`: None when it is empty (no log collection runs), else
/// how many fields it has.
fn ue_status(reply: &[u8]) -> Result<Option<usize>, String> {
    let split = reply.windows(4).position(|w| w == b"\r\n\r\n").ok_or("not an HTTP reply")?;
    let head = String::from_utf8_lossy(&reply[..split]);
    let status = head.lines().next().unwrap_or_default();
    if status.split(' ').nth(1) != Some("200") {
        return Err(format!("answered {status:?}"));
    }
    let data: serde_json::Value = serde_json::from_slice(&reply[split + 4..]).map_err(|e| format!("/data is not JSON: {e}"))?;
    match data.get("status") {
        Some(serde_json::Value::Object(m)) => Ok((!m.is_empty()).then_some(m.len())),
        _ => Err("/data has no status object".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_pick_a_command() {
        let p = |a: &[&str]| parse(a);
        assert_eq!(p(&[]), Ok(Command::Run { demo: false }));
        assert_eq!(p(&["--demo"]), Ok(Command::Run { demo: true }));
        assert_eq!(p(&["dismiss"]), Ok(Command::Dismiss));
        assert_eq!(p(&["clear"]), Ok(Command::Clear));
        assert_eq!(p(&["launcher"]), Ok(Command::Launcher));
        assert_eq!(p(&["apps"]), Ok(Command::Apps));
        assert!(p(&["apps", "now"]).is_err());
        assert_eq!(p(&["osd", "volume"]), Ok(Command::Osd(OsdKind::Volume)));
        assert_eq!(p(&["osd", "brightness"]), Ok(Command::Osd(OsdKind::Brightness)));
        assert!(p(&["osd", "mic"]).is_err());
        assert!(p(&["osd"]).is_err());
        assert_eq!(p(&["doctor"]), Ok(Command::Doctor));
        assert_eq!(p(&["install", "--user"]), Ok(Command::Install { force: false }));
        assert_eq!(p(&["install", "--force", "--user"]), Ok(Command::Install { force: true }));
        assert_eq!(p(&["uninstall", "--user"]), Ok(Command::Uninstall));
        assert!(p(&["install"]).is_err(), "system-wide is not a thing");
        assert!(p(&["uninstall", "--user", "--force"]).is_err());
        assert!(p(&["dismiss", "now"]).is_err());
        assert!(p(&["--dmeo"]).is_err());
    }

    #[test]
    fn the_unit_is_a_dbus_service_of_the_graphical_session() {
        let u = unit_file(Path::new("/home/u/.cargo/bin/rusty-island"));
        assert!(ours(&u));
        for line in [
            "PartOf=graphical-session.target",
            "After=graphical-session.target",
            "Requisite=graphical-session.target",
            "Type=dbus",
            "BusName=org.freedesktop.Notifications",
            "ExecStart=/home/u/.cargo/bin/rusty-island",
            "Restart=on-failure",
            "RestartSec=2",
            "RestartPreventExitStatus=3",
            "Slice=app.slice",
            "WantedBy=graphical-session.target",
        ] {
            assert!(u.lines().any(|l| l == line), "{line} in\n{u}");
        }
        let unit_at = |s: &str| u.lines().position(|l| l == s).unwrap();
        assert!(unit_at("[Unit]") < unit_at("[Service]") && unit_at("[Service]") < unit_at("[Install]"));
    }

    #[test]
    fn the_activation_file_starts_the_unit() {
        let f = dbus_file(Path::new("/usr/bin/rusty-island"));
        assert!(ours(&f));
        assert_eq!(
            f.lines().skip(1).collect::<Vec<_>>(),
            ["[D-BUS Service]", "Name=org.freedesktop.Notifications", "Exec=/usr/bin/rusty-island", "SystemdService=rusty-island.service"]
        );
    }

    #[test]
    fn odd_paths_are_quoted() {
        assert_eq!(quote(Path::new("/home/u/my apps/rusty-island"), true), "\"/home/u/my apps/rusty-island\"");
        assert_eq!(quote(Path::new("/opt/100%/ri"), true), "\"/opt/100%%/ri\"");
        assert_eq!(quote(Path::new("/opt/100%/ri"), false), "\"/opt/100%/ri\"");
        assert_eq!(quote(Path::new("/a\"b"), false), "\"/a\\\"b\"");
    }

    #[test]
    fn only_our_files_are_replaced_without_force() {
        let new = unit_file(Path::new("/a"));
        let older = unit_file(Path::new("/b"));
        assert_eq!(decide(None, &new, false), Write::Create);
        assert_eq!(decide(Some(&new), &new, false), Write::Keep);
        assert_eq!(decide(Some(&older), &new, false), Write::Replace);
        assert_eq!(decide(Some("[Unit]\nDescription=mine\n"), &new, false), Write::Refuse);
        assert_eq!(decide(Some("[Unit]\nDescription=mine\n"), &new, true), Write::Replace);
        assert!(!ours(&format!("# note\n{MARKER}\n")), "the marker is the first line");
    }

    #[test]
    fn builds_in_target_are_noticed() {
        assert!(in_target(Path::new("/home/u/src/rusty-island/target/release/rusty-island")));
        assert!(!in_target(Path::new("/home/u/.cargo/bin/rusty-island")));
        assert!(!in_target(Path::new("/home/u/targets/rusty-island")));
    }

    #[test]
    fn mako_started_by_niri_is_found() {
        assert!(spawns_mako("spawn-at-startup \"waybar\"\nspawn-at-startup \"mako\"\n"));
        assert!(spawns_mako("  spawn-at-startup \"/usr/bin/mako\" \"--config\" \"x\""));
        assert!(spawns_mako("spawn-sh-at-startup \"mako --config x\""));
        assert!(!spawns_mako("// spawn-at-startup \"mako\""));
        assert!(!spawns_mako("/-spawn-at-startup \"mako\""));
        assert!(!spawns_mako("spawn-at-startup \"makoctl-helper\""));
        assert!(!spawns_mako("binds { Mod+N { spawn \"makoctl\" \"dismiss\"; } }"));
    }

    #[test]
    fn the_session_environment_needs_wayland_and_niri() {
        assert_eq!(missing_env("HOME=/h\nWAYLAND_DISPLAY=wayland-1\nNIRI_SOCKET=/run/n.sock\n"), Vec::<&str>::new());
        assert_eq!(missing_env("HOME=/h\nWAYLAND_DISPLAY_X=1\n"), ["WAYLAND_DISPLAY", "NIRI_SOCKET"]);
    }

    #[test]
    fn the_first_directory_naming_the_service_wins() {
        let root = std::env::temp_dir().join(format!("ri-activation-{}", std::process::id()));
        let (runtime, home, system) = (root.join("run"), root.join("home"), root.join("usr"));
        for d in [&runtime, &home, &system] {
            fs::create_dir_all(d).unwrap();
        }
        let file = |d: &Path, f: &str, name: &str| fs::write(d.join(f), format!("[D-BUS Service]\nName={name}\nExec=/x\n")).unwrap();
        file(&system, "fr.emersion.mako.service", NAME);
        file(&home, "org.freedesktop.Notifications.service", NAME);
        file(&runtime, "other.service", "org.example.Other");
        fs::write(home.join("README"), format!("Name={NAME}")).unwrap();
        let dirs = [runtime.clone(), home.clone(), system.clone()];
        assert_eq!(active_activation(&dirs, NAME), Some(home.join("org.freedesktop.Notifications.service")));
        assert_eq!(active_activation(&dirs[2..], NAME), Some(system.join("fr.emersion.mako.service")));
        assert_eq!(active_activation(&dirs, "org.example.Gone"), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_ue_status_is_read_from_the_reply() {
        let reply = |body: &str| format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}").into_bytes();
        assert_eq!(ue_status(&reply(r#"{"devices":[],"status":{}}"#)), Ok(None), "idle");
        let active = r#"{"status":{"rndis":"up","attached_core":"core-a","core_ping":true,"rsrp_dbm":-91.5,"sinr_db":12}}"#;
        assert_eq!(ue_status(&reply(active)), Ok(Some(5)));
        assert!(ue_status(b"HTTP/1.1 404 Not Found\r\n\r\n{}").is_err());
        assert!(ue_status(&reply("{\"status\":")).is_err(), "cut short");
        assert!(ue_status(&reply("{}")).is_err(), "no status");
    }
}
