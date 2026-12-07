//! `config.toml`: `%APPDATA%\rusty-island\config.toml` on Windows, `~/.config/rusty-island/config.toml` on Linux.
//! Every key is optional; a missing or broken file means the defaults.

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    /// "auto", "ko" or "en".
    pub language: String,
    pub island: Island,
    pub agent: Agent,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Island {
    /// Pixels (at 100 % scale) between the screen's top edge and the island; 0 hangs it from the edge like a notch. Linux: a negative value sits it over a
    /// bar's reserved strip (niri-notch-rs used -49 for Waybar).
    pub top: i32,
    /// Drop a notification from the system once the island has shown it. Default: yes on Linux (mako's card is a
    /// duplicate), no on Windows (it would empty the user's notification history).
    pub dismiss_shown: Option<bool>,
    /// The text size in the open island, in pixels at 100 %.
    pub font_px: f32,
    /// How much bigger than the display's scale the notch is drawn (1.25 = 125 %). Unset on Windows: WinRust's UI
    /// scale (Settings > Size > Scale), so the notch stays as tall as the Mac menu bar.
    pub scale: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Agent {
    /// The coding agent the control center's "AI" actions run.
    pub command: String,
}

impl Default for Config {
    fn default() -> Self {
        Self { language: "auto".into(), island: Island::default(), agent: Agent::default() }
    }
}

impl Default for Island {
    fn default() -> Self {
        Self { top: 0, dismiss_shown: None, font_px: 13.0, scale: None }
    }
}

impl Default for Agent {
    fn default() -> Self {
        Self { command: "claude".into() }
    }
}

impl Config {
    /// The config in `text`; None when it does not parse (the caller keeps the defaults and may say why).
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_means_defaults() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
    }

    #[test]
    fn partial_files_keep_the_other_defaults() {
        let c = Config::parse("language = \"ko\"\n[island]\ntop = -49\n").unwrap();
        assert_eq!(c.language, "ko");
        assert_eq!(c.island.top, -49);
        assert_eq!(c.island.font_px, 13.0);
        assert_eq!(c.agent.command, "claude");
    }

    #[test]
    fn broken_files_are_an_error() {
        assert!(Config::parse("language = ").is_err());
    }
}
