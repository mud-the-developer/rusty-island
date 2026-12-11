//! Runs the Linux readers without a surface and prints what the island and the bar would show and the dock's windows,
//! one line per change: `cargo run -p island-platform --example desk-dump -- [output]` in a niri session (stop the
//! island first: this owns the notification name and the tray watcher). It plays the main thread's part: expiry
//! deadlines, transient notes leaving after their banner, and `dismiss` / `clear`. Commands on stdin: `open <id>`,
//! `close <id>`, `play`, `prev`, `next`, `up`, `down`, `demo`, `mute`, `vol+`, `vol-`, `ime`. `desk-dump dismiss` /
//! `desk-dump clear` instead ask the running one, as the CLI does.

#[cfg(target_os = "linux")]
fn main() {
    use island_platform::linux::{
        desk::{Control, Desk, DeskCtl, DeskMsg, MediaOp, Reason, StartError, VolumeOp},
        mpris, niri, notify,
    };
    use std::time::{Duration, Instant};

    println!("niri {:?}; players {:?}; notification name owner {:?}", niri::version(), mpris::players(), notify::owner());
    // `desk-dump dismiss` / `clear`: ask a running island (or desk-dump), as `rusty-island dismiss` / `clear` do
    let control = match std::env::args().nth(1).as_deref() {
        Some("dismiss") => Some(Control::Dismiss),
        Some("clear") => Some(Control::Clear),
        _ => None,
    };
    if let Some(c) = control {
        println!("{c:?}: {:?}", notify::control(c));
        return;
    }
    let (tx, rx) = smithay_client_toolkit::reexports::calloop::channel::channel();
    let ctl = match DeskCtl::start(tx, &island_core::config::Config::default()) {
        Ok(c) => c,
        Err(StartError::NameTaken { owner }) => {
            eprintln!("taken: {owner}");
            std::process::exit(3);
        }
        Err(StartError::Bus(e)) => {
            eprintln!("bus: {e}");
            std::process::exit(1);
        }
    };
    let (ltx, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lines().map_while(Result::ok) {
            if ltx.send(l).is_err() {
                return;
            }
        }
    });
    let mut desk = Desk { output: std::env::args().nth(1), ..Desk::default() };
    let mut timers: Vec<(Instant, u64, Reason)> = Vec::new();
    let mut seen: Vec<u64> = Vec::new();
    let mut demo = 0;
    let started = Instant::now();
    loop {
        let now = Instant::now();
        for (_, id, reason) in timers.extract_if(.., |t| t.0 <= now) {
            ctl.dismiss(id, reason);
        }
        while let Ok(l) = lines.try_recv() {
            let mut w = l.split_whitespace();
            let (cmd, id) = (w.next().unwrap_or(""), w.next().and_then(|i| i.parse::<u64>().ok()).unwrap_or(0));
            match cmd {
                "open" => {
                    println!("desktop-entry of {id}: {:?}", ctl.desktop_entry(id));
                    ctl.open(id, Some(format!("token-{id}")));
                    ctl.dismiss(id, Reason::Dismissed);
                }
                "close" => ctl.dismiss(id, Reason::Dismissed),
                "play" => ctl.media(MediaOp::PlayPause),
                "prev" => ctl.media(MediaOp::Previous),
                "next" => ctl.media(MediaOp::Next),
                "up" | "down" => match desk.workspace_step(cmd == "up") {
                    Some(a) => {
                        println!("workspace {a:?}");
                        ctl.workspace(a);
                    }
                    None => println!("workspace: nowhere to go"),
                },
                "demo" => {
                    demo += 1;
                    ctl.demo(demo);
                }
                "mute" => ctl.volume(VolumeOp::ToggleMute),
                "vol+" => ctl.volume(VolumeOp::Up),
                "vol-" => ctl.volume(VolumeOp::Down),
                "ime" => ctl.ime_toggle(),
                _ => println!("? {l}"),
            }
        }
        let Ok(msg) = rx.try_recv() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        let t = started.elapsed().as_millis();
        match msg {
            DeskMsg::Expire { id, after_ms } => {
                println!("[{t}] expire {id} in {after_ms} ms");
                timers.push((Instant::now() + Duration::from_millis(after_ms), id, Reason::Expired));
            }
            DeskMsg::Control(c) => {
                println!("[{t}] control {c:?}");
                let ids: Vec<u64> = desk.notes.iter().map(|n| n.id).collect();
                for id in if c == Control::Dismiss { &ids[..ids.len().min(1)] } else { &ids[..] } {
                    ctl.dismiss(*id, Reason::Dismissed);
                }
            }
            DeskMsg::TrayMenu(key, items) => println!("[{t}] tray menu of {key:?}: {items:?}"),
            part => {
                let c = desk.apply(part);
                if c.bar {
                    let b = desk.bar();
                    let tray: Vec<&str> = b.tray.iter().map(|i| i.title.as_str()).collect();
                    println!(
                        "[{t}] bar clock={:?} battery={:?} net={:?} volume={:?} ime={:?} ue={:?} tray={tray:?}",
                        b.clock, b.battery, b.net, b.volume, b.ime, b.ue
                    );
                }
                if c.dock {
                    let w: Vec<String> = desk.windows.iter().map(|w| format!("{}:{}@{:?} {:?}", w.id, w.app_id, w.workspace_id, w.focus_ts)).collect();
                    println!("[{t}] windows {w:?} focused={:?}", desk.focused_window);
                }
                if !c.island {
                    continue;
                }
                let s = desk.snapshot();
                for n in &s.notes {
                    if !seen.contains(&n.id) {
                        seen.push(n.id);
                        if ctl.is_transient(n.id) {
                            timers.push((Instant::now() + Duration::from_millis(650), n.id, Reason::Expired));
                        }
                    }
                }
                let active = s.workspaces.get(s.active_workspace).cloned().unwrap_or_default();
                println!("[{t}] app={:?} title={:?} workspaces={:?} active={active:?}", s.app, s.title, s.workspaces);
                for n in &s.notes {
                    let icon = n.icon.as_ref().map(|i| format!("{}x{}", i.w, i.h));
                    println!("  note {} app={:?} title={:?} body={:?} icon={icon:?} at={}", n.id, n.app, n.title, n.body, n.at);
                }
                if let Some(m) = &s.media {
                    let art = m.art.as_ref().map(|i| format!("{}x{}", i.w, i.h));
                    println!(
                        "  media app={:?} {:?} playing={} pos={}ms/{}ms updated={} art={art:?} tint={:?}",
                        m.app,
                        m.line(),
                        m.playing,
                        m.position_ms,
                        m.duration_ms,
                        m.updated_ms,
                        m.tint
                    );
                }
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("desk-dump runs on Linux only");
}
