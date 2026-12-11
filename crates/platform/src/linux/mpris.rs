//! The MPRIS reader: the playing (or last playing) `org.mpris.MediaPlayer2.*` player as [`island_core::Media`],
//! followed through its signals, and the player buttons.
//!
//! Signals only, no polling: `PropertiesChanged` and `Seeked` of the players and `NameOwnerChanged` of their names.
//! The position is read when the track, the play state or the rate changes (and comes with `Seeked`); between reads
//! the island's clock moves it on.

use super::desk::{DeskMsg, MediaOp};
use island_core::{Icon, Media};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
};
use zbus::{
    MatchRule, Message,
    blocking::{Connection, MessageIterator, fdo::DBusProxy},
    message::Type as MsgType,
    zvariant::{OwnedValue, Value},
};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPS: &str = "org.freedesktop.DBus.Properties";

/// The MPRIS players on the session bus (bus names), for `doctor`.
pub fn players() -> Result<Vec<String>, String> {
    let conn = Connection::session().map_err(|e| e.to_string())?;
    names(&conn).map_err(|e| e.to_string())
}

fn names(conn: &Connection) -> zbus::Result<Vec<String>> {
    Ok(DBusProxy::new(conn)?.list_names()?.into_iter().map(|n| n.to_string()).filter(|n| n.starts_with(PREFIX)).collect())
}

/// Starts the MPRIS reader on `conn`. Returns the chosen player's bus name (empty when none), for the buttons.
pub(super) fn spawn(conn: Connection, tx: Sender<DeskMsg>) -> Arc<Mutex<String>> {
    let chosen = Arc::new(Mutex::new(String::new()));
    let shared = chosen.clone();
    let run = move || {
        let (etx, erx) = mpsc::channel();
        if let Err(e) = forward(&conn, etx) {
            eprintln!("rusty-island: MPRIS signals: {e}");
            return;
        }
        let mut r = Reader { conn, tx, chosen: shared, players: Vec::new(), seq: 0, cover: None, last: None };
        for bus in names(&r.conn).unwrap_or_default() {
            r.appeared(&bus);
        }
        if !r.publish() {
            return;
        }
        for ev in erx {
            match ev {
                Ev::Signal(m) => r.signal(&m),
                Ev::Owner(name, new) if new.is_empty() => r.players.retain(|p| p.bus != name),
                Ev::Owner(name, _) => r.appeared(&name),
            }
            if !r.publish() {
                return;
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("mpris".into()).spawn(run) {
        eprintln!("rusty-island: no MPRIS thread: {e}");
    }
    chosen
}

/// A player button on the chosen player, on a short thread.
pub(super) fn act(conn: &Connection, chosen: &Mutex<String>, op: MediaOp) {
    let bus = chosen.lock().map(|b| b.clone()).unwrap_or_default();
    if bus.is_empty() {
        return;
    }
    let method = match op {
        MediaOp::PlayPause => "PlayPause",
        MediaOp::Previous => "Previous",
        MediaOp::Next => "Next",
    };
    let conn = conn.clone();
    let run = move || {
        if let Err(e) = conn.call_method(Some(bus.as_str()), PATH, Some(PLAYER), method, &()) {
            eprintln!("rusty-island: {method} on {bus}: {e}");
        }
    };
    if let Err(e) = std::thread::Builder::new().name("mpris-op".into()).spawn(run) {
        eprintln!("rusty-island: no thread: {e}");
    }
}

enum Ev {
    /// `PropertiesChanged` or `Seeked` at the players' path.
    Signal(Message),
    /// A player's name got an owner (non-empty) or lost it.
    Owner(String, String),
}

/// Two threads that hand the reader its signals: the players' own, and their names coming and going.
fn forward(conn: &Connection, etx: mpsc::Sender<Ev>) -> zbus::Result<()> {
    let at_path = MatchRule::builder().msg_type(MsgType::Signal).path(PATH)?.build();
    let owners = MatchRule::builder()
        .msg_type(MsgType::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg0ns(ROOT)?
        .build();
    let signals = MessageIterator::for_match_rule(at_path, conn, Some(64))?;
    let names = MessageIterator::for_match_rule(owners, conn, Some(64))?;
    let tx = etx.clone();
    std::thread::Builder::new().name("mpris-signals".into()).spawn(move || {
        for m in signals.flatten() {
            if tx.send(Ev::Signal(m)).is_err() {
                return;
            }
        }
    })?;
    std::thread::Builder::new().name("mpris-names".into()).spawn(move || {
        for m in names.flatten() {
            let Ok((name, _, new)) = m.body().deserialize::<(String, String, String)>() else { continue };
            // the root name itself is no player
            if name.starts_with(PREFIX) && etx.send(Ev::Owner(name, new)).is_err() {
                return;
            }
        }
    })?;
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Meta {
    title: String,
    artist: String,
    length_ms: u64,
    art: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Status {
    Playing,
    Paused,
    #[default]
    Stopped,
}

#[derive(Debug, Clone, Default)]
struct Player {
    /// Its well-known name, `org.mpris.MediaPlayer2.spotify`.
    bus: String,
    /// The unique name that owns it (signals come from it).
    owner: String,
    identity: String,
    status: Status,
    meta: Meta,
    position_ms: u64,
    updated_ms: i64,
    /// When it last started playing, and when it last said anything (the reader's event count).
    played_at: u64,
    seen: u64,
}

/// What a set of changed properties changed.
#[derive(Debug, Default, PartialEq, Eq)]
struct Changed {
    track: bool,
    status: bool,
    rate: bool,
}

impl Player {
    /// Takes in properties of the player interface (`GetAll` or `PropertiesChanged`).
    fn apply(&mut self, props: &HashMap<String, OwnedValue>) -> Changed {
        let mut c = Changed::default();
        if let Some(s) = props.get("PlaybackStatus").and_then(|v| str_of(v)) {
            let s = status_of(&s);
            c.status = s != self.status;
            self.status = s;
        }
        if let Some(m) = props.get("Metadata") {
            let m = meta_of(m);
            c.track = m != self.meta;
            self.meta = m;
        }
        c.rate = props.contains_key("Rate");
        c
    }

    /// The app's name: its `Identity`, else the bus name's own part (`spotify` of `org.mpris.MediaPlayer2.spotify`).
    fn app(&self) -> String {
        if !self.identity.is_empty() {
            return self.identity.clone();
        }
        let own = self.bus.strip_prefix(PREFIX).unwrap_or(&self.bus);
        own.split('.').next().unwrap_or(own).to_string()
    }
}

fn status_of(s: &str) -> Status {
    match s {
        "Playing" => Status::Playing,
        "Paused" => Status::Paused,
        _ => Status::Stopped,
    }
}

/// The fields the island shows from an MPRIS `Metadata` dict.
fn meta_of(v: &Value) -> Meta {
    let mut m = Meta::default();
    let Value::Dict(d) = unwrap(v) else { return m };
    for (k, v) in d.iter() {
        let Some(k) = str_of(k) else { continue };
        match k.as_str() {
            "xesam:title" => m.title = str_of(v).unwrap_or_default(),
            "xesam:artist" => m.artist = strs_of(v).join(", "),
            "mpris:length" => m.length_ms = int_of(v).and_then(|us| u64::try_from(us).ok()).unwrap_or(0) / 1000,
            "mpris:artUrl" => m.art = str_of(v).unwrap_or_default(),
            _ => {}
        }
    }
    m
}

fn unwrap<'a>(v: &'a Value<'a>) -> &'a Value<'a> {
    match v {
        Value::Value(b) => unwrap(b),
        v => v,
    }
}

fn str_of(v: &Value) -> Option<String> {
    match unwrap(v) {
        Value::Str(s) => Some(s.to_string()),
        Value::ObjectPath(p) => Some(p.to_string()),
        _ => None,
    }
}

/// A string list (`xesam:artist` is `as`; some players send a plain string).
fn strs_of(v: &Value) -> Vec<String> {
    match unwrap(v) {
        Value::Array(a) => a.iter().filter_map(str_of).filter(|s| !s.trim().is_empty()).collect(),
        v => str_of(v).into_iter().collect(),
    }
}

/// Any integer (`mpris:length` is `x`; some players send `t`, `i` or `u`).
fn int_of(v: &Value) -> Option<i64> {
    match unwrap(v) {
        Value::I64(n) => Some(*n),
        Value::U64(n) => i64::try_from(*n).ok(),
        Value::I32(n) => Some(i64::from(*n)),
        Value::U32(n) => Some(i64::from(*n)),
        Value::F64(n) => Some(*n as i64),
        _ => None,
    }
}

/// The player to show: the playing one that started last; else the paused one heard from last.
fn choose(players: &[Player]) -> Option<usize> {
    let best =
        |status: Status, key: fn(&Player) -> u64| players.iter().enumerate().filter(|(_, p)| p.status == status).max_by_key(|(_, p)| key(p)).map(|(i, _)| i);
    best(Status::Playing, |p| p.played_at).or_else(|| best(Status::Paused, |p| p.seen))
}

/// A cover and the tint taken from it.
type Art = (Icon, [u8; 3]);

/// The island's view of player `p`; `art` is its cover and tint.
fn media_of(p: &Player, art: Option<Art>) -> Media {
    Media {
        title: p.meta.title.clone(),
        artist: p.meta.artist.clone(),
        playing: p.status == Status::Playing,
        app: p.app(),
        tint: art.as_ref().map(|a| a.1),
        art: art.map(|a| a.0),
        position_ms: p.position_ms,
        duration_ms: p.meta.length_ms,
        updated_ms: p.updated_ms,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

struct Reader {
    conn: Connection,
    tx: Sender<DeskMsg>,
    chosen: Arc<Mutex<String>>,
    players: Vec<Player>,
    seq: u64,
    /// The one cover kept: its URL and picture with its tint.
    cover: Option<(String, Option<Art>)>,
    /// What was sent last.
    last: Option<Option<Media>>,
}

impl Reader {
    fn tick(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// A player's name got an owner: read it whole.
    fn appeared(&mut self, bus: &str) {
        let Ok(owner) = DBusProxy::new(&self.conn).and_then(|d| Ok(d.get_name_owner(bus.try_into()?)?)) else { return };
        let props: HashMap<String, OwnedValue> = match self.get_all(bus, PLAYER) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("rusty-island: MPRIS {bus}: {e}");
                return;
            }
        };
        let identity = self.get_all(bus, ROOT).ok().and_then(|r| r.get("Identity").and_then(|v| str_of(v))).unwrap_or_default();
        let seq = self.tick();
        let mut p = Player { bus: bus.to_string(), owner: owner.to_string(), identity, seen: seq, ..Player::default() };
        p.apply(&props);
        if p.status == Status::Playing {
            // read again (properties invalidated): one that was playing already keeps its place
            let before = self.players.iter().find(|o| o.bus == bus && o.status == Status::Playing).map(|o| o.played_at);
            p.played_at = before.unwrap_or(seq);
        }
        p.position_ms = props.get("Position").and_then(|v| int_of(v)).and_then(|us| u64::try_from(us).ok()).unwrap_or(0) / 1000;
        p.updated_ms = now_ms();
        self.players.retain(|o| o.bus != bus);
        self.players.push(p);
    }

    fn get_all(&self, bus: &str, iface: &str) -> zbus::Result<HashMap<String, OwnedValue>> {
        self.conn.call_method(Some(bus), PATH, Some(PROPS), "GetAll", &iface)?.body().deserialize()
    }

    /// The player's position now, in ms.
    fn position(&self, bus: &str) -> Option<u64> {
        let v: OwnedValue = self.conn.call_method(Some(bus), PATH, Some(PROPS), "Get", &(PLAYER, "Position")).ok()?.body().deserialize().ok()?;
        u64::try_from(int_of(&v)?).ok().map(|us| us / 1000)
    }

    fn signal(&mut self, m: &Message) {
        let h = m.header();
        let (Some(sender), Some(member)) = (h.sender(), h.member()) else { return };
        let seq = self.tick();
        let Some(i) = self.players.iter().position(|p| p.owner == sender.as_str()) else { return };
        match member.as_str() {
            "PropertiesChanged" => {
                let Ok((iface, changed, invalidated)) = m.body().deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>() else { return };
                if !invalidated.is_empty() {
                    let bus = self.players[i].bus.clone();
                    self.appeared(&bus);
                    return;
                }
                let p = &mut self.players[i];
                p.seen = seq;
                if iface == ROOT {
                    if let Some(id) = changed.get("Identity").and_then(|v| str_of(v)) {
                        p.identity = id;
                    }
                    return;
                }
                if iface != PLAYER {
                    return;
                }
                let c = p.apply(&changed);
                if c.status && p.status == Status::Playing {
                    p.played_at = seq;
                }
                if c.track || c.status || c.rate {
                    let bus = p.bus.clone();
                    let at = self.position(&bus);
                    let p = &mut self.players[i];
                    p.position_ms = at.unwrap_or(if c.track { 0 } else { p.position_ms });
                    p.updated_ms = now_ms();
                }
            }
            "Seeked" => {
                let Ok(us) = m.body().deserialize::<i64>() else { return };
                let p = &mut self.players[i];
                p.seen = seq;
                p.position_ms = u64::try_from(us).unwrap_or(0) / 1000;
                p.updated_ms = now_ms();
            }
            _ => {}
        }
    }

    /// Sends the chosen player's song when it changed. False when the main loop is gone.
    fn publish(&mut self) -> bool {
        let chosen = choose(&self.players);
        if let Ok(mut c) = self.chosen.lock() {
            *c = chosen.map(|i| self.players[i].bus.clone()).unwrap_or_default();
        }
        let media = chosen.map(|i| {
            let url = self.players[i].meta.art.clone();
            let art = self.cover_of(&url);
            media_of(&self.players[i], art)
        });
        if self.last.as_ref() == Some(&media) {
            return true;
        }
        self.last = Some(media.clone());
        self.tx.send(DeskMsg::Media(media)).is_ok()
    }

    /// The cover at `url` (`file://` only) with its tint; the last one is kept.
    fn cover_of(&mut self, url: &str) -> Option<Art> {
        if url.is_empty() {
            return None;
        }
        if let Some((u, art)) = &self.cover
            && u == url
        {
            return art.clone();
        }
        let art = super::icons::cover(url).map(|i| {
            let tint = island_core::tint_of(&i.rgba);
            (i, tint)
        });
        self.cover = Some((url.to_string(), art.clone()));
        art
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: Vec<(&str, Value<'static>)>) -> HashMap<String, OwnedValue> {
        pairs.into_iter().map(|(k, v)| (k.to_string(), OwnedValue::try_from(v).unwrap())).collect()
    }

    fn metadata() -> Value<'static> {
        let mut m: HashMap<&str, Value> = HashMap::new();
        m.insert("xesam:title", Value::from("Song"));
        m.insert("xesam:artist", Value::from(vec!["A", "B"]));
        m.insert("mpris:length", Value::from(187_000_000i64));
        m.insert("mpris:artUrl", Value::from("file:///tmp/c.png"));
        m.insert("mpris:trackid", Value::from(zbus::zvariant::ObjectPath::from_static_str_unchecked("/t/1")));
        Value::from(m)
    }

    #[test]
    fn metadata_becomes_title_artists_length_and_art() {
        let m = meta_of(&metadata());
        assert_eq!(m, Meta { title: "Song".into(), artist: "A, B".into(), length_ms: 187_000, art: "file:///tmp/c.png".into() });
        let mut loose: HashMap<&str, Value> = HashMap::new();
        loose.insert("xesam:artist", Value::from("Solo"));
        loose.insert("mpris:length", Value::from(5_000_000u64));
        let m = meta_of(&Value::from(loose));
        assert_eq!((m.artist.as_str(), m.length_ms), ("Solo", 5_000));
        assert_eq!(meta_of(&Value::from(3u32)), Meta::default());
    }

    #[test]
    fn changes_say_what_changed() {
        let mut p = Player::default();
        let c = p.apply(&props(vec![("PlaybackStatus", Value::from("Playing")), ("Metadata", metadata())]));
        assert_eq!(c, Changed { track: true, status: true, rate: false });
        assert_eq!(p.status, Status::Playing);
        let c = p.apply(&props(vec![("Metadata", metadata()), ("Rate", Value::from(1.0f64))]));
        assert_eq!(c, Changed { track: false, status: false, rate: true });
        let c = p.apply(&props(vec![("PlaybackStatus", Value::from("Paused"))]));
        assert!(c.status && p.status == Status::Paused);
    }

    #[test]
    fn the_last_started_player_wins_then_the_last_heard_paused_one() {
        let p = |status, played_at, seen| Player { status, played_at, seen, ..Player::default() };
        use Status::*;
        assert_eq!(choose(&[p(Paused, 0, 9), p(Playing, 3, 3), p(Playing, 5, 5), p(Stopped, 0, 10)]), Some(2));
        assert_eq!(choose(&[p(Paused, 0, 4), p(Stopped, 0, 10), p(Paused, 1, 7)]), Some(2));
        assert_eq!(choose(&[p(Stopped, 0, 1)]), None);
        assert_eq!(choose(&[]), None);
    }

    #[test]
    fn the_island_sees_identity_or_the_bus_name() {
        let mut p = Player { bus: "org.mpris.MediaPlayer2.firefox.instance_1_42".into(), ..Player::default() };
        assert_eq!(p.app(), "firefox");
        p.identity = "Mozilla Firefox".into();
        p.apply(&props(vec![("PlaybackStatus", Value::from("Playing")), ("Metadata", metadata())]));
        p.position_ms = 10_000;
        p.updated_ms = 77;
        let m = media_of(&p, None);
        assert_eq!(
            m,
            Media {
                title: "Song".into(),
                artist: "A, B".into(),
                playing: true,
                app: "Mozilla Firefox".into(),
                position_ms: 10_000,
                duration_ms: 187_000,
                updated_ms: 77,
                ..Media::default()
            }
        );
    }
}
