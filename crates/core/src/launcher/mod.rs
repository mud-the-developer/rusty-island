//! The launcher's logic (milestone 4, W4 owns this directory): providers turn the query into entries, ranking orders
//! them, the history boosts what was used. No I/O: the Linux backend (`linux/launcher.rs`) reads `.desktop` files,
//! `cliphist`, `~/.ssh/config` and the history file, and carries the chosen entry out.
//!
//! Frozen for the other slices: [`Command`] (the main thread maps each to its owner's action). Everything else here is
//! W4's to shape.

pub mod calc;
pub mod desktop;
pub mod history;
pub mod providers;
pub mod rank;
pub mod ssh;

use crate::{Icon, control::Profile, i18n::Lang};
pub use history::History;

/// A command the launcher offers whose effect belongs to another slice. The Linux main thread carries it out
/// (`App::run_command`): UE logs → the 5G reader (W1), lock → `swaylock -f`, overview → niri (W3), do not disturb →
/// the island, power profile → the control center's profiles (W2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Start (true) or stop the UE dashboard's log collection.
    UeLogs(bool),
    /// Open the UE dashboard in the browser.
    UeDashboard,
    Lock,
    Overview,
    ToggleDnd,
    Profile(Profile),
}

impl Command {
    /// The command's id in history keys.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::UeLogs(true) => "ue-start",
            Self::UeLogs(false) => "ue-stop",
            Self::UeDashboard => "ue-dashboard",
            Self::Lock => "lock",
            Self::Overview => "overview",
            Self::ToggleDnd => "dnd",
            Self::Profile(p) => p.id(),
        }
    }
}

/// Which provider an entry comes from: its section, its badge and its look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Calc,
    App,
    Command,
    Ssh,
    Clip,
    Emoji,
}

impl Kind {
    /// The section's title.
    #[must_use]
    pub fn section(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Calc, Lang::En) => "Calculator",
            (Self::Calc, Lang::Ko) => "계산기",
            (Self::App, Lang::En) => "Applications",
            (Self::App, Lang::Ko) => "앱",
            (Self::Command, Lang::En) => "Commands",
            (Self::Command, Lang::Ko) => "명령",
            (Self::Ssh, Lang::En) => "SSH Hosts",
            (Self::Ssh, Lang::Ko) => "SSH 접속",
            (Self::Clip, Lang::En) => "Clipboard History",
            (Self::Clip, Lang::Ko) => "클립보드 기록",
            (Self::Emoji, Lang::En) => "Emoji",
            (Self::Emoji, Lang::Ko) => "이모지",
        }
    }

    /// The badge at a row's right end.
    #[must_use]
    pub fn badge(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Calc, Lang::En) => "Calculator",
            (Self::Calc, Lang::Ko) => "계산기",
            (Self::App, Lang::En) => "Application",
            (Self::App, Lang::Ko) => "앱",
            (Self::Command, Lang::En) => "Command",
            (Self::Command, Lang::Ko) => "명령",
            (Self::Ssh, _) => "SSH",
            (Self::Clip, Lang::En) => "Clipboard",
            (Self::Clip, Lang::Ko) => "클립보드",
            (Self::Emoji, Lang::En) => "Emoji",
            (Self::Emoji, Lang::Ko) => "이모지",
        }
    }
}

/// One row of the launcher.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub title: String,
    pub subtitle: String,
    pub action: Action,
    /// An app's icon (the backend fills it in for the rows it shows); None: a letter chip.
    pub icon: Option<Icon>,
}

impl Entry {
    /// The entry's key in the history; None for entries that are not remembered (results, clipboard rows).
    #[must_use]
    pub fn key(&self) -> Option<String> {
        match (&self.action, self.kind) {
            (Action::Launch(id), _) => Some(app_key(id)),
            (Action::Ssh(host), _) => Some(format!("ssh:{host}")),
            (Action::Command(c), _) => Some(format!("cmd:{}", c.id())),
            (Action::Copy(ch), Kind::Emoji) => Some(format!("emoji:{ch}")),
            _ => None,
        }
    }

    /// What Enter does, for the footer ("Open", "Copy", …).
    #[must_use]
    pub fn verb(&self, lang: Lang) -> &'static str {
        match (&self.action, lang) {
            (Action::Launch(_), Lang::En) => "Open Application",
            (Action::Launch(_), Lang::Ko) => "앱 열기",
            (Action::Copy(_) | Action::Clip(_), Lang::En) => "Copy to Clipboard",
            (Action::Copy(_) | Action::Clip(_), Lang::Ko) => "클립보드에 복사",
            (Action::Ssh(_), Lang::En) => "Connect in kitty",
            (Action::Ssh(_), Lang::Ko) => "kitty에서 접속",
            (Action::Command(_), Lang::En) => "Run Command",
            (Action::Command(_), Lang::Ko) => "명령 실행",
            (Action::None, Lang::En) => "No Action",
            (Action::None, Lang::Ko) => "동작 없음",
        }
    }
}

/// The shared launcher and drawer history key for a desktop ID.
#[must_use]
pub fn app_key(id: &str) -> String {
    format!("app:{id}")
}

/// What Enter on an entry does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Launch the app with this desktop id.
    Launch(String),
    /// Copy this text (a result, an emoji) with `wl-copy`.
    Copy(String),
    /// Decode this `cliphist list` line into the clipboard.
    Clip(String),
    /// `kitty ssh <host>`.
    Ssh(String),
    Command(Command),
    /// Nothing (the calculator's error row).
    None,
}

/// An installed app, from its `.desktop` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct App {
    /// The desktop id ("firefox", "org.gnome.Nautilus").
    pub id: String,
    /// `Name=` (the localized one when the file has it).
    pub name: String,
    /// `GenericName=`.
    pub generic: String,
    /// `Keywords=`, `;`-separated as in the file.
    pub keywords: String,
    /// `Icon=`.
    pub icon: String,
    /// `Exec=`'s program, searched too ("nautilus").
    pub exec: String,
}

/// One `cliphist list` row: the line as `cliphist decode` takes it, and its preview text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub line: String,
    pub preview: String,
}

/// What the backend read for the providers.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub apps: Vec<App>,
    pub clips: Vec<Clip>,
    pub hosts: Vec<String>,
    /// Do not disturb is on (the command reads "turn off").
    pub dnd: bool,
}

/// The rows for `query`: the calculator first when it is a calculation, then each provider's section, the section
/// with the best match first. An empty query lists recently used apps, the clipboard's newest rows and the
/// commands; `:` lists emoji only.
#[must_use]
pub fn search(query: &str, src: &Sources, history: &History, lang: Lang) -> Vec<Entry> {
    let q = query.trim();
    if let Some(rest) = q.strip_prefix(':') {
        return section(providers::emoji(rest.trim(), lang, history), 60).into_iter().map(|e| e.1).collect();
    }
    let mut out = Vec::new();
    if let Some(e) = providers::calc(q, lang) {
        out.push(e);
    }
    let mut sections = vec![
        (Kind::App, section(providers::apps(q, &src.apps, history), if q.is_empty() { 5 } else { 8 })),
        (Kind::Command, section(providers::commands(q, lang, src.dnd, history), if q.is_empty() { 4 } else { 6 })),
        (Kind::Ssh, section(providers::ssh(q, &src.hosts, history), 6)),
        (Kind::Clip, section(providers::clips(q, &src.clips), if q.is_empty() { 6 } else { 5 })),
        (Kind::Emoji, if q.is_empty() { Vec::new() } else { section(providers::emoji(q, lang, history), 8) }),
    ];
    if !q.is_empty() {
        // the best section first; a stable sort keeps the fixed order between equals. Emoji stay last: their many
        // short names match a couple of letters better than any app does ("th" → Thread before Thunar), and `:`
        // searches them alone
        let best = |s: &[Scored]| s.first().map_or(0, |e| e.0);
        let others = sections.len() - 1;
        sections[..others].sort_by_key(|(_, s)| std::cmp::Reverse(best(s)));
    } else {
        // apps, clipboard, commands
        sections.swap(1, 3);
    }
    out.extend(sections.into_iter().flat_map(|(_, s)| s.into_iter().map(|e| e.1)));
    out
}

/// A provider's row with its score (match + history boost).
pub type Scored = (u32, Entry);

/// The best `cap` of `rows`, best first; equals keep the provider's order (apps by name, emoji as the table has them,
/// the clipboard newest first).
fn section(mut rows: Vec<Scored>, cap: usize) -> Vec<Scored> {
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    rows.truncate(cap);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str, generic: &str) -> App {
        App { id: id.into(), name: name.into(), generic: generic.into(), ..App::default() }
    }

    fn sources() -> Sources {
        Sources {
            apps: vec![
                app("firefox", "Firefox", "Web Browser"),
                app("thunar", "Thunar File Manager", "Manage your files"),
                app("fish", "Fish", ""),
                app("kitty", "kitty", "Terminal"),
            ],
            clips: vec![Clip { line: "3\thello world".into(), preview: "hello world".into() }],
            hosts: vec!["fileserver".into(), "x13s".into()],
            dnd: false,
        }
    }

    fn titles(v: &[Entry]) -> Vec<(Kind, &str)> {
        v.iter().map(|e| (e.kind, e.title.as_str())).collect()
    }

    #[test]
    fn sections_follow_their_best_match() {
        let r = search("fi", &sources(), &History::default(), Lang::En);
        let kinds: Vec<Kind> = r.iter().map(|e| e.kind).collect();
        assert_eq!(&kinds[..3], [Kind::App; 3]);
        assert_eq!(r[0].title, "Fish");
        assert_eq!(r[1].title, "Firefox");
        assert!(r.iter().any(|e| e.kind == Kind::Ssh && e.title == "fileserver"));
        for k in [Kind::App, Kind::Ssh, Kind::Emoji, Kind::Command] {
            let at: Vec<usize> = kinds.iter().enumerate().filter(|p| *p.1 == k).map(|p| p.0).collect();
            assert!(at.windows(2).all(|w| w[1] == w[0] + 1), "{k:?}'s rows stay together: {kinds:?}");
        }
    }

    #[test]
    fn emoji_never_push_apps_down() {
        // on the X13s "th" listed Thread, Thumbs up… before Thunar
        let r = search("th", &sources(), &History::default(), Lang::Ko);
        assert_eq!((r[0].kind, r[0].title.as_str()), (Kind::App, "Thunar File Manager"));
        assert_eq!(r.last().map(|e| e.kind), Some(Kind::Emoji));
    }

    #[test]
    fn history_reorders_inside_a_tier_only() {
        let mut h = History::default();
        for _ in 0..20 {
            h.used("app:firefox");
        }
        let r = search("fi", &sources(), &h, Lang::En);
        assert_eq!(r[0].title, "Firefox", "a used prefix match beats an unused one");
        h.used("app:thunar");
        let r = search("fi", &sources(), &h, Lang::En);
        assert_eq!(titles(&r[..3]), [(Kind::App, "Firefox"), (Kind::App, "Fish"), (Kind::App, "Thunar File Manager")], "a word match stays below prefixes");
    }

    #[test]
    fn calculations_come_first() {
        let r = search("=2^10", &sources(), &History::default(), Lang::En);
        assert_eq!(r[0].kind, Kind::Calc);
        assert_eq!(r[0].title, "1024");
        assert_eq!(r[0].action, Action::Copy("1024".into()));
        let r = search("1/0", &sources(), &History::default(), Lang::En);
        assert_eq!(r[0].action, Action::None, "an error row copies nothing");
        assert!(search("7z", &sources(), &History::default(), Lang::En).iter().all(|e| e.kind != Kind::Calc));
    }

    #[test]
    fn the_empty_query_and_the_emoji_prefix() {
        let mut h = History::default();
        h.used("app:kitty");
        let r = search("", &sources(), &h, Lang::En);
        assert_eq!(titles(&r[..2]), [(Kind::App, "kitty"), (Kind::Clip, "hello world")], "used apps, then the clipboard");
        assert!(r.iter().any(|e| e.kind == Kind::Command));
        assert!(r.iter().all(|e| e.kind != Kind::Emoji && e.kind != Kind::Ssh));
        let r = search(":smile", &sources(), &h, Lang::En);
        assert!(!r.is_empty() && r.iter().all(|e| e.kind == Kind::Emoji));
    }

    #[test]
    fn keys_name_what_an_entry_acts_on() {
        let e = |kind, action| Entry { kind, title: String::new(), subtitle: String::new(), action, icon: None };
        assert_eq!(e(Kind::App, Action::Launch("firefox".into())).key().as_deref(), Some("app:firefox"));
        assert_eq!(e(Kind::Command, Action::Command(Command::Profile(Profile::Balanced))).key().as_deref(), Some("cmd:balanced"));
        assert_eq!(e(Kind::Emoji, Action::Copy("😀".into())).key().as_deref(), Some("emoji:😀"));
        assert_eq!(e(Kind::Calc, Action::Copy("4".into())).key(), None);
        assert_eq!(e(Kind::Clip, Action::Clip("1\tx".into())).key(), None);
    }
}
