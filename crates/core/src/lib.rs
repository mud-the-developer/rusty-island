//! Platform-neutral logic of rusty-island. No I/O here: everything is a pure function of its inputs, so it is tested
//! without a desktop. The platform crates feed events in and carry the effects out.

pub mod activity;
pub mod bar;
pub mod companion;
pub mod config;
pub mod control;
pub mod dock;
pub mod drawer;
pub mod emoji;
pub mod i18n;
pub mod island;
pub mod launcher;
pub mod menu;
pub mod paseo;
pub mod spring;
pub mod text;

/// What the platform reads from the desktop, every half second or on a change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// The focused window's app name ("Firefox"), empty on the desktop.
    pub app: String,
    /// The focused window's title.
    pub title: String,
    pub media: Option<Media>,
    /// The notifications the system keeps (Windows' notification center, mako's list), newest first.
    pub notes: Vec<Note>,
    /// Workspace names (niri workspaces, Windows virtual desktops), at least one.
    pub workspaces: Vec<String>,
    pub active_workspace: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// The player ("Spotify"), empty when unknown.
    pub app: String,
    /// The album cover, when the player gives one.
    pub art: Option<Icon>,
    /// A colour taken from the cover, for the progress bar and the level bars.
    pub tint: Option<[u8; 3]>,
    /// Where the track was at `updated_ms` (Unix ms), and how long it is; 0 when the player does not say.
    pub position_ms: u64,
    pub duration_ms: u64,
    pub updated_ms: i64,
}

/// One notification.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Note {
    /// Platform id: a Windows notification id, a mako id.
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    /// When it came, in Unix seconds; 0 when the system does not say.
    pub at: i64,
    /// The app's own picture, when the system has one.
    pub icon: Option<Icon>,
    /// Linux: the `urgency` hint (Normal elsewhere). Do not disturb lets critical ones through.
    pub urgency: Urgency,
    /// Linux: the `desktop-entry` hint without `.desktop` (None elsewhere). Dock badges match it to an app id.
    pub desktop_entry: Option<String>,
}

/// A notification's urgency: the spec's `urgency` hint (0 low, 1 normal, 2 critical).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

/// A picture: premultiplied RGBA, `w` × `h`. Shared between notifications of one app; two are equal when they are
/// the same picture, so comparing snapshots does not compare pixels.
#[derive(Debug, Clone)]
pub struct Icon {
    pub w: u32,
    pub h: u32,
    pub rgba: std::sync::Arc<[u8]>,
}

impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.rgba, &other.rgba)
    }
}

impl Eq for Icon {}

impl Media {
    /// How far into the track it is at `now_ms` (Unix ms): the player says where it was, and while it plays the
    /// clock moves it on.
    #[must_use]
    pub fn position_at(&self, now_ms: i64) -> u64 {
        let ran = if self.playing && self.updated_ms > 0 { u64::try_from(now_ms - self.updated_ms).unwrap_or(0) } else { 0 };
        let p = self.position_ms + ran;
        if self.duration_ms > 0 { p.min(self.duration_ms) } else { p }
    }

    /// "Artist — Title", or just the title.
    #[must_use]
    pub fn line(&self) -> String {
        match (self.artist.trim(), self.title.trim()) {
            ("", t) => t.to_string(),
            (a, "") => a.to_string(),
            (a, t) => format!("{a} — {t}"),
        }
    }
}

/// "3:07", or "1:02:03" past an hour.
#[must_use]
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// A colour for the player from its cover (premultiplied RGBA): the average of the colourful pixels, lifted so it
/// reads on black. Grey covers give a soft white.
#[must_use]
pub fn tint_of(rgba: &[u8]) -> [u8; 3] {
    let (mut sum, mut n) = ([0u64; 3], 0u64);
    for p in rgba.as_chunks::<4>().0 {
        if p[3] < 200 {
            continue;
        }
        let (hi, lo) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
        // colourful and not too dark count four times as much as the rest
        let w = if hi > 60 && hi - lo > 40 { 4 } else { 1 };
        for c in 0..3 {
            sum[c] += u64::from(p[c]) * w;
        }
        n += w;
    }
    if n == 0 {
        return [235, 235, 240];
    }
    let avg = sum.map(|v| (v / n) as f32);
    let hi = avg[0].max(avg[1]).max(avg[2]).max(1.0);
    let lo = avg[0].min(avg[1]).min(avg[2]);
    if hi - lo < 18.0 {
        return [235, 235, 240];
    }
    // brightest channel to 255, the others pulled up a little so dark covers still glow
    avg.map(|c| (c / hi * 225.0 + 30.0).min(255.0) as u8)
}

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn the_clock_moves_the_position_on_only_while_playing() {
        let mut m = Media { position_ms: 10_000, duration_ms: 60_000, updated_ms: 1_000, playing: true, ..Media::default() };
        assert_eq!(m.position_at(4_000), 13_000);
        assert_eq!(m.position_at(999_000), 60_000, "never past the end");
        m.playing = false;
        assert_eq!(m.position_at(4_000), 10_000);
        assert_eq!(clock(187_000), "3:07");
        assert_eq!(clock(3_723_000), "1:02:03");
    }

    #[test]
    fn a_red_cover_gives_a_red_tint_and_a_grey_one_white() {
        let red: Vec<u8> = [200u8, 30, 40, 255].repeat(16);
        let t = tint_of(&red);
        assert!(t[0] == 255 && t[1] < 80, "{t:?}");
        assert_eq!(tint_of(&[90u8, 90, 90, 255].repeat(16)), [235, 235, 240]);
    }
}
