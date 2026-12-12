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
    pub companion: Companion,
    /// Linux: the top bar. Parsed but unused on Windows.
    pub bar: Bar,
    /// Linux: the dock. Parsed but unused on Windows.
    pub dock: Dock,
    /// Linux: the UE DM dashboard the bar shows. Parsed but unused on Windows.
    pub ue: Ue,
    /// Linux: the cellular modem status. Parsed but unused on Windows.
    pub cell: Cell,
}

/// Linux: the top bar across the island's output (workspaces, app, tray, status items, clock).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Bar {
    pub enabled: bool,
}

/// Linux: the dock at the bottom centre of the island's output.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Dock {
    pub enabled: bool,
    /// The pinned apps in order, by app id (niri's `app_id`, also the `.desktop` file's name), compared without case.
    pub pins: Vec<String>,
    /// The icons' size in pixels at 100 %.
    pub icon_px: u32,
}

/// Linux: the ue2-gui dashboard whose `status` the bar shows and whose live log the notch's 5G activity follows.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Ue {
    /// The dashboard's base URL (`http://host:port`); empty hides the item and the 5G activity.
    pub url: String,
    /// The BLER alarm: `crc_bler_new_pct` at or above this for 5 log seconds in a row (at most once a minute).
    pub bler_alarm_pct: f32,
}

/// Linux: show ModemManager status when the bar is enabled.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Cell {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Island {
    /// Pixels (at 100 % scale) between the screen's top edge and the island; 0 hangs it from the edge like a notch. Linux: a negative value sits it over a
    /// bar's reserved strip (niri-notch-rs used -49 for Waybar).
    pub top: i32,
    /// Drop a notification from the system once the island has shown it. Default: no. On Windows it would empty the
    /// user's notification history; on Linux the island is the notification server, so its list is the history.
    pub dismiss_shown: Option<bool>,
    /// The text size in the open island, in pixels at 100 %.
    pub font_px: f32,
    /// How much bigger than the display's scale the notch is drawn (1.25 = 125 %). Unset on Windows: WinRust's UI
    /// scale (Settings > Size > Scale), so the notch stays as tall as the Mac menu bar.
    pub scale: Option<f32>,
    /// Linux: the output (connector name, "eDP-1") the island sits on; unset: the first output the compositor names.
    pub output: Option<String>,
    /// Linux: the font family for the island's text ("Noto Sans"), resolved through fontconfig; unset: "sans-serif".
    /// A Korean face and a symbol face follow it in the fallback chain.
    pub font: Option<String>,
    /// Linux: live activities in the notch (volume and brightness OSD, 한/EN flash, charging, low battery, the
    /// camera and microphone dots, 5G). Their readers run when this or `[bar] enabled` is on.
    pub activities: bool,
}

/// The desktop companion: a character you place anywhere that tells you what your Paseo agents do.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Companion {
    pub enabled: bool,
    /// The Paseo daemon's WebSocket, as the Paseo app connects to it ("wss://host.tailnet.ts.net/ws").
    /// The password is not here: the companion asks for it once and keeps it in the system's credential store.
    pub url: String,
    /// The character's size in pixels at 100 % (the art's `companion.toml` may set it too; this wins when set).
    pub size: Option<f32>,
}

/// The art folder's `companion.toml`: the character's size and, per state, how its frames play.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Art {
    pub size: f32,
    pub idle: Anim,
    pub working: Anim,
    pub ask: Anim,
    pub done: Anim,
    pub error: Anim,
    pub offline: Anim,
    pub drag: Anim,
    pub poke: Anim,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
pub struct Anim {
    pub fps: f32,
    #[serde(rename = "loop")]
    pub looped: bool,
    /// How long a state that plays once stays (done, error, poke), in ms.
    pub hold_ms: u64,
}

impl Default for Anim {
    fn default() -> Self {
        Self { fps: 6.0, looped: true, hold_ms: 0 }
    }
}

impl Default for Art {
    fn default() -> Self {
        let once = |fps, hold_ms| Anim { fps, looped: false, hold_ms };
        Self {
            size: 128.0,
            idle: Anim::default(),
            working: Anim { fps: 8.0, ..Anim::default() },
            ask: Anim::default(),
            done: once(12.0, 3000),
            error: once(10.0, 4000),
            offline: Anim { fps: 2.0, ..Anim::default() },
            drag: Anim::default(),
            poke: once(12.0, 900),
        }
    }
}

impl Art {
    /// The art's settings in `text`; the defaults when it does not parse.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        toml::from_str(text).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Agent {
    /// The coding agent the control center's "AI" actions run.
    pub command: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: "auto".into(),
            island: Island::default(),
            agent: Agent::default(),
            companion: Companion::default(),
            bar: Bar::default(),
            dock: Dock::default(),
            ue: Ue::default(),
            cell: Cell::default(),
        }
    }
}

impl Default for Island {
    fn default() -> Self {
        Self { top: 0, dismiss_shown: None, font_px: 13.0, scale: None, output: None, font: None, activities: true }
    }
}

impl Default for Bar {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Default for Dock {
    fn default() -> Self {
        Self { enabled: true, pins: ["kitty", "firefox", "thunar"].map(String::from).to_vec(), icon_px: 40 }
    }
}

impl Default for Ue {
    fn default() -> Self {
        Self { url: "http://127.0.0.1:8790".into(), bler_alarm_pct: 10.0 }
    }
}

impl Default for Cell {
    fn default() -> Self {
        Self { enabled: true }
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
    fn the_companion_is_off_unless_asked_for() {
        assert!(!Config::default().companion.enabled);
        let c = Config::parse(
            "[companion]
enabled = true
url = \"wss://h/ws\"
",
        )
        .unwrap();
        assert!(c.companion.enabled);
        assert_eq!(c.companion.url, "wss://h/ws");
        let a = Art::parse(
            "size = 96
[done]
fps = 20
",
        );
        assert_eq!(a.size, 96.0);
        assert_eq!(a.done.fps, 20.0);
        assert!(a.idle.looped);
        assert_eq!(Art::parse("broken =").size, 128.0);
    }

    #[test]
    fn bar_dock_ue_and_cell_default_on_and_take_their_keys() {
        let d = Config::default();
        assert!(d.bar.enabled && d.dock.enabled && d.cell.enabled);
        assert_eq!(d.dock.pins, ["kitty", "firefox", "thunar"]);
        assert_eq!((d.dock.icon_px, d.ue.url.as_str()), (40, "http://127.0.0.1:8790"));
        let c = Config::parse("[bar]\nenabled = false\n[dock]\npins = [\"foot\"]\n[ue]\nurl = \"\"\n[cell]\nenabled = false\n").unwrap();
        assert!(!c.bar.enabled && !c.cell.enabled);
        assert_eq!((c.dock.enabled, c.dock.pins.as_slice(), c.dock.icon_px), (true, ["foot".to_string()].as_slice(), 40));
        assert_eq!(c.ue.url, "");
    }

    #[test]
    fn activities_default_on_and_the_bler_alarm_at_ten_percent() {
        let d = Config::default();
        assert!(d.island.activities);
        assert_eq!(d.ue.bler_alarm_pct, 10.0);
        let c = Config::parse("[island]\nactivities = false\n[ue]\nbler_alarm_pct = 25\n").unwrap();
        assert!(!c.island.activities);
        assert_eq!((c.ue.bler_alarm_pct, c.ue.url.as_str()), (25.0, "http://127.0.0.1:8790"));
    }

    #[test]
    fn broken_files_are_an_error() {
        assert!(Config::parse("language = ").is_err());
    }
}
