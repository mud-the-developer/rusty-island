//! Platform-neutral logic of rusty-island. No I/O here: everything is a pure function of its inputs, so it is tested
//! without a desktop. The platform crates feed events in and carry the effects out.

pub mod companion;
pub mod config;
pub mod i18n;
pub mod island;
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
