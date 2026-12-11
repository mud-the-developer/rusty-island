//! The UE dashboard reader (milestone 4, W1 owns this file and `ue.rs`), replacing milestone 3's 5 s `/data` poll
//! (V1, V2):
//!
//! - while idle, a 0.2 Hz GET of `/data?since=1e19&from=1e12` (`status`, `logs`, `server` only): the bar's
//!   `DeskMsg::Ue` from `status`, and `logs.running`;
//! - while `logs.running`, `GET /events` (SSE, incremental de-chunking, `Last-Event-ID` on reconnect, 45 s read
//!   timeout, 16 MiB line cap): `ActivityMsg::Ue` updates; closed when it turns false, so no SSE client stays on
//!   the dashboard (each one keeps its 15 s status poller going);
//! - reconnect backoff 1 s → 30 s while the dashboard is down (a 503 counts as down); nothing else runs then.
//!
//! The first message after a fresh connect, or after the dashboard's core id changed, is the baseline (V3). The HTTP
//! plumbing is in `ue.rs`; the `/data` body's parts are read by `island_core::activity::UeData`.

use super::{
    activity::ActivityMsg,
    desk::{DeskMsg, InjectNote},
    ue::{Dechunk, Target},
};
use island_core::{
    Urgency,
    activity::{UeData, UeUpdate},
    bar::Ue,
};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{io::Read, time::Duration};

/// The idle poll's request: no events, no series, so the body is a few hundred bytes.
const IDLE_PATH: &str = "/data?since=1e19&from=1e12";
/// The idle poll's period (0.2 Hz).
const IDLE: Duration = Duration::from_secs(5);
/// The reconnect backoff's range.
const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// The stream's read timeout: the dashboard sends a comment every 15 s.
const READ_TIMEOUT: Duration = Duration::from_secs(45);
/// The longest SSE line (and message) taken; a longer one drops the connection.
const LINE_CAP: usize = 16 << 20;
/// A buffer grown past this by a big message is given back after it.
const KEEP: usize = 64 << 10;
/// Reconnects in a row without a message after which the dashboard counts as down.
const DROPS_DOWN: u32 = 4;

/// Starts the UE reader for the dashboard at `url` (empty: nothing).
pub(super) fn spawn(url: String, tx: Sender<DeskMsg>) {
    if url.trim().is_empty() {
        return;
    }
    let Some(target) = Target::parse(&url) else {
        eprintln!("rusty-island: [ue] url {url:?}: only http://host[:port][/path]");
        return;
    };
    let run = move || Reader::new(target, |m| tx.send(m).is_ok()).run();
    if let Err(e) = std::thread::Builder::new().name("ue".into()).spawn(run) {
        eprintln!("rusty-island: no ue thread: {e}");
    }
}

/// `POST /action/logs_start` (`start`) or `/action/logs_stop` with `Origin` built from `url`, off the main thread
/// (V4). A 403 / 404 or no answer comes back as a note (`DeskMsg::Inject`).
pub(super) fn action(url: &str, start: bool, tx: Sender<DeskMsg>) {
    let target = Target::parse(url);
    let run = move || {
        let name = if start { "logs_start" } else { "logs_stop" };
        let fail = match target.as_ref().map(|t| t.post(&format!("/action/{name}"))) {
            None => "no dashboard: set [ue] url".to_string(),
            Some(Some((200, _))) => return,
            Some(Some((code, text))) => format!("HTTP {code}: {}", if text.is_empty() { "refused" } else { &text }),
            Some(None) => "the dashboard did not answer".to_string(),
        };
        let title = if start { "UE log start failed" } else { "UE log stop failed" };
        let note = InjectNote { slot: "5g-action", app: "5G".into(), title: title.into(), body: fail, urgency: Urgency::Normal, transient: true };
        let _ = tx.send(DeskMsg::Inject(note));
    };
    if let Err(e) = std::thread::Builder::new().name("ue-action".into()).spawn(run) {
        eprintln!("rusty-island: no ue-action thread: {e}");
    }
}

/// How following the stream ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// `logs.running` turned false: back to the idle poll.
    Stopped,
    /// The dashboard is unreachable (no connection, a status other than 200, nothing but drops).
    Down,
    /// The main loop is gone.
    Gone,
}

/// The reader's state: what it last told the main thread, and where the stream stands.
struct Reader<F: FnMut(DeskMsg) -> bool> {
    target: Target,
    send: F,
    /// The bar's item last sent (None: nothing yet).
    bar: Option<Option<Ue>>,
    /// The 5G view last sent running.
    live: bool,
    stream: Stream,
}

impl<F: FnMut(DeskMsg) -> bool> Reader<F> {
    fn new(target: Target, send: F) -> Self {
        Self { target, send, bar: None, live: false, stream: Stream::default() }
    }

    fn run(mut self) {
        let mut backoff = BACKOFF_MIN;
        loop {
            let Some(d) = self.target.get(IDLE_PATH).as_deref().and_then(UeData::parse) else {
                if !self.down() {
                    return;
                }
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(BACKOFF_MAX);
                continue;
            };
            backoff = BACKOFF_MIN;
            if !self.bar(d.status) {
                return;
            }
            if !d.update.running {
                if !self.ue(d.update) {
                    return;
                }
                std::thread::sleep(IDLE);
                continue;
            }
            match self.follow() {
                End::Gone => return,
                End::Stopped => {}
                End::Down => {
                    if !self.down() {
                        return;
                    }
                    std::thread::sleep(backoff);
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    }

    /// The bar's item, sent when it changed; false: the main loop is gone.
    fn bar(&mut self, u: Option<Ue>) -> bool {
        if self.bar.as_ref() == Some(&u) {
            return true;
        }
        self.bar = Some(u.clone());
        (self.send)(DeskMsg::Ue(u))
    }

    /// A 5G update; an idle one only when it stops the view.
    fn ue(&mut self, u: UeUpdate) -> bool {
        if !u.running && !self.live {
            return true;
        }
        self.live = u.running;
        (self.send)(DeskMsg::Activity(ActivityMsg::Ue(u)))
    }

    /// The dashboard is unreachable: the bar's item and the 5G view go.
    fn down(&mut self) -> bool {
        self.bar(None) && self.ue(UeUpdate::default())
    }

    /// Follows `/events` from a fresh connect until the log stops, the dashboard goes, or the main loop does;
    /// reconnects after a drop with `Last-Event-ID`.
    fn follow(&mut self) -> End {
        self.stream = Stream::default();
        let mut drops = 0;
        loop {
            let (end, messages) = self.session();
            if let Some(end) = end {
                return end;
            }
            drops = if messages > 0 { 1 } else { drops + 1 };
            if drops > DROPS_DOWN {
                return End::Down;
            }
            std::thread::sleep(BACKOFF_MIN * drops);
        }
    }

    /// One connection to `/events`: Some(end) when following stops, None after a drop; and how many data messages
    /// came.
    fn session(&mut self) -> (Option<End>, usize) {
        let Some((mut s, head, first)) = self.target.open("/events", self.stream.last_id.as_deref()) else { return (Some(End::Down), 0) };
        if head.status != 200 {
            return (Some(End::Down), 0);
        }
        self.stream.connected();
        if s.set_read_timeout(Some(READ_TIMEOUT)).is_err() {
            return (None, 0);
        }
        let mut dechunk = head.chunked.then(Dechunk::default);
        let mut sse = Sse::default();
        let mut payload = Vec::new();
        let mut msgs = Vec::new();
        let mut count = 0;
        let mut buf = vec![0u8; 64 << 10];
        let mut input = first;
        loop {
            // the body's end (the last chunk) is a drop like any other, after what came with it
            let (bytes, end): (&[u8], bool) = match &mut dechunk {
                Some(d) => {
                    payload.clear();
                    let Some(end) = d.feed(&input, &mut payload) else { return (None, count) };
                    (&payload, end)
                }
                None => (&input, false),
            };
            if sse.feed(bytes, &mut msgs).is_none() {
                return (None, count);
            }
            for m in msgs.drain(..) {
                if let Out::Data { status, update, running } = self.stream.message(&m) {
                    count += 1;
                    if !self.bar(status) || update.is_some_and(|u| !self.ue(u)) {
                        return (Some(End::Gone), count);
                    }
                    if !running {
                        return (Some(End::Stopped), count);
                    }
                }
            }
            if let Some(id) = sse.last_id.take() {
                self.stream.last_id = Some(id);
            }
            if end {
                return (None, count);
            }
            if payload.capacity() > KEEP {
                payload = Vec::new();
            }
            input = match s.read(&mut buf) {
                Ok(0) | Err(_) => return (None, count),
                Ok(n) => buf[..n].to_vec(),
            };
        }
    }
}

/// What a stream message asks of the reader.
#[derive(Debug, PartialEq)]
enum Out {
    Nothing,
    /// A data message: the bar's item, the 5G update when it says something new (`baseline` set by [`Stream`]),
    /// and `logs.running`.
    Data {
        status: Option<Ue>,
        update: Option<UeUpdate>,
        running: bool,
    },
}

/// Where the stream stands across reconnects: the last event id, the dashboard core's id, whether the next data
/// message is a baseline, and the last update sent (an unchanged one is not sent again).
#[derive(Debug, Default)]
struct Stream {
    last_id: Option<String>,
    core: Option<String>,
    baseline: bool,
    sent: Option<UeUpdate>,
}

impl Stream {
    /// A connection is up: without an id to resume from, its first data message is the baseline.
    fn connected(&mut self) {
        if self.last_id.is_none() {
            self.baseline = true;
        }
    }

    /// A dispatched SSE message: the default event is the `/data` body; `server` gives only the core id; `meta` and
    /// any other event are ignored.
    fn message(&mut self, m: &Msg) -> Out {
        match m.event.as_str() {
            "message" => {}
            "server" => {
                let core = serde_json::from_slice::<serde_json::Value>(&m.data).ok().and_then(|v| v.get("core")?.as_str().map(str::to_string));
                if let Some(core) = core {
                    self.core_is(core);
                }
                return Out::Nothing;
            }
            _ => return Out::Nothing,
        }
        let Some(d) = UeData::parse(&m.data) else { return Out::Nothing };
        if !d.core.is_empty() {
            self.core_is(d.core);
        }
        let mut u = d.update;
        let running = u.running;
        // the stream resends the last 3 s every time: an update with nothing new is not sent
        let baseline = std::mem::take(&mut self.baseline);
        let update = (baseline || self.sent.as_ref() != Some(&u)).then(|| {
            self.sent = Some(u.clone());
            u.baseline = baseline;
            u
        });
        Out::Data { status: d.status, update, running }
    }

    /// The dashboard's core is `core`: a different one than before starts a new baseline.
    fn core_is(&mut self, core: String) {
        if self.core.as_ref().is_some_and(|c| *c != core) {
            self.baseline = true;
            self.sent = None;
        }
        self.core = Some(core);
    }
}

/// One dispatched SSE message.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Msg {
    /// The `event:` name ("message" when none).
    event: String,
    /// The `data:` lines joined with LF.
    data: Vec<u8>,
}

/// An incremental `text/event-stream` parser: LF, CRLF or CR line ends, comments and `retry` ignored, multi-line
/// `data` joined; the last `id` kept (committed when its message is dispatched).
#[derive(Debug, Default)]
struct Sse {
    line: Vec<u8>,
    /// The last line ended in CR: an LF right after it belongs to it.
    cr: bool,
    data: Vec<u8>,
    has_data: bool,
    event: String,
    id: Option<String>,
    last_id: Option<String>,
}

impl Sse {
    /// Takes the next bytes, appending the messages they complete to `out`. None: a line or message over
    /// [`LINE_CAP`].
    fn feed(&mut self, mut input: &[u8], out: &mut Vec<Msg>) -> Option<()> {
        while !input.is_empty() {
            if std::mem::take(&mut self.cr) && input[0] == b'\n' {
                input = &input[1..];
                continue;
            }
            let Some(end) = input.iter().position(|&b| b == b'\n' || b == b'\r') else {
                self.line.extend_from_slice(input);
                return (self.line.len() <= LINE_CAP).then_some(());
            };
            self.line.extend_from_slice(&input[..end]);
            self.cr = input[end] == b'\r';
            input = &input[end + 1..];
            if self.line.len() > LINE_CAP {
                return None;
            }
            self.take_line(out)?;
        }
        Some(())
    }

    fn take_line(&mut self, out: &mut Vec<Msg>) -> Option<()> {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            if self.has_data {
                let event = if self.event.is_empty() { "message".to_string() } else { std::mem::take(&mut self.event) };
                out.push(Msg { event, data: std::mem::take(&mut self.data) });
            }
            self.has_data = false;
            self.event.clear();
            if let Some(id) = self.id.take() {
                self.last_id = Some(id);
            }
        } else if line[0] != b':' {
            let (field, value) = match line.iter().position(|&b| b == b':') {
                Some(i) => (&line[..i], line[i + 1..].strip_prefix(b" ").unwrap_or(&line[i + 1..])),
                None => (&line[..], &b""[..]),
            };
            match field {
                b"data" => {
                    if self.has_data {
                        self.data.push(b'\n');
                    }
                    self.data.extend_from_slice(value);
                    self.has_data = true;
                    if self.data.len() > LINE_CAP {
                        return None;
                    }
                }
                b"event" => self.event = String::from_utf8_lossy(value).into_owned(),
                b"id" if !value.contains(&0) => self.id = Some(String::from_utf8_lossy(value).into_owned()),
                _ => {}
            }
        }
        // a big line's buffer goes back; a small one is kept for the next
        if line.capacity() <= KEEP {
            self.line = line;
            self.line.clear();
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// As ue2-gui's `sse::message()`: the data message, then its `meta` companion.
    fn message(id: &str, data: &str) -> String {
        format!("id: {id}\ndata: {data}\n\nevent: meta\ndata: {{\"sent\":5,\"queued_ms\":7}}\n\n")
    }

    fn server(core: &str) -> String {
        format!("event: server\ndata: {{\"core\":\"{core}\",\"session\":null,\"cores\":[],\"clients\":1}}\n\n")
    }

    fn body(core: &str, running: bool, rsrp: &[(u64, f32)], events: &[(u64, &str)]) -> String {
        let pts: Vec<String> = rsrp.iter().map(|(t, v)| format!("[{t}, {v}]")).collect();
        let ev: Vec<String> = events.iter().map(|(id, msg)| format!(r#"{{"id": {id}, "t": 1.0, "group": "RRC", "msg": "{msg}", "kind": "{msg}"}}"#)).collect();
        format!(
            r#"{{"server": "{core}", "series": {{"rsrp_dbm": [{}]}}, "events": [{}], "logs": {{"running": {running}}}, "status": {{"rndis": "up"}}}}"#,
            pts.join(", "),
            ev.join(", ")
        )
    }

    /// `text` as a chunked body in pieces of `n` bytes.
    fn chunked(text: &str, n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for c in text.as_bytes().chunks(n) {
            out.extend_from_slice(format!("{:x}\r\n", c.len()).as_bytes());
            out.extend_from_slice(c);
            out.extend_from_slice(b"\r\n");
        }
        out
    }

    fn parse_all(wire: &[u8], cut: usize) -> (Vec<Msg>, Option<String>) {
        let (mut d, mut sse, mut msgs, mut payload) = (Dechunk::default(), Sse::default(), Vec::new(), Vec::new());
        for piece in [&wire[..cut], &wire[cut..]] {
            payload.clear();
            assert_eq!(d.feed(piece, &mut payload), Some(false));
            sse.feed(&payload, &mut msgs).unwrap();
        }
        (msgs, sse.last_id)
    }

    #[test]
    fn sse_messages_survive_any_chunk_and_read_boundary() {
        let data = body("19abc", true, &[(100, -95.5)], &[(3, "rrcRelease")]);
        let text = format!("retry: 2000\n\n{}{}: keepalive\n\n{}", message("19abc:3:100", &data), server("19abc"), message("19abc:4:101", "{\"a\":\n"));
        for size in [1, 7, 64, 4096] {
            let wire = chunked(&text, size);
            for cut in (0..wire.len()).step_by(size.max(3) / 3 + 1) {
                let (msgs, last) = parse_all(&wire, cut);
                let events: Vec<&str> = msgs.iter().map(|m| m.event.as_str()).collect();
                assert_eq!(events, ["message", "meta", "server", "message", "meta"], "size {size} cut {cut}");
                assert_eq!(msgs[0].data, data.as_bytes());
                assert_eq!(msgs[3].data, b"{\"a\":", "a data line ends at the line end");
                assert_eq!(last.as_deref(), Some("19abc:4:101"));
            }
        }
    }

    #[test]
    fn sse_lines_end_in_crlf_cr_or_lf_and_data_lines_join() {
        let mut sse = Sse::default();
        let mut msgs = Vec::new();
        let wire = b"id: 1\r\ndata: a\r\ndata: b\r\n\r\nevent: x\rdata:c\r\r: note\n\ndata\n\nid: 2\nretry: 5\n\n";
        for b in wire {
            sse.feed(std::slice::from_ref(b), &mut msgs).unwrap();
        }
        let got: Vec<(&str, &[u8])> = msgs.iter().map(|m| (m.event.as_str(), m.data.as_slice())).collect();
        assert_eq!(got, [("message", &b"a\nb"[..]), ("x", b"c"), ("message", b"")]);
        assert_eq!(sse.last_id.as_deref(), Some("2"), "an id without data still counts once its block ends");
        let mut big = Sse::default();
        let line = vec![b'x'; LINE_CAP + 1];
        assert_eq!(big.feed(&line, &mut msgs), None, "over the cap");
    }

    #[test]
    fn the_first_message_of_a_fresh_connect_or_a_new_core_is_the_baseline() {
        let msg =
            |core: &str, running, rsrp: &[(u64, f32)], ev: &[(u64, &str)]| Msg { event: "message".into(), data: body(core, running, rsrp, ev).into_bytes() };
        let data = |o: Out| match o {
            Out::Data { status, update, running } => (status, update.unwrap_or_default(), running),
            Out::Nothing => panic!("no data"),
        };
        let mut s = Stream::default();
        s.connected();
        let (status, u, running) = data(s.message(&msg("a", true, &[(100, -90.0)], &[(5, "rrcRelease")])));
        assert!(u.baseline && u.running && running);
        assert_eq!(status.map(|u| u.rndis), Some("up".to_string()));
        let (_, u, _) = data(s.message(&msg("a", true, &[(100, -90.0), (101, -91.0)], &[])));
        assert!(!u.baseline);
        assert_eq!(u.rsrp.len(), 2);
        // the 3 s overlap again with nothing new: no update, but the bar's item and the running flag still come
        let m = s.message(&msg("a", true, &[(100, -90.0), (101, -91.0)], &[]));
        assert!(matches!(m, Out::Data { status: Some(_), update: None, running: true }), "{m:?}");
        // meta and unknown events: nothing; a new core's server event: the next data is a baseline
        assert_eq!(s.message(&Msg { event: "meta".into(), data: b"{\"sent\":1}".to_vec() }), Out::Nothing);
        assert_eq!(s.message(&Msg { event: "server".into(), data: b"{\"core\":\"a\"}".to_vec() }), Out::Nothing);
        assert!(!data(s.message(&msg("a", true, &[(102, -92.0)], &[]))).1.baseline, "the same core");
        assert_eq!(s.message(&Msg { event: "server".into(), data: b"{\"core\":\"b\"}".to_vec() }), Out::Nothing);
        assert!(data(s.message(&msg("b", true, &[(102, -92.0)], &[]))).1.baseline);
        // a core change seen in the data itself
        assert!(data(s.message(&msg("c", true, &[], &[]))).1.baseline);
        // a reconnect that resumes from an id is no baseline
        s.last_id = Some("c:5:102".into());
        s.connected();
        assert!(!data(s.message(&msg("c", true, &[(103, -93.0)], &[]))).1.baseline);
        // nor is anything that is not JSON
        assert_eq!(s.message(&Msg { event: "message".into(), data: b"<html>".to_vec() }), Out::Nothing);
    }

    /// Serves `responses` to one connection each on a loopback port; returns the url and the requests seen.
    fn serve(responses: Vec<Vec<u8>>) -> (String, std::sync::mpsc::Receiver<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for r in responses {
                let (mut c, _) = l.accept().unwrap();
                let mut req = Vec::new();
                let mut b = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = c.read(&mut b).unwrap();
                    req.extend_from_slice(&b[..n]);
                }
                tx.send(String::from_utf8_lossy(&req).into_owned()).unwrap();
                // the body in two writes, cut in the middle of a chunk
                let (a, rest) = r.split_at(r.len() / 2);
                c.write_all(a).unwrap();
                c.flush().unwrap();
                std::thread::sleep(Duration::from_millis(20));
                c.write_all(rest).unwrap();
            }
        });
        (url, rx)
    }

    #[test]
    fn following_the_stream_resumes_with_the_last_id_and_stops_with_the_log() {
        let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
        let first = format!("retry: 2000\n\n{}{}", message("a:5:100", &body("a", true, &[(100, -90.0)], &[(5, "rrcRelease")])), server("a"));
        let mut one = head.as_bytes().to_vec();
        one.extend(chunked(&first, 50));
        // the connection drops without the last chunk; the second resumes
        let second = message("a:6:101", &body("a", true, &[(101, -91.0)], &[(6, "rrcReject")])) + &message("a:6:101", &body("a", false, &[], &[]));
        let mut two = head.as_bytes().to_vec();
        two.extend(chunked(&second, 33));
        two.extend(b"0\r\n\r\n");
        let (url, requests) = serve(vec![one, two]);
        let mut got = Vec::new();
        let mut r = Reader::new(Target::parse(&url).unwrap(), |m| {
            got.push(m);
            true
        });
        assert_eq!(r.follow(), End::Stopped);
        let first_req = requests.recv().unwrap();
        assert!(first_req.starts_with("GET /events HTTP/1.1\r\n") && !first_req.contains("Last-Event-ID"));
        assert!(requests.recv().unwrap().contains("\r\nLast-Event-ID: a:5:100\r\n"));
        let ups: Vec<(bool, bool, usize)> = got
            .iter()
            .filter_map(|m| match m {
                DeskMsg::Activity(ActivityMsg::Ue(u)) => Some((u.running, u.baseline, u.events.len())),
                _ => None,
            })
            .collect();
        assert_eq!(ups, [(true, true, 1), (true, false, 1), (false, false, 0)]);
        let bars = got.iter().filter(|m| matches!(m, DeskMsg::Ue(Some(_)))).count();
        assert_eq!(bars, 1, "the bar's item once: it did not change");
    }

    #[test]
    fn a_dead_dashboard_counts_as_down() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        drop(l);
        let mut r = Reader::new(Target::parse(&url).unwrap(), |_| true);
        assert_eq!(r.follow(), End::Down);
        let (url, _) = serve(vec![b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 21\r\n\r\ntoo many live clients".to_vec()]);
        let mut r = Reader::new(Target::parse(&url).unwrap(), |_| true);
        assert_eq!(r.follow(), End::Down, "a 503 is down");
    }
}
