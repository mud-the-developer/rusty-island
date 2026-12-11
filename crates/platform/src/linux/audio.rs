//! The bar's volume: the default PipeWire sink through `pactl --format=json subscribe` (one long-running child) and
//! `wpctl`, both with `LC_ALL=C`.

use super::desk::{DeskMsg, VolumeOp};
use island_core::bar::Volume;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// The audio reader. Dropping it kills the `pactl subscribe` child.
#[derive(Debug)]
pub struct Audio {
    child: Arc<Sub>,
}

/// The running `pactl subscribe`, shared between the reader thread and [`Audio`]'s drop.
#[derive(Debug, Default)]
struct Sub {
    child: Mutex<Option<Child>>,
    stopped: AtomicBool,
}

impl Sub {
    /// Kills and reaps the child, if there is one.
    fn kill(&self) {
        if let Some(mut c) = self.child.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.child.stopped.store(true, Ordering::SeqCst);
        self.child.kill();
    }
}

/// Starts the `audio` thread: runs `pactl --format=json subscribe` (restarted with backoff when it exits), and on a
/// `sink` / `server` event (bursts coalesced, ≥ 50 ms) reads `wpctl get-volume @DEFAULT_AUDIO_SINK@`, sending
/// [`DeskMsg::Audio`] on a change.
pub(super) fn spawn(tx: Sender<DeskMsg>) -> Audio {
    let child = Arc::new(Sub::default());
    let shared = child.clone();
    if let Err(e) = std::thread::Builder::new().name("audio".into()).spawn(move || run(&tx, &shared)) {
        eprintln!("rusty-island: no audio thread: {e}");
    }
    Audio { child }
}

/// Bursts of events closer than this make one volume read.
const COALESCE: Duration = Duration::from_millis(60);

fn run(tx: &Sender<DeskMsg>, shared: &Sub) {
    let mut last: Option<Option<Volume>> = None;
    let mut wait = Duration::from_secs(1);
    // the reading, sent when it changed; false: the main loop is gone
    let mut report = || {
        let v = volume();
        if last == Some(v) {
            return true;
        }
        last = Some(v);
        tx.send(DeskMsg::Audio(v)).is_ok()
    };
    while !shared.stopped.load(Ordering::SeqCst) {
        let mut child = match Command::new("pactl")
            .args(["--format=json", "subscribe"])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            // no pactl: no volume item (wpctl alone has no events to follow)
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                eprintln!("rusty-island: pactl subscribe: {e}");
                return;
            }
        };
        let started = Instant::now();
        let Some(out) = child.stdout.take() else { return };
        *shared.child.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
        if shared.stopped.load(Ordering::SeqCst) {
            shared.kill();
            return;
        }
        let (etx, events) = mpsc::channel();
        let ptx = tx.clone();
        let lines = move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                // W1: source-output events are the microphone's users (privacy.rs)
                super::privacy::pactl_line(&l, &ptx);
                if relevant(&l) && etx.send(()).is_err() {
                    return;
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().name("pactl".into()).spawn(lines) {
            eprintln!("rusty-island: no pactl thread: {e}");
            shared.kill();
            return;
        }
        // read now: the state before the first event
        if !report() {
            shared.kill();
            return;
        }
        // until the child's output ends
        while events.recv().is_ok() {
            while events.recv_timeout(COALESCE).is_ok() {}
            if !report() {
                shared.kill();
                return;
            }
        }
        shared.kill();
        if started.elapsed() > Duration::from_secs(60) {
            wait = Duration::from_secs(1);
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_secs(60));
    }
}

/// Whether a `pactl --format=json subscribe` line is about the sinks or the server (the default sink): any other
/// line, a text one in the user's language included, is not.
fn relevant(line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return false };
    matches!(v["on"].as_str(), Some("sink" | "server"))
}

/// The default sink's volume now (None: no sink, or no `wpctl`).
fn volume() -> Option<Volume> {
    let out = Command::new("wpctl").args(["get-volume", "@DEFAULT_AUDIO_SINK@"]).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_volume(&String::from_utf8_lossy(&out.stdout))
}

/// `wpctl get-volume`'s `Volume: 0.40` or `Volume: 0.40 [MUTED]`.
fn parse_volume(s: &str) -> Option<Volume> {
    let mut w = s.trim().strip_prefix("Volume:")?.split_whitespace();
    let v: f64 = w.next()?.parse().ok()?;
    if !v.is_finite() || v < 0.0 {
        return None;
    }
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=150 first")]
    let pct = (v * 100.0).round().min(150.0) as u8;
    Some(Volume { pct, muted: w.any(|t| t == "[MUTED]") })
}

/// Carries out `op` with `wpctl` (`set-mute … toggle`, `set-volume -l 1.0 … 5%+` / `5%-` / `0.42`) on a short
/// thread. The subscription reports the result.
pub(super) fn act(op: VolumeOp) {
    let step = |s: &str| ["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", s].map(String::from).to_vec();
    let args: Vec<String> = match op {
        VolumeOp::ToggleMute => ["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"].map(String::from).to_vec(),
        VolumeOp::Up => step("5%+"),
        VolumeOp::Down => step("5%-"),
        VolumeOp::Set(pct) => step(&format!("{:.2}", f64::from(pct.min(100)) / 100.0)),
    };
    let run = move || {
        let status = Command::new("wpctl").args(&args).env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        match status {
            Ok(s) if s.success() => {}
            Ok(s) => eprintln!("rusty-island: wpctl {}: {s}", args.join(" ")),
            Err(e) => eprintln!("rusty-island: wpctl: {e}"),
        }
    };
    if let Err(e) = std::thread::Builder::new().name("wpctl".into()).spawn(run) {
        eprintln!("rusty-island: no thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sink_and_server_events_count_and_nothing_else() {
        assert!(relevant(r#"{"index":56,"event":"change","on":"sink"}"#));
        assert!(relevant(r#"{"index":4294967295,"event":"change","on":"server"}"#));
        assert!(relevant(r#"{"index":71,"event":"new","on":"sink"}"#));
        assert!(!relevant(r#"{"index":12,"event":"change","on":"sink-input"}"#), "the facility matches exactly");
        assert!(!relevant(r#"{"index":3,"event":"change","on":"source"}"#));
        assert!(!relevant(r#"{"index":9,"event":"new","on":"client"}"#));
        assert!(!relevant("싱크 #56에서 'change' 이벤트"), "a text line in Korean (no LC_ALL=C, no JSON)");
        assert!(!relevant("Event 'change' on sink #56"), "a text line");
        assert!(!relevant(""));
    }

    #[test]
    fn wpctl_volume_lines_parse() {
        assert_eq!(parse_volume("Volume: 0.40\n"), Some(Volume { pct: 40, muted: false }));
        assert_eq!(parse_volume("Volume: 0.35 [MUTED]\n"), Some(Volume { pct: 35, muted: true }));
        assert_eq!(parse_volume("Volume: 1.00"), Some(Volume { pct: 100, muted: false }));
        assert_eq!(parse_volume("Volume: 2.50"), Some(Volume { pct: 150, muted: false }), "capped");
        assert_eq!(parse_volume("Volume: 0.004"), Some(Volume { pct: 0, muted: false }));
        assert_eq!(parse_volume("Couldn't find default sink"), None);
        assert_eq!(parse_volume("Volume: abc"), None);
        assert_eq!(parse_volume(""), None);
    }
}
