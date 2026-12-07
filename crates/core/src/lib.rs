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
    pub notification: Option<Note>,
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

/// The newest notification, and how many are waiting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Note {
    /// Platform id: a Windows notification id, a mako id.
    pub id: u64,
    pub app: String,
    pub text: String,
    pub count: usize,
}

impl Note {
    /// Identifies what is shown: a new notification or a changed count opens the island again.
    #[must_use]
    pub fn sig(&self) -> String {
        format!("{}:{}:{}", self.count, self.id, self.text)
    }
}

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
