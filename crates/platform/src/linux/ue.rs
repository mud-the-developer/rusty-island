//! Plain HTTP/1.1 to the ue2-gui dashboard over `std::net::TcpStream`, for `uesse.rs`: one short GET (the idle
//! `/data` poll), one POST (the log actions), and the head of a long response (`/events`) with an incremental
//! de-chunker for its body. No TLS: the dashboard listens on loopback or the tailnet.

use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};

/// A short exchange's limit (the idle poll, a POST).
const TIMEOUT: Duration = Duration::from_secs(2);
/// A short response's limit (an idle `/data` is under 1 KiB) and a response head's.
const CAP: usize = 256 * 1024;
const HEAD_CAP: usize = 16 * 1024;
/// A chunk-size or trailer line's limit.
const CHUNK_LINE_CAP: usize = 1024;

/// Where the dashboard is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Target {
    host: String,
    port: u16,
    /// The url's path, without a trailing slash ("" or "/ue2").
    base: String,
}

/// A response head: the status code and whether the body is chunked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Head {
    pub status: u16,
    pub chunked: bool,
}

impl Target {
    /// `http://host[:port][/base]`.
    pub(super) fn parse(url: &str) -> Option<Self> {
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
        let base = if base.is_empty() { String::new() } else { format!("/{base}") };
        Some(Self { host: host.to_string(), port, base })
    }

    /// `path` (with its query) under the url's path.
    fn path(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// The dashboard's own origin, which its POSTs must carry.
    pub(super) fn origin(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    fn connect(&self, timeout: Duration) -> std::io::Result<TcpStream> {
        let host = self.host.trim_start_matches('[').trim_end_matches(']');
        let addr = (host, self.port).to_socket_addrs()?.next().ok_or(std::io::ErrorKind::AddrNotAvailable)?;
        let s = TcpStream::connect_timeout(&addr, timeout)?;
        s.set_write_timeout(Some(timeout))?;
        Ok(s)
    }

    /// Sends a request for `path` with `extra` header lines (each ending in CRLF) and reads the whole response within
    /// [`TIMEOUT`] and [`CAP`].
    fn exchange(&self, method: &str, path: &str, extra: &str) -> Option<Vec<u8>> {
        let deadline = Instant::now() + TIMEOUT;
        let mut s = self.connect(TIMEOUT).ok()?;
        let req = format!("{method} {} HTTP/1.1\r\nHost: {}:{}\r\n{extra}Connection: close\r\n\r\n", self.path(path), self.host, self.port);
        s.write_all(req.as_bytes()).ok()?;
        let mut buf = Vec::with_capacity(4096);
        let mut chunk = [0u8; 8192];
        loop {
            let left = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
            s.set_read_timeout(Some(left)).ok()?;
            match s.read(&mut chunk) {
                Ok(0) => return Some(buf),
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
    }

    /// The body of a GET of `path`; None on any failure or a status other than 200 (a 503 included).
    pub(super) fn get(&self, path: &str) -> Option<Vec<u8>> {
        body(&self.exchange("GET", path, "Accept: application/json\r\n")?)
    }

    /// A POST of `path` with no body and the dashboard's `Origin`: the status and the body's first line; None: no
    /// answer.
    pub(super) fn post(&self, path: &str) -> Option<(u16, String)> {
        let resp = self.exchange("POST", path, &format!("Origin: {}\r\nContent-Length: 0\r\n", self.origin()))?;
        let (h, at) = head(&resp)?;
        let text = String::from_utf8_lossy(&resp[at..]).lines().next().unwrap_or_default().trim().to_string();
        Some((h.status, text))
    }

    /// Opens a long GET of `path` (`Accept: text/event-stream`, `Last-Event-ID` when given) and reads its head. Returns
    /// the stream (no read timeout set), the head, and the body bytes that came with it. None: no connection, no head.
    pub(super) fn open(&self, path: &str, last_id: Option<&str>) -> Option<(TcpStream, Head, Vec<u8>)> {
        let mut s = self.connect(TIMEOUT).ok()?;
        let last = last_id.map(|id| format!("Last-Event-ID: {id}\r\n")).unwrap_or_default();
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}:{}\r\nAccept: text/event-stream\r\nCache-Control: no-cache\r\n{last}Connection: close\r\n\r\n",
            self.path(path),
            self.host,
            self.port
        );
        s.write_all(req.as_bytes()).ok()?;
        s.set_read_timeout(Some(TIMEOUT)).ok()?;
        let mut buf = Vec::with_capacity(1024);
        let mut chunk = [0u8; 4096];
        loop {
            if let Some((h, at)) = head(&buf) {
                buf.drain(..at);
                return Some((s, h, buf));
            }
            match s.read(&mut chunk) {
                Ok(0) => return None,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
            if buf.len() > HEAD_CAP {
                return None;
            }
        }
    }
}

/// The head of an HTTP/1.x response, and where its body starts; None while it is incomplete or not HTTP.
fn head(resp: &[u8]) -> Option<(Head, usize)> {
    let end = resp.windows(4).position(|w| w == b"\r\n\r\n")?;
    let text = std::str::from_utf8(&resp[..end]).ok()?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split_whitespace();
    if !first.next()?.starts_with("HTTP/1.") {
        return None;
    }
    let status = first.next()?.parse().ok()?;
    let chunked =
        lines.filter_map(|l| l.split_once(':')).any(|(k, v)| k.trim().eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked"));
    Some((Head { status, chunked }, end + 4))
}

/// The body of a whole HTTP/1.x response with status 200 (chunked or not).
fn body(resp: &[u8]) -> Option<Vec<u8>> {
    let (h, at) = head(resp)?;
    if h.status != 200 {
        return None;
    }
    if !h.chunked {
        return Some(resp[at..].to_vec());
    }
    let mut out = Vec::new();
    Dechunk::default().feed(&resp[at..], &mut out)?.then_some(out)
}

/// Incremental HTTP/1.1 chunked decoding: feed the body as it arrives, get the payload out.
#[derive(Debug, Default)]
pub(super) struct Dechunk {
    state: Chunk,
    line: Vec<u8>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Chunk {
    /// Reading a chunk-size line.
    #[default]
    Size,
    /// This many payload bytes to go.
    Data(usize),
    /// The CRLF after a chunk's payload.
    DataEnd,
    /// The trailer lines after the last chunk, up to an empty one.
    Trailer,
    Done,
}

impl Dechunk {
    /// Takes the next bytes of a chunked body, appending the payload to `out`. Some(true): the last chunk and its
    /// trailer came (what follows is ignored); None: malformed.
    pub(super) fn feed(&mut self, mut input: &[u8], out: &mut Vec<u8>) -> Option<bool> {
        while !input.is_empty() {
            match self.state {
                Chunk::Done => break,
                Chunk::Data(n) => {
                    let k = n.min(input.len());
                    out.extend_from_slice(&input[..k]);
                    input = &input[k..];
                    self.state = if k == n { Chunk::DataEnd } else { Chunk::Data(n - k) };
                }
                Chunk::Size | Chunk::DataEnd | Chunk::Trailer => {
                    let Some(nl) = input.iter().position(|&b| b == b'\n') else {
                        self.line.extend_from_slice(input);
                        if self.line.len() > CHUNK_LINE_CAP {
                            return None;
                        }
                        break;
                    };
                    self.line.extend_from_slice(&input[..nl]);
                    input = &input[nl + 1..];
                    if self.line.len() > CHUNK_LINE_CAP {
                        return None;
                    }
                    let line = self.line.strip_suffix(b"\r").unwrap_or(&self.line);
                    self.state = match self.state {
                        Chunk::Size => {
                            let size = std::str::from_utf8(line).ok()?.split(';').next()?.trim();
                            match usize::from_str_radix(size, 16).ok()? {
                                0 => Chunk::Trailer,
                                n => Chunk::Data(n),
                            }
                        }
                        Chunk::DataEnd if line.is_empty() => Chunk::Size,
                        Chunk::DataEnd => return None,
                        _ if line.is_empty() => Chunk::Done,
                        _ => Chunk::Trailer,
                    };
                    self.line.clear();
                }
            }
        }
        Some(self.state == Chunk::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_name_the_host_port_and_base_path() {
        let t = |host: &str, port, base: &str| Some(Target { host: host.into(), port, base: base.into() });
        assert_eq!(Target::parse("http://127.0.0.1:8790"), t("127.0.0.1", 8790, ""));
        assert_eq!(Target::parse("http://127.0.0.1:8790/"), t("127.0.0.1", 8790, ""));
        assert_eq!(Target::parse("http://localhost/ue2/"), t("localhost", 80, "/ue2"));
        assert_eq!(Target::parse("http://[::1]:8790"), t("[::1]", 8790, ""));
        assert_eq!(Target::parse("https://127.0.0.1:8790"), None);
        assert_eq!(Target::parse("http://:8790"), None);
        assert_eq!(Target::parse("http://host:port"), None);
        let t = Target::parse("http://localhost/ue2/").unwrap();
        assert_eq!((t.path("/data?since=1"), t.origin()), ("/ue2/data?since=1".to_string(), "http://localhost:80".to_string()));
    }

    #[test]
    fn responses_give_their_body_plain_or_chunked() {
        let plain = b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"status\": {}}";
        assert_eq!(body(plain).as_deref(), Some(&b"{\"status\": {}}"[..]));
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"st\r\nA;x=y\r\natus\": {}}\r\n0\r\n\r\n";
        assert_eq!(body(chunked).as_deref(), Some(&b"{\"status\": {}}"[..]));
        assert_eq!(body(b"HTTP/1.1 404 Not Found\r\n\r\nnope"), None);
        assert_eq!(body(b"HTTP/1.1 503 Service Unavailable\r\n\r\ntoo many live clients\n"), None, "a 503 is no answer");
        assert_eq!(body(b"HTTP/1.1 200 OK\r\n"), None, "cut off in the head");
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\nshort"), None, "cut off in a chunk");
        assert_eq!(head(b"HTTP/1.1 403 Forbidden\r\nX: y\r\n\r\nno"), Some((Head { status: 403, chunked: false }, 32)));
    }

    #[test]
    fn dechunking_takes_the_body_in_any_pieces() {
        let wire = b"5\r\nhello\r\n1;ext\r\n \r\nC\r\nworld, again\r\n0\r\nX-Trailer: 1\r\n\r\nignored";
        let mut whole = Vec::new();
        assert_eq!(Dechunk::default().feed(wire, &mut whole), Some(true));
        assert_eq!(whole, b"hello world, again");
        let end = wire.len() - b"ignored".len();
        for cut in 1..wire.len() {
            let (mut d, mut out) = (Dechunk::default(), Vec::new());
            assert_eq!(d.feed(&wire[..cut], &mut out), Some(cut >= end), "cut at {cut}");
            assert_eq!(d.feed(&wire[cut..], &mut out), Some(true));
            assert_eq!(out, whole, "cut at {cut}");
        }
        assert_eq!(Dechunk::default().feed(b"zz\r\n", &mut Vec::new()), None, "not hex");
        assert_eq!(Dechunk::default().feed(b"2\r\nabX\r\n", &mut Vec::new()), None, "no CRLF after the payload");
        assert_eq!(Dechunk::default().feed(&[b'1'; 2000], &mut Vec::new()), None, "endless size line");
    }
}
