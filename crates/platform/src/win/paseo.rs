//! The companion's link to the Paseo daemon: a thread that keeps one WebSocket open (TLS through Windows' own
//! schannel), says hello with the daemon password from the Windows credential store, subscribes to the agents and
//! hands every useful message to the companion window. Allow / Deny go back through a channel.
//! When the daemon wants a password the user has not given (or a wrong one), Windows' own credential dialog asks for
//! it; the password is kept in the credential store ("rusty-island/paseo"), never in a file.

use island_core::paseo::{self, Incoming};
use std::{
    net::TcpStream,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel},
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

/// What the window asks the link to do.
pub enum Cmd {
    Answer {
        agent: String,
        request: String,
        allow: bool,
    },
    /// Ask for the password again (the user clicked the companion while it needs one).
    Login,
}

/// What the link tells the window (boxed on its way to the window, so the size gap costs nothing).
#[allow(clippy::large_enum_variant)]
pub enum Event {
    Msg(Incoming),
    /// The connection is down: "connecting", "password_required", "incorrect_password", or a short error.
    Down(String),
}

const TARGET: &str = "rusty-island/paseo";

/// Starts the link. `post` runs on the link's thread for each event (it posts to the window).
pub fn spawn(url: String, post: impl Fn(Event) + Send + 'static) -> Sender<Cmd> {
    let (tx, rx) = channel();
    super::named("paseo", move || run(&url, &rx, &post));
    tx
}

fn client_id() -> String {
    let host = std::env::var("COMPUTERNAME").unwrap_or_default().to_lowercase();
    format!("rusty-island-companion-{host}")
}

fn run(url: &str, rx: &Receiver<Cmd>, post: &dyn Fn(Event)) {
    let mut backoff = 1u64;
    loop {
        let password = match cred::read(TARGET) {
            Some(p) => Some(p),
            None => match ask(false, rx, post) {
                Some(p) => Some(p),
                None => continue, // asked again later (Login)
            },
        };
        post(Event::Down("connecting".into()));
        match session(url, password.as_deref(), rx, post) {
            End::Rejected(reason) if reason == "password_required" || reason == "incorrect_password" => {
                post(Event::Down(reason));
                // a stored password the daemon no longer takes: ask once with the "incorrect" hint
                let _ = ask(true, rx, post);
                backoff = 1;
                continue;
            }
            End::Rejected(reason) => post(Event::Down(reason)),
            End::Lost(why) => post(Event::Down(why)),
            End::WasUp => backoff = 1,
        }
        // wait before trying again; a Login skips the wait
        let deadline = Instant::now() + Duration::from_secs(backoff);
        backoff = (backoff * 2).min(30);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(Cmd::Login) => {
                    let _ = ask(false, rx, post);
                    break;
                }
                Ok(Cmd::Answer { .. }) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// Shows the password dialog; on a cancel, waits until the user asks again (Login). The password entered is stored.
fn ask(wrong: bool, rx: &Receiver<Cmd>, post: &dyn Fn(Event)) -> Option<String> {
    loop {
        if let Some(p) = cred::prompt(TARGET, wrong) {
            cred::write(TARGET, &p);
            return Some(p);
        }
        post(Event::Down("password_required".into()));
        loop {
            match rx.recv() {
                Ok(Cmd::Login) => break,
                Ok(Cmd::Answer { .. }) => {}
                Err(_) => std::process::exit(0), // the window is gone
            }
        }
    }
}

enum End {
    Rejected(String),
    Lost(String),
    /// It was connected for a while, then dropped: reconnect soon.
    WasUp,
}

fn session(url: &str, password: Option<&str>, rx: &Receiver<Cmd>, post: &dyn Fn(Event)) -> End {
    let mut ws = match tungstenite::connect(url) {
        Ok((ws, _)) => ws,
        Err(e) => return End::Lost(short(&e.to_string())),
    };
    set_timeout(&mut ws, Some(Duration::from_millis(500)));
    let send = |ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, s: String| ws.send(Message::text(s)).is_ok();
    if !send(&mut ws, paseo::hello(&client_id(), password, env!("CARGO_PKG_VERSION"))) {
        return End::Lost("hello".into());
    }
    let mut up = false;
    let mut last_ping = Instant::now();
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                if !paseo::worth_parsing(t.as_str()) {
                    continue;
                }
                match paseo::parse(t.as_str()) {
                    Incoming::Rejected { reason } => return End::Rejected(reason),
                    m @ Incoming::ServerInfo { .. } => {
                        up = true;
                        post(Event::Msg(m));
                        if !send(&mut ws, paseo::fetch_agents("agents")) {
                            return End::WasUp;
                        }
                    }
                    Incoming::Other => {}
                    m => post(Event::Msg(m)),
                }
            }
            Ok(Message::Close(_)) => return if up { End::WasUp } else { End::Lost("closed".into()) },
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return if up { End::WasUp } else { End::Lost(short(&e.to_string())) },
        }
        // between frames: the window's answers and a keep-alive
        loop {
            match rx.try_recv() {
                Ok(Cmd::Answer { agent, request, allow }) => {
                    if !send(&mut ws, paseo::answer(&agent, &request, allow)) {
                        return End::WasUp;
                    }
                }
                Ok(Cmd::Login) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => std::process::exit(0),
            }
        }
        if last_ping.elapsed() > Duration::from_secs(20) {
            last_ping = Instant::now();
            if !send(&mut ws, paseo::ping()) {
                return if up { End::WasUp } else { End::Lost("ping".into()) };
            }
        }
    }
}

fn set_timeout(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, t: Option<Duration>) {
    let tcp = match ws.get_mut() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::NativeTls(s) => s.get_mut(),
        _ => return,
    };
    let _ = tcp.set_read_timeout(t);
}

fn short(e: &str) -> String {
    e.chars().take(60).collect()
}

/// The Windows credential store and its password dialog.
mod cred {
    use super::super::desk::wide;
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CREDUI_FLAGS_ALWAYS_SHOW_UI, CREDUI_FLAGS_DO_NOT_PERSIST, CREDUI_FLAGS_GENERIC_CREDENTIALS,
        CREDUI_FLAGS_INCORRECT_PASSWORD, CREDUI_FLAGS_KEEP_USERNAME, CREDUI_INFOW, CredFree, CredReadW, CredUIPromptForCredentialsW, CredWriteW,
    };

    struct Credential(std::ptr::NonNull<CREDENTIALW>);

    impl Drop for Credential {
        fn drop(&mut self) {
            // SAFETY: this guard owns the single allocation returned by CredReadW.
            unsafe { CredFree(self.0.as_ptr().cast()) };
        }
    }

    // SAFETY: a non-null blob must be readable for size bytes during this call.
    unsafe fn decode_blob(blob: *const u8, size: u32) -> Option<String> {
        use windows_sys::Win32::Security::Credentials::CRED_MAX_CREDENTIAL_BLOB_SIZE;
        if blob.is_null() || size == 0 || size > CRED_MAX_CREDENTIAL_BLOB_SIZE || !size.is_multiple_of(2) {
            return None;
        }
        // Generic credentials are byte buffers, not necessarily aligned for u16.
        let bytes = unsafe { std::slice::from_raw_parts(blob, size as usize) };
        let units = bytes.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes);
        char::decode_utf16(units).collect::<Result<String, _>>().ok()
    }

    pub fn read(target: &str) -> Option<String> {
        let t = wide(target);
        let mut c: *mut CREDENTIALW = std::ptr::null_mut();
        if unsafe { CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut c) } == 0 {
            return None;
        }
        let credential = Credential(std::ptr::NonNull::new(c)?);
        // SAFETY: the successful read supplies the record and its blob until the guard frees both.
        unsafe {
            let cr = credential.0.as_ref();
            decode_blob(cr.CredentialBlob, cr.CredentialBlobSize)
        }
    }

    pub fn write(target: &str, password: &str) {
        let (t, user) = (wide(target), wide("paseo"));
        let mut blob: Vec<u16> = password.encode_utf16().collect();
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: t.as_ptr().cast_mut(),
            CredentialBlobSize: (blob.len() * 2) as u32,
            CredentialBlob: blob.as_mut_ptr().cast(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: user.as_ptr().cast_mut(),
            ..unsafe { std::mem::zeroed() }
        };
        unsafe { CredWriteW(&c, 0) };
        blob.fill(0);
    }

    /// Windows' credential dialog for the daemon password; None when cancelled.
    pub fn prompt(target: &str, wrong: bool) -> Option<String> {
        let (msg, caption) = if super::super::locale().starts_with("ko") {
            ("rusty-island 컴패니언이 Paseo 데몬에 연결하려면 비밀번호가 필요해요. Paseo 앱에서 쓰는 데몬 비밀번호를 입력하세요.", "Paseo 연결")
        } else {
            ("The rusty-island companion needs the Paseo daemon password (the one the Paseo app uses).", "Connect to Paseo")
        };
        let (msg, caption, t) = (wide(msg), wide(caption), wide(target));
        let info = CREDUI_INFOW {
            cbSize: std::mem::size_of::<CREDUI_INFOW>() as u32,
            hwndParent: std::ptr::null_mut(),
            pszMessageText: msg.as_ptr(),
            pszCaptionText: caption.as_ptr(),
            hbmBanner: std::ptr::null_mut(),
        };
        let mut user = [0u16; 514];
        for (d, s) in user.iter_mut().zip("paseo".encode_utf16()) {
            *d = s;
        }
        let mut pw = [0u16; 257];
        let mut save = 0;
        let mut flags = CREDUI_FLAGS_GENERIC_CREDENTIALS | CREDUI_FLAGS_ALWAYS_SHOW_UI | CREDUI_FLAGS_DO_NOT_PERSIST | CREDUI_FLAGS_KEEP_USERNAME;
        if wrong {
            flags |= CREDUI_FLAGS_INCORRECT_PASSWORD;
        }
        let r =
            unsafe { CredUIPromptForCredentialsW(&info, t.as_ptr(), std::ptr::null_mut(), 0, user.as_mut_ptr(), 514, pw.as_mut_ptr(), 257, &mut save, flags) };
        let n = pw.iter().position(|&c| c == 0).unwrap_or(pw.len());
        let out = (r == 0 && n > 0).then(|| String::from_utf16_lossy(&pw[..n]));
        pw.fill(0);
        out
    }

    #[cfg(test)]
    mod tests {
        use super::decode_blob;
        use windows_sys::Win32::Security::Credentials::CRED_MAX_CREDENTIAL_BLOB_SIZE;

        fn decode(bytes: &[u8]) -> Option<String> {
            // SAFETY: the pointer and size come from the same live slice.
            unsafe { decode_blob(bytes.as_ptr(), bytes.len() as u32) }
        }

        #[test]
        fn reads_unaligned_utf16_le_including_surrogate_pairs() {
            #[repr(align(2))]
            struct Buffer([u8; 9]);
            let bytes = Buffer([0, 0x41, 0, 0x00, 0xac, 0x01, 0xd8, 0x37, 0xdc]);
            assert_eq!(decode(&bytes.0[1..]).as_deref(), Some("A가𐐷"));
        }

        #[test]
        fn rejects_missing_truncated_and_invalid_blobs() {
            assert_eq!(unsafe { decode_blob(std::ptr::null(), 2) }, None);
            assert_eq!(decode(&[]), None);
            assert_eq!(decode(&[65, 0, 66]), None);
            assert_eq!(decode(&[0, 0xd8]), None);
            let limit = CRED_MAX_CREDENTIAL_BLOB_SIZE as usize;
            let bytes = vec![0; limit + 2];
            assert_eq!(decode(&bytes[..limit]).unwrap().len(), limit / 2);
            assert_eq!(decode(&bytes), None);
        }
    }
}
