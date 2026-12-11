//! Who uses the camera and the microphone (milestone 4, W1 owns this file), for the dots beside the notch (V10).
//!
//! - Camera: inotify `IN_OPEN` / `IN_CLOSE_*` on the `/dev/video*` nodes whose `VIDIOC_QUERYCAP` device caps have
//!   VIDEO_CAPTURE and not M2M (queried before the watch is added); opens and closes counted, debounced 1 s; `/dev`
//!   watched for new nodes. Sends `ActivityMsg::Camera`.
//! - Microphone: `audio.rs`'s `pactl subscribe` lines go through [`pactl_line`]; on a `source-output` event,
//!   `pactl -f json list source-outputs` (corked, peak-detect and monitor ones ignored). Sends `ActivityMsg::Mic`.

use super::{activity::ActivityMsg, desk::DeskMsg};
use rustix::fs::inotify;
use serde_json::Value;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    collections::HashMap,
    mem::MaybeUninit,
    os::unix::fs::OpenOptionsExt,
    process::{Command, Stdio},
    sync::{OnceLock, mpsc},
    time::Duration,
};

/// How long the camera's state must hold before the dot follows (a device probe opens and closes it at once).
const DEBOUNCE: Duration = Duration::from_secs(1);
/// Bursts of source-output events closer than this make one `pactl list`.
const COALESCE: Duration = Duration::from_millis(80);

/// Starts the camera watch and reads the microphone's users once.
pub(super) fn spawn(tx: Sender<DeskMsg>) {
    let (wake, woken) = mpsc::channel();
    let _ = wake.send(());
    if MIC.set(wake).is_ok() {
        let mtx = tx.clone();
        if let Err(e) = std::thread::Builder::new().name("mic".into()).spawn(move || mic(&woken, &mtx)) {
            eprintln!("rusty-island: no mic thread: {e}");
        }
    }
    let (raw, seen) = mpsc::channel();
    if let Err(e) = std::thread::Builder::new().name("camera".into()).spawn(move || camera(&raw)) {
        eprintln!("rusty-island: no camera thread: {e}");
        return;
    }
    if let Err(e) = std::thread::Builder::new().name("camera-debounce".into()).spawn(move || debounce(&seen, &tx)) {
        eprintln!("rusty-island: no camera thread: {e}");
    }
}

/// One line of `pactl --format=json subscribe` (any facility), on the `pactl` thread: must not block it for long.
pub(super) fn pactl_line(line: &str, _tx: &Sender<DeskMsg>) {
    if is_source_output(line)
        && let Some(wake) = MIC.get()
    {
        let _ = wake.send(());
    }
}

/// Wakes the `mic` thread (set by [`spawn`]).
static MIC: OnceLock<mpsc::Sender<()>> = OnceLock::new();

/// Whether a `pactl subscribe` line is about a source output (a recording stream came, changed or went).
fn is_source_output(line: &str) -> bool {
    line.contains("source-output") && serde_json::from_str::<Value>(line).is_ok_and(|v| v["on"] == "source-output")
}

/// The `mic` thread: on each wake (bursts coalesced), the recording apps, sent when they changed.
fn mic(woken: &mpsc::Receiver<()>, tx: &Sender<DeskMsg>) {
    let mut last: Option<Vec<String>> = None;
    while woken.recv().is_ok() {
        while woken.recv_timeout(COALESCE).is_ok() {}
        let out = Command::new("pactl").args(["-f", "json", "list", "source-outputs"]).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output();
        let now = match out {
            Ok(o) if o.status.success() => recording(&o.stdout).unwrap_or_default(),
            _ => Vec::new(),
        };
        if last.as_ref() != Some(&now) {
            if tx.send(DeskMsg::Activity(ActivityMsg::Mic(now.clone()))).is_err() {
                return;
            }
            last = Some(now);
        }
    }
}

/// The apps recording from a microphone, from `pactl -f json list source-outputs`: sorted, each once. Corked
/// streams, level meters (peak detection) and recordings of a sink's monitor do not count.
fn recording(json: &[u8]) -> Option<Vec<String>> {
    let v: Value = serde_json::from_slice(json).ok()?;
    let mut apps: Vec<String> = v
        .as_array()?
        .iter()
        .filter_map(|o| {
            let props = &o["properties"];
            let is = |k: &str| props[k] == "true";
            let corked = o["corked"] == true || is("pulse.corked");
            let monitor = is("stream.capture.sink") || is("stream.monitor");
            let peaks = is("resample.peaks") || props["media.name"] == "Peak detect";
            if corked || monitor || peaks {
                return None;
            }
            let name = ["application.name", "application.process.binary", "node.name"].iter().find_map(|k| props[*k].as_str().filter(|s| !s.is_empty()));
            Some(name.unwrap_or("?").to_string())
        })
        .collect();
    apps.sort();
    apps.dedup();
    Some(apps)
}

// VIDIOC_QUERYCAP and the capability bits of <linux/videodev2.h>.
#[repr(C)]
struct V4l2Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}
const VIDIOC_QUERYCAP: rustix::ioctl::Opcode = rustix::ioctl::opcode::read::<V4l2Capability>(b'V', 0);
const CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
const CAP_VIDEO_CAPTURE_MPLANE: u32 = 0x0000_1000;
const CAP_VIDEO_M2M_MPLANE: u32 = 0x0000_4000;
const CAP_VIDEO_M2M: u32 = 0x0000_8000;
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;

/// Whether a node with these `VIDIOC_QUERYCAP` fields is a camera: its device caps (the whole device's when it has
/// none of its own) capture video and are no memory-to-memory codec.
fn is_camera(capabilities: u32, device_caps: u32) -> bool {
    let caps = if capabilities & CAP_DEVICE_CAPS != 0 { device_caps } else { capabilities };
    caps & (CAP_VIDEO_CAPTURE | CAP_VIDEO_CAPTURE_MPLANE) != 0 && caps & (CAP_VIDEO_M2M | CAP_VIDEO_M2M_MPLANE) == 0
}

/// `VIDIOC_QUERYCAP` of the node at `path` says it is a camera (false: not one, or it cannot be opened).
fn queries_as_camera(path: &str) -> bool {
    let nonblock = rustix::fs::OFlags::NONBLOCK.bits() as i32;
    let Ok(f) = std::fs::File::options().read(true).custom_flags(nonblock).open(path) else { return false };
    // SAFETY: VIDIOC_QUERYCAP writes exactly one `struct v4l2_capability`, which `V4l2Capability` mirrors
    let cap = unsafe { rustix::ioctl::ioctl(&f, rustix::ioctl::Getter::<VIDIOC_QUERYCAP, V4l2Capability>::new()) };
    cap.is_ok_and(|c| is_camera(c.capabilities, c.device_caps))
}

/// A watched camera node: its name in `/dev` and how many opens of it are not closed yet.
struct Node {
    name: String,
    open: u32,
}

/// The `camera` thread: watches `/dev` for video nodes and the camera nodes for opens and closes; sends whether
/// any is open to the debouncer when that changes.
fn camera(raw: &mpsc::Sender<bool>) {
    let fd = match inotify::init(inotify::CreateFlags::CLOEXEC) {
        Ok(fd) => fd,
        Err(e) => {
            eprintln!("rusty-island: camera inotify: {e}");
            return;
        }
    };
    use inotify::{ReadFlags as R, WatchFlags as W};
    let Ok(dev) = inotify::add_watch(&fd, "/dev", W::CREATE | W::ATTRIB | W::DELETE) else { return };
    let mut nodes: HashMap<i32, Node> = HashMap::new();
    let add = |nodes: &mut HashMap<i32, Node>, name: &str| {
        if !name.starts_with("video") || nodes.values().any(|n| n.name == name) {
            return;
        }
        let path = format!("/dev/{name}");
        // asked before the watch: the query's own open is not counted
        if queries_as_camera(&path)
            && let Ok(wd) = inotify::add_watch(&fd, &path, W::OPEN | W::CLOSE_WRITE | W::CLOSE_NOWRITE)
        {
            nodes.insert(wd, Node { name: name.to_string(), open: 0 });
        }
    };
    if let Ok(dir) = std::fs::read_dir("/dev") {
        for e in dir.flatten() {
            add(&mut nodes, &e.file_name().to_string_lossy());
        }
    }
    let mut buf = [MaybeUninit::<u8>::uninit(); 4096];
    let mut events = inotify::Reader::new(&fd, &mut buf);
    let mut active = false;
    loop {
        let (wd, flags, name) = match events.next() {
            Ok(e) => (e.wd(), e.events(), e.file_name().map(|n| n.to_string_lossy().into_owned())),
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => {
                eprintln!("rusty-island: camera events: {e}");
                return;
            }
        };
        if wd == dev {
            // a new node, or one whose permissions just came (udev's ACL): ask it; a gone one goes with IN_IGNORED
            if let Some(name) = name.filter(|_| flags.intersects(R::CREATE | R::ATTRIB)) {
                add(&mut nodes, &name);
            }
        } else if flags.contains(R::IGNORED) {
            nodes.remove(&wd);
        } else if let Some(n) = nodes.get_mut(&wd) {
            if flags.contains(R::OPEN) {
                n.open += 1;
            }
            if flags.intersects(R::CLOSE_WRITE | R::CLOSE_NOWRITE) {
                // opened before the watch: its close is not counted below zero
                n.open = n.open.saturating_sub(1);
            }
        }
        let now = nodes.values().any(|n| n.open > 0);
        if now != active {
            active = now;
            if raw.send(now).is_err() {
                return;
            }
        }
    }
}

/// The `camera-debounce` thread: passes the camera's state on once it held for [`DEBOUNCE`].
fn debounce(seen: &mpsc::Receiver<bool>, tx: &Sender<DeskMsg>) {
    let mut shown = false;
    while let Ok(mut want) = seen.recv() {
        loop {
            match seen.recv_timeout(DEBOUNCE) {
                Ok(v) => want = v,
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        if want != shown {
            shown = want;
            if tx.send(DeskMsg::Activity(ActivityMsg::Camera(want))).is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_capture_nodes_that_are_no_codec_are_cameras() {
        // a UVC camera: capture (and streaming), its device caps set
        assert!(is_camera(CAP_DEVICE_CAPS | CAP_VIDEO_CAPTURE | 0x0400_0000 | 0x0080_0000, CAP_VIDEO_CAPTURE | 0x0400_0000));
        // its metadata node: the same device, but this node only captures metadata
        assert!(!is_camera(CAP_DEVICE_CAPS | CAP_VIDEO_CAPTURE | 0x0080_0000, 0x0080_0000 | 0x0400_0000));
        // venus, the X13s's codec: memory to memory, multi-planar capture and output
        assert!(!is_camera(CAP_DEVICE_CAPS | CAP_VIDEO_M2M_MPLANE | 0x0400_0000, CAP_VIDEO_M2M_MPLANE | 0x0400_0000));
        assert!(!is_camera(CAP_DEVICE_CAPS | CAP_VIDEO_M2M, CAP_VIDEO_CAPTURE | CAP_VIDEO_M2M), "capture bits beside M2M");
        // a multi-planar capture node (a MIPI camera through libcamera's ISP), and an old driver without device caps
        assert!(is_camera(CAP_DEVICE_CAPS | CAP_VIDEO_CAPTURE_MPLANE, CAP_VIDEO_CAPTURE_MPLANE));
        assert!(is_camera(CAP_VIDEO_CAPTURE, 0));
        assert_eq!(std::mem::size_of::<V4l2Capability>(), 104, "the kernel's struct size, in the ioctl number");
        assert_eq!(VIDIOC_QUERYCAP as u64, 0x8068_5600);
    }

    #[test]
    fn source_outputs_count_unless_corked_monitoring_or_metering() {
        let json = br#"[
            {"index": 1, "corked": false, "properties": {"application.name": "Zoom", "media.name": "capture"}},
            {"index": 2, "corked": true, "properties": {"application.name": "Firefox"}},
            {"index": 3, "corked": false, "properties": {"application.name": "parecord", "stream.capture.sink": "true"}},
            {"index": 4, "corked": false, "properties": {"application.name": "pavucontrol", "media.name": "Peak detect"}},
            {"index": 5, "corked": false, "properties": {"application.name": "obs", "resample.peaks": "true"}},
            {"index": 6, "corked": false, "properties": {"application.process.binary": "arecord", "pulse.corked": "false"}},
            {"index": 7, "corked": false, "properties": {"application.name": "Zoom"}},
            {"index": 8, "corked": false, "properties": {"application.name": "x", "pulse.corked": "true"}},
            {"index": 9, "corked": false, "properties": {"application.name": "y", "stream.monitor": "true"}}
        ]"#;
        assert_eq!(recording(json), Some(vec!["Zoom".to_string(), "arecord".to_string()]));
        assert_eq!(recording(b"[]"), Some(vec![]));
        assert_eq!(recording(b"Connection failure"), None);
    }

    #[test]
    fn subscribe_lines_about_source_outputs_wake_the_reader() {
        assert!(is_source_output(r#"{"index":25228,"event":"new","on":"source-output"}"#));
        assert!(is_source_output(r#"{"index":25228,"event":"remove","on":"source-output"}"#));
        assert!(!is_source_output(r#"{"index":59,"event":"change","on":"source"}"#));
        assert!(!is_source_output(r#"{"index":1,"event":"new","on":"sink-input"}"#));
        assert!(!is_source_output("Event 'new' on source-output #3"), "not JSON");
    }
}
