//! The notification store: pure logic (ids, replacement, closing, expiry, the cap) and body markup, tested without a bus.

use super::desk::Reason;
use island_core::{Icon, Note};

/// The most notifications the store keeps; past it the oldest close (reason [`Reason::Expired`]).
pub const CAP: usize = 200;
/// Summaries, bodies and app names are cut at this many characters, so a chatty app cannot grow the store without
/// bound.
const TITLE_CHARS: usize = 200;
const BODY_CHARS: usize = 1000;
const APP_CHARS: usize = 100;
/// Of a body's markup, only this many bytes are read: enough for [`BODY_CHARS`] characters of text in tags.
const MARKUP_BYTES: usize = BODY_CHARS * 8;
/// How early a deadline may be met: the main thread's timer and the store's clock tick apart.
const SLACK_MS: u64 = 250;

/// A `Notify` call, its picture already decoded, its app named and its text finished ([`app`], [`title`], [`body`]).
#[derive(Debug, Clone, Default)]
pub struct Incoming {
    pub app: String,
    pub title: String,
    /// Plain text, markup stripped.
    pub body: String,
    pub icon: Option<Icon>,
    pub desktop_entry: Option<String>,
    /// The actions list has a `default` key (a click on the card invokes it).
    pub default_action: bool,
    pub transient: bool,
    /// Urgency 2: never expires.
    pub critical: bool,
    /// The call's `expire_timeout` in ms: -1 (the server's choice) and 0 keep it in the list.
    pub expire_timeout: i32,
    /// Unix seconds of arrival.
    pub at: i64,
}

/// A stored notification.
#[derive(Debug, Clone)]
pub struct Entry {
    pub note: Note,
    pub desktop_entry: Option<String>,
    pub default_action: bool,
    pub transient: bool,
    /// When it expires, on the store's clock (ms).
    deadline: Option<u64>,
}

/// What [`Store::notify`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    pub id: u32,
    /// Close it after this many ms (reason [`Reason::Expired`]).
    pub expire_after_ms: Option<u64>,
    /// Notes the cap pushed out, to be signalled closed (reason [`Reason::Expired`]).
    pub dropped: Vec<u32>,
}

/// The notifications, newest first.
#[derive(Debug, Default)]
pub struct Store {
    entries: Vec<Entry>,
    last_id: u32,
}

impl Store {
    /// Takes in a notification at `now_ms` (the store's clock). `replaces` names one to replace in place: it keeps
    /// its id and moves to the top as new. An unknown `replaces` gets a new id, as mako does.
    pub fn notify(&mut self, replaces: u32, n: Incoming, now_ms: u64) -> Added {
        let old = (replaces != 0).then(|| self.entries.iter().position(|e| e.note.id == u64::from(replaces))).flatten();
        let id = match old {
            Some(i) => {
                self.entries.remove(i);
                replaces
            }
            None => self.next_id(),
        };
        let expire_after_ms = (n.expire_timeout > 0 && !n.critical).then_some(n.expire_timeout as u64);
        let note = Note { id: u64::from(id), app: n.app, title: n.title, body: n.body, at: n.at, icon: n.icon };
        self.entries.insert(
            0,
            Entry {
                note,
                desktop_entry: n.desktop_entry,
                default_action: n.default_action,
                transient: n.transient,
                deadline: expire_after_ms.map(|ms| now_ms + ms),
            },
        );
        let dropped = self.entries.drain(self.entries.len().min(CAP)..).map(|e| e.note.id as u32).collect();
        Added { id, expire_after_ms, dropped }
    }

    /// Closes notification `id` for `reason`; the entry when it was there. An expiry closes only a note whose deadline
    /// has come (a replacement may have moved it on or dropped it) or a transient one (its banner has been shown).
    pub fn close(&mut self, id: u32, reason: Reason, now_ms: u64) -> Option<Entry> {
        let i = self.entries.iter().position(|e| e.note.id == u64::from(id))?;
        let e = &self.entries[i];
        if reason == Reason::Expired && !e.transient && e.deadline.is_none_or(|d| d > now_ms + SLACK_MS) {
            return None;
        }
        Some(self.entries.remove(i))
    }

    #[must_use]
    pub fn get(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|e| e.note.id == u64::from(id))
    }

    /// The notes as the island lists them, newest first.
    #[must_use]
    pub fn view(&self) -> Vec<Note> {
        self.entries.iter().map(|e| e.note.clone()).collect()
    }

    /// The next free id: from 1, past `u32::MAX` back to 1, skipping ids in use.
    fn next_id(&mut self) -> u32 {
        loop {
            self.last_id = self.last_id.wrapping_add(1);
            if self.last_id != 0 && self.get(self.last_id).is_none() {
                return self.last_id;
            }
        }
    }
}

/// An app name as the island keeps it: cut to [`APP_CHARS`].
#[must_use]
pub fn app(name: &str) -> String {
    clip(name.trim(), APP_CHARS)
}

/// A summary as the island keeps it: cut to [`TITLE_CHARS`].
#[must_use]
pub fn title(summary: &str) -> String {
    clip(summary.trim(), TITLE_CHARS)
}

/// A body as the island keeps it: its first [`MARKUP_BYTES`] as plain text, cut to [`BODY_CHARS`].
#[must_use]
pub fn body(markup: &str) -> String {
    clip(&plain(&markup[..markup.floor_char_boundary(MARKUP_BYTES)]), BODY_CHARS)
}

/// `s` cut to `max` characters, with an ellipsis when cut.
fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_string(),
    }
}

/// A body in the spec's markup as plain text: tags dropped (a line break becomes a space), entities decoded,
/// whitespace collapsed. A `<` that opens no tag stays. Linear in the length.
#[must_use]
pub fn plain(markup: &str) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    // once no `>` is left, no `<` opens a tag any more
    let mut closed = true;
    while let Some(c) = rest.chars().next() {
        let tag = (c == '<' && closed && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!')).then(|| rest.find('>'));
        match (c, tag) {
            ('<', Some(Some(end))) => {
                let tag = rest[1..end].trim_start_matches('/').trim_end_matches('/').trim();
                let name = tag.split(|c: char| c.is_whitespace()).next().unwrap_or("").to_ascii_lowercase();
                if matches!(name.as_str(), "br" | "p" | "div" | "li") {
                    out.push(' ');
                }
                rest = &rest[end + 1..];
            }
            ('&', _) => match entity(rest) {
                Some((ch, len)) => {
                    out.push(ch);
                    rest = &rest[len..];
                }
                None => {
                    out.push('&');
                    rest = &rest[1..];
                }
            },
            _ => {
                closed &= tag != Some(None);
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The entity at the start of `s` (`&amp;`, `&#38;`, `&#x26;` …): its character and length.
fn entity(s: &str) -> Option<(char, usize)> {
    let end = s.bytes().take(12).position(|b| b == b';')?;
    let name = &s[1..end];
    let ch = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let num = name.strip_prefix('#')?;
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => num.parse().ok()?,
            };
            char::from_u32(code)?
        }
    };
    Some((ch, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(title: &str) -> Incoming {
        Incoming { app: "app".into(), title: title.into(), ..Incoming::default() }
    }

    fn ids(s: &Store) -> Vec<u64> {
        s.view().iter().map(|n| n.id).collect()
    }

    #[test]
    fn ids_count_from_one_and_the_newest_is_first() {
        let mut s = Store::default();
        assert_eq!(s.notify(0, n("a"), 0).id, 1);
        assert_eq!(s.notify(0, n("b"), 0).id, 2);
        assert_eq!(ids(&s), vec![2, 1]);
        assert_eq!(s.view()[0].title, "b");
    }

    #[test]
    fn ids_wrap_past_the_top_skipping_zero_and_ids_in_use() {
        let mut s = Store { last_id: u32::MAX - 1, ..Store::default() };
        assert_eq!(s.notify(0, n("a"), 0).id, u32::MAX);
        assert_eq!(s.notify(0, n("b"), 0).id, 1, "0 is never an id");
        s.last_id = u32::MAX - 1;
        assert_eq!(s.notify(0, n("c"), 0).id, 2, "MAX and 1 are taken");
    }

    #[test]
    fn a_replacement_keeps_the_id_and_moves_to_the_top() {
        let mut s = Store::default();
        s.notify(0, n("a"), 0);
        s.notify(0, n("b"), 0);
        let added = s.notify(1, n("a2"), 0);
        assert_eq!(added.id, 1);
        assert_eq!(ids(&s), vec![1, 2]);
        assert_eq!(s.view()[0].title, "a2");
        assert_eq!(s.notify(77, n("x"), 0).id, 3, "an unknown id gets a new one");
    }

    #[test]
    fn expiry_follows_the_timeout_but_never_for_critical_or_kept_notes() {
        let mut s = Store::default();
        let timed = s.notify(0, Incoming { expire_timeout: 5_000, ..n("t") }, 1_000);
        assert_eq!(timed.expire_after_ms, Some(5_000));
        assert_eq!(s.notify(0, Incoming { expire_timeout: -1, ..n("d") }, 0).expire_after_ms, None);
        assert_eq!(s.notify(0, Incoming { expire_timeout: 0, ..n("z") }, 0).expire_after_ms, None);
        assert_eq!(s.notify(0, Incoming { expire_timeout: 5_000, critical: true, ..n("c") }, 0).expire_after_ms, None);
        assert!(s.close(timed.id, Reason::Expired, 2_000).is_none(), "too early");
        assert!(s.close(3, Reason::Expired, 99_000).is_none(), "kept notes do not expire");
        assert!(s.close(timed.id, Reason::Expired, 6_000).is_some());
    }

    #[test]
    fn a_replacement_moves_the_deadline_on_and_the_old_timer_misses() {
        let mut s = Store::default();
        s.notify(0, Incoming { expire_timeout: 1_000, ..n("a") }, 0);
        s.notify(1, Incoming { expire_timeout: 1_000, ..n("a2") }, 900);
        assert!(s.close(1, Reason::Expired, 1_000).is_none(), "the first timer fires for nothing");
        assert!(s.close(1, Reason::Expired, 1_900).is_some());
        s.notify(0, Incoming { expire_timeout: 1_000, ..n("b") }, 0);
        s.notify(2, n("b2"), 500);
        assert!(s.close(2, Reason::Expired, 1_000).is_none(), "replaced by one that stays");
    }

    #[test]
    fn transient_notes_close_on_expiry_at_any_time_and_others_on_any_other_reason() {
        let mut s = Store::default();
        let t = s.notify(0, Incoming { transient: true, ..n("t") }, 0).id;
        assert!(s.get(t).unwrap().transient);
        assert!(s.close(t, Reason::Expired, 0).is_some());
        let a = s.notify(0, n("a"), 0).id;
        let b = s.notify(0, n("b"), 0).id;
        assert!(s.close(a, Reason::Dismissed, 0).is_some());
        assert!(s.close(b, Reason::Closed, 0).is_some());
        assert!(s.close(b, Reason::Closed, 0).is_none(), "already gone");
        assert!(s.view().is_empty());
    }

    #[test]
    fn the_cap_drops_the_oldest() {
        let mut s = Store::default();
        for i in 0..CAP {
            assert!(s.notify(0, n(&i.to_string()), 0).dropped.is_empty());
        }
        let added = s.notify(0, n("one more"), 0);
        assert_eq!(added.dropped, vec![1]);
        assert_eq!(s.view().len(), CAP);
        assert!(s.get(1).is_none());
    }

    #[test]
    fn hints_ride_along() {
        let mut s = Store::default();
        let id = s.notify(0, Incoming { desktop_entry: Some("firefox".into()), default_action: true, at: 42, ..n("hi") }, 0).id;
        let e = s.get(id).unwrap();
        assert_eq!((e.desktop_entry.as_deref(), e.default_action, e.note.at, e.note.title.as_str()), (Some("firefox"), true, 42, "hi"));
    }

    #[test]
    fn text_is_cleaned_and_cut() {
        assert_eq!(title("  hi  "), "hi");
        assert_eq!(title(&"t".repeat(500)).chars().count(), TITLE_CHARS + 1);
        let long = app(&"앱".repeat(1_000));
        assert_eq!(long.chars().count(), APP_CHARS + 1);
        assert!(long.ends_with('…'));
        let b = body(&"x".repeat(5_000));
        assert_eq!(b.chars().count(), BODY_CHARS + 1);
        assert!(b.ends_with('…'));
        assert_eq!(body("<b>a</b> &amp; b"), "a & b");
        // the markup is cut on a character boundary before it is read
        let b = body(&"가".repeat(MARKUP_BYTES));
        assert_eq!(b.chars().count(), BODY_CHARS + 1);
    }

    #[test]
    fn huge_bodies_of_unclosed_tags_are_read_in_linear_time() {
        // 1 MB of `<a` with no `>`: rescanning for `>` at each `<` took ~19 s in release; linear is milliseconds
        let markup = "<a".repeat(500_000);
        let t = std::time::Instant::now();
        assert_eq!(plain(&markup).len(), markup.len());
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
        let markup = "<a".repeat(5_000_000);
        let t = std::time::Instant::now();
        assert_eq!(body(&markup).chars().count(), BODY_CHARS + 1);
        assert!(t.elapsed() < std::time::Duration::from_millis(200), "only the first bytes are read: {:?}", t.elapsed());
    }

    #[test]
    fn markup_is_stripped_and_entities_decoded() {
        assert_eq!(plain("<b>Bold</b> and <i>it</i>"), "Bold and it");
        assert_eq!(plain("a<br>b<br/>c"), "a b c");
        assert_eq!(plain("<a href=\"https://x.org/?a=1&amp;b=2\">link</a>"), "link");
        assert_eq!(plain("&lt;tag&gt; &amp; &quot;q&quot; &apos;s&apos;"), "<tag> & \"q\" 's'");
        assert_eq!(plain("&#65;&#x42;&#X43; &#128512;"), "ABC 😀");
        assert_eq!(plain("fish & chips &bogus; &#xZZ;"), "fish & chips &bogus; &#xZZ;");
        assert_eq!(plain("1 < 2 and 3 > 2"), "1 < 2 and 3 > 2");
        assert_eq!(plain("a <b"), "a <b", "an unclosed tag is text");
        assert_eq!(plain("  many\n\n lines\t here  "), "many lines here");
        assert_eq!(plain("<img src=\"x.png\" alt=\"pic\"/>한글"), "한글");
        assert_eq!(plain("&"), "&");
        assert_eq!(plain("&amp;한글한글"), "&한글한글", "an entity scan never cuts a character");
        assert_eq!(plain("&한글한글한글; &😀😀😀; &#x1F600;😀"), "&한글한글한글; &😀😀😀; 😀😀");
        assert_eq!(plain("<b>x</b> <a <b"), "x <a <b", "after the last `>` every `<` is text");
    }
}
