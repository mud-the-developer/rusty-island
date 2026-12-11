//! The bar's UE item: the ue2-gui dashboard's `status`, fetched with a plain HTTP/1.1 GET every 5 s.

use super::desk::DeskMsg;
use island_core::bar::Ue;
use serde_json::Value;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};

/// How often the dashboard is asked.
const EVERY: Duration = Duration::from_secs(5);
/// The whole exchange's limit.
const TIMEOUT: Duration = Duration::from_secs(1);
/// The response's limit (an idle `/data` is under 1 KiB).
const CAP: usize = 256 * 1024;
/// `status.rndis`'s longest, in chars.
const RNDIS_MAX: usize = 32;

/// Starts the `ue` thread: every 5 s a GET of `<url>/data` over `std::net::TcpStream` (1 s timeout, 256 KiB response
/// cap), `status.{rndis, core_ping, rsrp_dbm, sinr_db}` parsed with serde_json, [`DeskMsg::Ue`] sent on a change
/// (None: unreachable or `status` empty). Nothing when `url` is empty.
pub(super) fn spawn(url: String, tx: Sender<DeskMsg>) {
    if url.trim().is_empty() {
        return;
    }
    let Some(target) = Target::parse(&url) else {
        eprintln!("rusty-island: [ue] url {url:?}: only http://host[:port][/path]");
        return;
    };
    let run = move || {
        let mut last = None;
        loop {
            let now = target.get().as_deref().and_then(status);
            if last != Some(now.clone()) {
                if tx.send(DeskMsg::Ue(now.clone())).is_err() {
                    return;
                }
                last = Some(now);
            }
            std::thread::sleep(EVERY);
        }
    };
    if let Err(e) = std::thread::Builder::new().name("ue".into()).spawn(run) {
        eprintln!("rusty-island: no ue thread: {e}");
    }
}

/// Where `/data` is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    host: String,
    port: u16,
    /// The request path: the url's path and `/data`.
    path: String,
}

impl Target {
    /// `http://host[:port][/base]`.
    fn parse(url: &str) -> Option<Self> {
        let rest = url.trim().strip_prefix("http://")?;
        let (authority, base) = rest.split_once('/').map_or((rest, ""), |(a, b)| (a, b));
        // the port's colon: after the bracket of an IPv6 literal, else the last one
        let colon = if authority.starts_with('[') { authority.find("]:").map(|i| i + 1) } else { authority.rfind(':') };
        let (host, port) = match colon {
            Some(i) => (&authority[..i], authority[i + 1..].parse().ok()?),
            None => (authority, 80),
        };
        if host.is_empty() {
            return None;
        }
        let base = base.trim_end_matches('/');
        let path = if base.is_empty() { "/data".to_string() } else { format!("/{base}/data") };
        Some(Self { host: host.to_string(), port, path })
    }

    /// The response body of a GET, within [`TIMEOUT`] and [`CAP`]; None on any failure or a status other than 200.
    fn get(&self) -> Option<Vec<u8>> {
        let deadline = Instant::now() + TIMEOUT;
        let host = self.host.trim_start_matches('[').trim_end_matches(']');
        let addr = (host, self.port).to_socket_addrs().ok()?.next()?;
        let mut s = TcpStream::connect_timeout(&addr, TIMEOUT).ok()?;
        s.set_write_timeout(Some(TIMEOUT)).ok()?;
        let req = format!("GET {} HTTP/1.1\r\nHost: {}:{}\r\nAccept: application/json\r\nConnection: close\r\n\r\n", self.path, self.host, self.port);
        s.write_all(req.as_bytes()).ok()?;
        let mut buf = Vec::with_capacity(4096);
        let mut chunk = [0u8; 8192];
        loop {
            let left = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
            s.set_read_timeout(Some(left)).ok()?;
            match s.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.len() > CAP {
                        return None;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
        body(&buf)
    }
}

/// The body of an HTTP/1.x response with status 200 (chunked or not).
fn body(resp: &[u8]) -> Option<Vec<u8>> {
    let end = resp.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&resp[..end]).ok()?;
    let rest = &resp[end + 4..];
    let mut lines = head.split("\r\n");
    let mut status = lines.next()?.split_whitespace();
    if !status.next()?.starts_with("HTTP/1.") || status.next()? != "200" {
        return None;
    }
    let chunked =
        lines.filter_map(|l| l.split_once(':')).any(|(k, v)| k.trim().eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked"));
    if !chunked {
        return Some(rest.to_vec());
    }
    let mut out = Vec::new();
    let mut rest = rest;
    loop {
        let eol = rest.windows(2).position(|w| w == b"\r\n")?;
        let size = std::str::from_utf8(&rest[..eol]).ok()?.split(';').next()?.trim();
        let size = usize::from_str_radix(size, 16).ok()?;
        rest = &rest[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(rest.get(..size)?);
        rest = rest.get(size + 2..)?;
    }
}

/// The dashboard's `status` (None: not JSON, no `status`, or an empty one while nothing is collected).
fn status(body: &[u8]) -> Option<Ue> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let s = v.get("status")?.as_object().filter(|s| !s.is_empty())?;
    let round = |k: &str| {
        let n = s.get(k)?.as_f64().filter(|n| n.is_finite())?;
        #[expect(clippy::cast_possible_truncation, reason = "clamped to i32's range first")]
        Some(n.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32)
    };
    Some(Ue {
        rndis: s.get("rndis").and_then(Value::as_str).unwrap_or_default().chars().take(RNDIS_MAX).collect(),
        core_ok: s.get("core_ping").and_then(Value::as_bool),
        rsrp_dbm: round("rsrp_dbm"),
        sinr_db: round("sinr_db"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_name_the_host_port_and_data_path() {
        let t = |host: &str, port, path: &str| Some(Target { host: host.into(), port, path: path.into() });
        assert_eq!(Target::parse("http://127.0.0.1:8790"), t("127.0.0.1", 8790, "/data"));
        assert_eq!(Target::parse("http://127.0.0.1:8790/"), t("127.0.0.1", 8790, "/data"));
        assert_eq!(Target::parse("http://localhost/ue2/"), t("localhost", 80, "/ue2/data"));
        assert_eq!(Target::parse("http://[::1]:8790"), t("[::1]", 8790, "/data"));
        assert_eq!(Target::parse("https://127.0.0.1:8790"), None);
        assert_eq!(Target::parse("http://:8790"), None);
        assert_eq!(Target::parse("http://host:port"), None);
    }

    #[test]
    fn the_status_parses_with_float_values_and_an_empty_one_hides_the_item() {
        assert_eq!(status(br#"{"status": {}, "log": []}"#), None, "idle");
        assert_eq!(status(br#"{"log": []}"#), None);
        assert_eq!(status(b"<html>"), None);
        let busy = br#"{"status": {"rndis": "up", "attached_core": "amari", "core_ping": true, "rsrp_dbm": -93.6, "sinr_db": 12.4}}"#;
        assert_eq!(status(busy), Some(Ue { rndis: "up".into(), core_ok: Some(true), rsrp_dbm: Some(-94), sinr_db: Some(12) }));
        let ints = br#"{"status": {"rndis": "down", "core_ping": false, "rsrp_dbm": -110, "sinr_db": -3}}"#;
        assert_eq!(status(ints), Some(Ue { rndis: "down".into(), core_ok: Some(false), rsrp_dbm: Some(-110), sinr_db: Some(-3) }));
        let partial = br#"{"status": {"rndis": "searching for the device on every usb port", "rsrp_dbm": null}}"#;
        let u = status(partial).unwrap();
        assert_eq!((u.rndis.chars().count(), u.core_ok, u.rsrp_dbm, u.sinr_db), (RNDIS_MAX, None, None, None), "clipped; nulls are absent");
    }

    #[test]
    fn responses_give_their_body_plain_or_chunked() {
        let plain = b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"status\": {}}";
        assert_eq!(body(plain).as_deref(), Some(&b"{\"status\": {}}"[..]));
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"st\r\nA;x=y\r\natus\": {}}\r\n0\r\n\r\n";
        assert_eq!(body(chunked).as_deref(), Some(&b"{\"status\": {}}"[..]));
        assert_eq!(body(b"HTTP/1.1 404 Not Found\r\n\r\nnope"), None);
        assert_eq!(body(b"HTTP/1.1 200 OK\r\n"), None, "cut off in the head");
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\nshort"), None, "cut off in a chunk");
    }
}
