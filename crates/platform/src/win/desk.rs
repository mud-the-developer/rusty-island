//! What the island shows, read from Windows every half second (notifications when a toast pops up, see `toasts`) in a worker thread: the front app, the media session,
//! the notifications Windows keeps, and the virtual desktops. Plus the actions that change them.
//!
//! The notification and media calls follow WinRust's topbar (`notif.rs`, `quick.rs`; MIT / Apache-2.0).

use island_core::{Icon, Media, Note, Snapshot};
use std::collections::HashMap;
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    UI::Notifications::{
        KnownNotificationBindings, Management::UserNotificationListener, Management::UserNotificationListenerAccessStatus, NotificationKinds, UserNotification,
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND},
    Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
    System::{
        Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegGetValueW},
        Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::{
        Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VK_CONTROL, VK_LEFT, VK_LWIN, VK_RIGHT,
        },
        WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId},
    },
};

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

pub(crate) fn com() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
}

/// The reader's memory between looks.
pub struct Reader {
    own: HWND,
    names: HashMap<String, String>,
    last_app: (String, String),
    /// Toasts read before, by id: reading one costs several ms, listing them all costs about as much as one.
    parsed: HashMap<u32, Note>,
    /// Each app's logo, read once (None: it has none).
    icons: HashMap<String, Option<Icon>>,
    looks: u32,
    last_notes: Vec<Note>,
    /// Look once more after a poke.
    recheck: bool,
    /// The current track's cover and colour, read once per track: (track, tries, cover, colour).
    cover: (String, u8, Option<Icon>, Option<[u8; 3]>),
}

/// The newest notifications the island lists; older ones stay in Windows' own notification center.
const KEEP: usize = 30;

impl Reader {
    #[must_use]
    pub fn new(own: HWND) -> Self {
        Self {
            own,
            names: HashMap::new(),
            last_app: Default::default(),
            parsed: HashMap::new(),
            icons: HashMap::new(),
            looks: 0,
            last_notes: Vec::new(),
            recheck: false,
            cover: Default::default(),
        }
    }

    pub fn read(&mut self) -> Snapshot {
        let (app, title) = self.front();
        let (workspaces, active_workspace) = desktops();
        let media = self.media();
        Snapshot { app, title, media, notes: self.notes(), workspaces, active_workspace }
    }

    /// One part of `read`, for the leak probe: "front", "desktops", "media", "notes" (listed every time) or "read".
    #[doc(hidden)]
    pub fn probe(&mut self, part: &str) {
        match part {
            "front" => drop(self.front()),
            "desktops" => drop(desktops()),
            "media" => drop(self.media()),
            "notes" => drop(self.read_notes()),
            "list" => drop(toasts()),
            "parse" => {
                // every toast as if new: its text and its app's picture read again
                self.parsed.clear();
                self.icons.clear();
                drop(self.read_notes());
            }
            "icon" => {
                if let Some(list) = toasts() {
                    for (_, t) in list.iter().take(3) {
                        drop(logo(t));
                    }
                }
            }
            "thread" => {
                // what a dismiss or a media button does: a thread of its own with COM
                let _ = std::thread::spawn(|| {
                    com();
                    dismiss(u64::from(u32::MAX));
                })
                .join();
            }
            "decode" => {
                // a cover's decoding, from the picture in RI_PROBE_IMAGE
                use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
                let Some(bytes) = std::env::var_os("RI_PROBE_IMAGE").and_then(|p| std::fs::read(p).ok()) else { return };
                let Ok(mem) = InMemoryRandomAccessStream::new() else { return };
                let Ok(w) = DataWriter::CreateDataWriter(&mem) else { return };
                let _ = w.WriteBytes(&bytes);
                let _ = w.StoreAsync().and_then(|a| a.join());
                let _ = w.DetachStream();
                let _ = mem.Seek(0);
                if let Ok(stream) = windows::core::Interface::cast(&mem) {
                    drop(decode(&stream));
                }
            }
            "cover" => {
                self.cover = Default::default(); // as if the track changed: decode its cover again
                drop(self.media());
            }
            "access" => drop(UserNotificationListener::Current().and_then(|l| l.GetAccessStatus())),
            _ => drop(self.read()),
        }
    }

    /// The front window's app and title. Shell surfaces (the taskbar, WinRust's bars, this island) keep the last one.
    fn front(&mut self) -> (String, String) {
        let w = unsafe { GetForegroundWindow() };
        if w.is_null() || w == self.own {
            return self.last_app.clone();
        }
        let mut buf = [0u16; 256];
        let n = unsafe { GetClassNameW(w, buf.as_mut_ptr(), 256) }.max(0) as usize;
        let class = from_wide(&buf[..n]);
        if matches!(class.as_str(), "Progman" | "WorkerW") {
            self.last_app = Default::default();
            return self.last_app.clone();
        }
        if class.starts_with("Shell_") || class.starts_with("topbar") || class == "Windows.UI.Core.CoreWindow" || class == "XamlExplorerHostIslandWindow" {
            return self.last_app.clone();
        }
        let mut tb = [0u16; 512];
        let n = unsafe { GetWindowTextW(w, tb.as_mut_ptr(), 512) }.max(0) as usize;
        let title = from_wide(&tb[..n]);
        let path = exe(w);
        let app = if path.to_ascii_lowercase().ends_with("applicationframehost.exe") {
            title.clone() // a Store app inside its frame: the frame's title is the app's name
        } else {
            self.names.entry(path.clone()).or_insert_with(|| app_name(&path)).clone()
        };
        self.last_app = (app, title);
        self.last_app.clone()
    }

    /// Windows' notifications, newest first. Asks Windows when a toast may have come (see `toasts`), once more a look
    /// later in case the list lags the popup, and every 15 s for toasts that never pop up. Listing them is the
    /// costliest thing here.
    fn notes(&mut self) -> Vec<Note> {
        self.looks = self.looks.wrapping_add(1);
        let poked = super::toasts::DIRTY.swap(false, std::sync::atomic::Ordering::Relaxed);
        if poked || self.recheck || self.looks % 30 == 1 {
            self.recheck = poked;
            if let Some(list) = self.read_notes() {
                self.last_notes = list;
            }
        }
        self.last_notes.clone()
    }

    fn read_notes(&mut self) -> Option<Vec<Note>> {
        let list = toasts()?;
        let list = &list[..list.len().min(KEEP)];
        self.parsed.retain(|id, _| list.iter().any(|n| n.0 == *id));
        Some(
            list.iter()
                .filter_map(|(id, toast)| {
                    if !self.parsed.contains_key(id) {
                        let mut n = note(*id, toast).ok()?;
                        n.icon = self.icons.entry(n.app.clone()).or_insert_with(|| logo(toast)).clone();
                        self.parsed.insert(*id, n);
                    }
                    self.parsed.get(id).cloned()
                })
                .collect(),
        )
    }
}

/// The process image of the window's owner.
fn exe(w: HWND) -> String {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(w, &mut pid) };
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) } != 0;
    unsafe { CloseHandle(h) };
    if ok { String::from_utf16_lossy(&buf[..len as usize]) } else { String::new() }
}

/// The program's FileDescription ("Firefox", "Windows Terminal"), or its file name without ".exe".
fn app_name(path: &str) -> String {
    let stem = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    description(path).filter(|d| !d.trim().is_empty() && d.chars().count() <= 40).unwrap_or(stem)
}

fn description(path: &str) -> Option<String> {
    let p = wide(path);
    let size = unsafe { GetFileVersionInfoSizeW(p.as_ptr(), std::ptr::null_mut()) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(p.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let query = |q: &str| -> Option<(*const u8, u32)> {
        let mut ptr = std::ptr::null_mut();
        let mut len = 0;
        let q = wide(q);
        (unsafe { VerQueryValueW(data.as_ptr().cast(), q.as_ptr(), &mut ptr, &mut len) } != 0 && len > 0).then_some((ptr as *const u8, len))
    };
    let (t, tl) = query("\\VarFileInfo\\Translation")?;
    let pairs: Vec<(u16, u16)> = (0..(tl as usize / 4)).map(|i| unsafe { (*(t as *const u16).add(i * 2), *(t as *const u16).add(i * 2 + 1)) }).collect();
    pairs.into_iter().chain([(0x0409, 0x04b0)]).find_map(|(lang, cp)| {
        let (s, len) = query(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"))?;
        let chars = unsafe { std::slice::from_raw_parts(s as *const u16, len as usize) };
        Some(from_wide(chars).trim().to_string())
    })
}

fn session() -> Option<Session> {
    Manager::RequestAsync().ok()?.join().ok()?.GetCurrentSession().ok()
}

impl Reader {
    /// The song the system's media session plays: title, artist, the player, where it is, and its cover (read once
    /// per track; a player may send the cover a moment after the title, so a few looks try again).
    fn media(&mut self) -> Option<Media> {
        let s = session()?;
        let p = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let playing = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|st| st == Status::Playing);
        let title = p.Title().map(|t| t.to_string()).unwrap_or_default();
        let artist = p.Artist().map(|t| t.to_string()).unwrap_or_default();
        if title.is_empty() && artist.is_empty() {
            return None;
        }
        let app = s.SourceAppUserModelId().map(|a| player_name(&a.to_string())).unwrap_or_default();
        let track = format!("{app}|{title}|{artist}");
        if self.cover.0 != track {
            self.cover = (track, 0, None, None);
        }
        if self.cover.2.is_none() && self.cover.1 < 6 {
            self.cover.1 += 1;
            if let Some(art) = cover(&p) {
                self.cover.3 = Some(island_core::tint_of(&art.rgba));
                self.cover.2 = Some(art);
            }
        }
        // 100 ns ticks; the update time counts from 1601
        let (mut position_ms, mut duration_ms, mut updated_ms) = (0, 0, 0);
        if let Ok(t) = s.GetTimelineProperties() {
            let ms = |d: windows::Foundation::TimeSpan| u64::try_from(d.Duration / 10_000).unwrap_or(0);
            let start = t.StartTime().map_or(0, ms);
            position_ms = t.Position().map_or(0, ms).saturating_sub(start);
            duration_ms = t.EndTime().map_or(0, ms).saturating_sub(start);
            updated_ms = t.LastUpdatedTime().map_or(0, |d| d.UniversalTime / 10_000 - 11_644_473_600_000);
        }
        Some(Media { title, artist, playing, app, art: self.cover.2.clone(), tint: self.cover.3, position_ms, duration_ms, updated_ms })
    }
}

/// The player's name from its app id: "Spotify.exe", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "MSEdge".
fn player_name(aumid: &str) -> String {
    let id = aumid.rsplit('!').next().unwrap_or(aumid);
    let id = id.strip_suffix(".exe").or_else(|| id.strip_suffix(".EXE")).unwrap_or(id);
    let low = id.to_ascii_lowercase();
    let known = [("spotify", "Spotify"), ("msedge", "Edge"), ("chrome", "Chrome"), ("firefox", "Firefox"), ("zunemusic", "Media Player"), ("vlc", "VLC")];
    if let Some((_, name)) = known.iter().find(|(k, _)| low.contains(k)) {
        return (*name).to_string();
    }
    let mut c = id.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// The side of a cached cover: enough for the player's 64 px square at 250 %.
const COVER: u32 = 160;

/// The track's cover, decoded by Windows (players send JPEG or PNG) and scaled to `COVER` on its short side.
fn cover(p: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties) -> Option<Icon> {
    use windows::{Storage::Streams::IRandomAccessStream, core::Interface};
    let stream = p.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
    let stream: IRandomAccessStream = stream.cast().ok()?;
    decode(&stream)
}

/// A picture in `stream` (JPEG, PNG…), decoded by Windows and scaled to `COVER` on its short side.
fn decode(stream: &windows::Storage::Streams::IRandomAccessStream) -> Option<Icon> {
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode,
    };
    let dec = BitmapDecoder::CreateAsync(stream).ok()?.join().ok()?;
    // the transform scales the picture as stored, before any EXIF turn: scale the stored size, and take width and
    // height the other way round for the result when the picture is turned a quarter
    let (w, h) = (dec.PixelWidth().ok()?, dec.PixelHeight().ok()?);
    if w == 0 || h == 0 {
        return None;
    }
    let turned = dec.OrientedPixelWidth().ok()? != w;
    let k = (COVER as f32 / w.min(h) as f32).min(1.0);
    let (sw, sh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
    let t = BitmapTransform::new().ok()?;
    t.SetScaledWidth(sw).ok()?;
    t.SetScaledHeight(sh).ok()?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant).ok()?;
    let data = dec
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Rgba8,
            BitmapAlphaMode::Premultiplied,
            &t,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .ok()?
        .join()
        .ok()?;
    let px = data.DetachPixelData().ok()?;
    let (ow, oh) = if turned { (sh, sw) } else { (sw, sh) };
    (px.len() == (ow * oh * 4) as usize).then(|| Icon { w: ow, h: oh, rgba: px.to_vec().into() })
}

/// Plays or pauses, or skips to the previous or next track, in the current media session.
pub fn media(fx: &island_core::island::Effect) {
    use island_core::island::Effect;
    let Some(s) = session() else { return };
    let _ = match fx {
        Effect::MediaPrev => s.TrySkipPreviousAsync(),
        Effect::MediaNext => s.TrySkipNextAsync(),
        _ => s.TryTogglePlayPauseAsync(),
    }
    .and_then(|a| a.join());
}

fn note(id: u32, n: &UserNotification) -> windows::core::Result<Note> {
    let texts = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?.GetTextElements()?;
    let parts: Vec<String> = texts.into_iter().filter_map(|t| t.Text().ok().map(|s| s.to_string())).filter(|s| !s.trim().is_empty()).collect();
    let app = n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|s| s.to_string()).unwrap_or_default();
    // 100 ns ticks since 1601
    let at = n.CreationTime().map_or(0, |t| t.UniversalTime / 10_000_000 - 11_644_473_600);
    let (title, body) = match parts.split_first() {
        Some((t, rest)) => (island_core::text::one_line(&[t]), island_core::text::one_line(rest)),
        None => (String::new(), String::new()),
    };
    Ok(Note { id: u64::from(id), app, title, body, at, icon: None })
}

/// The side of a cached logo: enough for a 30 px square at 200 %.
const LOGO: u32 = 64;

/// The app's picture: its icon as the Start menu shows it, else the logo Windows keeps for its notifications.
fn logo(n: &UserNotification) -> Option<Icon> {
    let aumid = n.AppInfo().ok()?.AppUserModelId().ok()?.to_string();
    shell_icon(&aumid).or_else(|| store_logo(n))
}

/// The icon of `shell:AppsFolder\<aumid>`, the app as the Start menu lists it (desktop apps too, which have no
/// notification logo), `LOGO` pixels square.
fn shell_icon(aumid: &str) -> Option<Icon> {
    use windows::{
        Win32::{
            Foundation::SIZE,
            UI::Shell::{FOLDERID_AppsFolder, IShellItemImageFactory, KF_FLAG_DEFAULT, SHCreateItemInKnownFolder, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY},
        },
        core::HSTRING,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC,
    };
    let factory: IShellItemImageFactory = unsafe { SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, &HSTRING::from(aumid)) }.ok()?;
    let side = LOGO as i32;
    let hb = unsafe { factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK) }.ok()?;
    let hb = hb.0;
    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    let got = unsafe { GetObjectW(hb, std::mem::size_of::<BITMAP>() as i32, (&raw mut bm).cast()) };
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    let mut px = vec![0u8; (w.max(0) * h.max(0) * 4) as usize];
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..unsafe { std::mem::zeroed() }
        },
        ..unsafe { std::mem::zeroed() }
    };
    let rows = if got == 0 || w <= 0 || h <= 0 {
        0
    } else {
        let dc = unsafe { GetDC(std::ptr::null_mut()) };
        let rows = unsafe { GetDIBits(dc, hb, 0, h as u32, px.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS) };
        unsafe { ReleaseDC(std::ptr::null_mut(), dc) };
        rows
    };
    unsafe { DeleteObject(hb) };
    if rows == 0 {
        return None;
    }
    // BGRA to RGBA; an icon without alpha is opaque; straight alpha is premultiplied
    let no_alpha = px.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
    let straight = px.as_chunks::<4>().0.iter().any(|p| p[0].max(p[1]).max(p[2]) > p[3]);
    for p in px.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        if no_alpha {
            p[3] = 255;
        } else if straight {
            for c in 0..3 {
                p[c] = (u16::from(p[c]) * u16::from(p[3]) / 255) as u8;
            }
        }
    }
    if px.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        return None;
    }
    let pm = island_draw::Pixmap::from_vec(px, island_draw::IntSize::from_wh(w as u32, h as u32)?)?;
    let pm = island_draw::shrink(pm, LOGO);
    Some(Icon { w: pm.width(), h: pm.height(), rgba: pm.data().into() })
}

/// The logo a Store app gives Windows for its notifications (a PNG), at most `LOGO` pixels square.
fn store_logo(n: &UserNotification) -> Option<Icon> {
    use windows::{Foundation::Size, Storage::Streams::DataReader};
    let stream = n.AppInfo().ok()?.DisplayInfo().ok()?.GetLogo(Size { Width: LOGO as f32, Height: LOGO as f32 }).ok()?.OpenReadAsync().ok()?.join().ok()?;
    let size = u32::try_from(stream.Size().ok()?).ok().filter(|s| (1..4_000_000).contains(s))?;
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size).ok()?.join().ok()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).ok()?;
    let pm = island_draw::Pixmap::decode_png(&buf).ok()?;
    let pm = island_draw::shrink(pm, LOGO);
    Some(Icon { w: pm.width(), h: pm.height(), rgba: pm.data().into() })
}

/// Windows' toasts with their ids, newest first, not read yet. None when the user has not allowed notification access.
fn toasts() -> Option<Vec<(u32, UserNotification)>> {
    let l = UserNotificationListener::Current().ok()?;
    if l.GetAccessStatus().ok()? != UserNotificationListenerAccessStatus::Allowed {
        return None;
    }
    let all = l.GetNotificationsAsync(NotificationKinds::Toast).ok()?.join().ok()?;
    let mut v: Vec<_> = all.into_iter().filter_map(|n| Some((n.Id().ok()?, n))).collect();
    v.reverse();
    Some(v)
}

/// Removes notification `id` from Windows, and has the list read again.
pub fn dismiss(id: u64) {
    let Ok(id) = u32::try_from(id) else { return };
    if let Ok(l) = UserNotificationListener::Current() {
        let _ = l.RemoveNotification(id);
    }
    super::toasts::poke();
}

/// Brings up the app that sent notification `id`, as clicking it in the notification center would (without the
/// toast's own action, which only its app can run).
pub fn open_app(id: u64) {
    let Some(aumid) = toasts().and_then(|l| l.into_iter().find(|n| u64::from(n.0) == id)).and_then(|(_, n)| n.AppInfo().ok()?.AppUserModelId().ok()) else {
        return;
    };
    let _ = std::process::Command::new("explorer.exe").arg(format!("shell:AppsFolder\\{aumid}")).spawn();
}

const DESKTOPS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";

fn reg(key: &str, value: &str, kind: u32) -> Option<Vec<u8>> {
    let (k, v) = (wide(key), wide(value));
    let mut size = 0u32;
    let get = |buf: *mut u8, size: &mut u32| unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), kind, std::ptr::null_mut(), buf.cast(), size) };
    if get(std::ptr::null_mut(), &mut size) != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    (get(buf.as_mut_ptr(), &mut size) == 0).then(|| {
        buf.truncate(size as usize);
        buf
    })
}

fn guid(b: &[u8]) -> String {
    let d1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let d2 = u16::from_le_bytes([b[4], b[5]]);
    let d3 = u16::from_le_bytes([b[6], b[7]]);
    format!("{{{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}", b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15])
}

/// The virtual desktops' names ("1", "2" when unnamed) and the current one's index.
fn desktops() -> (Vec<String>, usize) {
    let Some(ids) = reg(DESKTOPS, "VirtualDesktopIDs", RRF_RT_REG_BINARY) else { return (vec!["1".into()], 0) };
    let current = reg(DESKTOPS, "CurrentVirtualDesktop", RRF_RT_REG_BINARY);
    let mut active = 0;
    let names = ids
        .as_chunks::<16>()
        .0
        .iter()
        .enumerate()
        .map(|(i, id)| {
            if current.as_deref() == Some(&id[..]) {
                active = i;
            }
            reg(&format!("{DESKTOPS}\\Desktops\\{}", guid(id)), "Name", RRF_RT_REG_SZ)
                .map(|b| from_wide(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()))
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| (i + 1).to_string())
        })
        .collect::<Vec<_>>();
    if names.is_empty() { (vec!["1".into()], 0) } else { (names, active) }
}

/// Ctrl+Win+Left/Right: Windows' own shortcut for the previous / next virtual desktop.
pub fn switch_desktop(next: bool) {
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: KEYEVENTF_EXTENDEDKEY | if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 },
        },
    };
    let arrow = if next { VK_RIGHT } else { VK_LEFT };
    let seq = [key(VK_CONTROL, false), key(VK_LWIN, false), key(arrow, false), key(arrow, true), key(VK_LWIN, true), key(VK_CONTROL, true)];
    unsafe { SendInput(seq.len() as u32, seq.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_ids_read_like_the_registry_keys() {
        let b = [0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0xCD, 0xAB, 1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(guid(&b), "{12345678-1234-ABCD-0102-030405060708}");
    }
}
