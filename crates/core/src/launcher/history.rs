//! The launcher's usage history (W4): at most 200 entries, persisted by the Linux backend as
//! `~/.local/state/rusty-island/launcher.json` (`$XDG_STATE_HOME` honoured; not configurable).
//!
//! The file is `{"entries": [{"key": "app:firefox", "uses": 3}, …]}`, the most recently used first. An entry's key
//! is [`super::Entry::key`]: the kind and what the entry acts on.

use serde::{Deserialize, Serialize};

/// How many entries the history keeps.
pub const CAP: usize = 200;
/// The largest boost: less than a ranking tier ([`super::rank::TIER`]).
pub const MAX_BOOST: u32 = 600;

/// Uses per entry key, most recent first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    entries: Vec<Used>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Used {
    key: String,
    uses: u32,
}

impl History {
    /// The history in `json` (empty when it does not parse), cut to [`CAP`] entries.
    #[must_use]
    pub fn parse(json: &str) -> Self {
        let mut h: Self = serde_json::from_str(json).unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        h.entries.retain(|u| !u.key.is_empty() && seen.insert(u.key.clone()));
        h.entries.truncate(CAP);
        h
    }

    /// The history as the file holds it.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"entries\":[]}".into())
    }

    /// Entry `key` was chosen: it moves to the front with one more use; the oldest entry beyond [`CAP`] goes.
    pub fn used(&mut self, key: &str) {
        let uses = match self.entries.iter().position(|u| u.key == key) {
            Some(i) => self.entries.remove(i).uses.saturating_add(1),
            None => 1,
        };
        self.entries.insert(0, Used { key: key.to_string(), uses });
        self.entries.truncate(CAP);
    }

    /// The ranking boost of entry `key`: more for more uses (up to 10 count) and for a recent one; 0 when unused.
    #[must_use]
    pub fn boost(&self, key: &str) -> u32 {
        let Some(i) = self.entries.iter().position(|u| u.key == key) else { return 0 };
        let uses = self.entries[i].uses.min(10) * 35; // up to 350
        let recency = 250u32.saturating_sub(i as u32 * 25); // the last ten chosen
        (uses + recency).min(MAX_BOOST)
    }

    /// The keys, most recently used first.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|u| u.key.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_move_to_the_front_and_boost() {
        let mut h = History::default();
        assert_eq!(h.boost("app:firefox"), 0);
        h.used("app:firefox");
        h.used("app:kitty");
        h.used("app:firefox");
        assert_eq!(h.keys().collect::<Vec<_>>(), ["app:firefox", "app:kitty"]);
        assert!(h.boost("app:firefox") > h.boost("app:kitty"), "more uses and more recent");
        assert!(h.boost("app:kitty") > 0);
        for _ in 0..50 {
            h.used("app:firefox");
        }
        assert!(h.boost("app:firefox") <= MAX_BOOST && MAX_BOOST < super::super::rank::TIER);
    }

    #[test]
    fn the_cap_drops_the_oldest() {
        let mut h = History::default();
        for i in 0..CAP + 5 {
            h.used(&format!("k{i}"));
        }
        assert_eq!(h.keys().count(), CAP);
        assert_eq!(h.boost("k0"), 0, "the oldest went");
        assert_eq!(h.keys().next(), Some(format!("k{}", CAP + 4).as_str()));
        assert_eq!(h.boost("k5"), 35, "kept, no recency left");
    }

    #[test]
    fn the_file_round_trips_and_bad_files_are_empty() {
        let mut h = History::default();
        h.used("emoji:😀");
        h.used("cmd:lock");
        let back = History::parse(&h.to_json());
        assert_eq!(back, h);
        assert_eq!(History::parse("not json"), History::default());
        assert_eq!(History::parse("{\"entries\":[{\"key\":\"a\",\"uses\":2},{\"key\":\"a\",\"uses\":9},{\"key\":\"\",\"uses\":1}]}").keys().count(), 1);
        let long = format!("{{\"entries\":[{}]}}", (0..300).map(|i| format!("{{\"key\":\"k{i}\",\"uses\":1}}")).collect::<Vec<_>>().join(","));
        assert_eq!(History::parse(&long).keys().count(), CAP);
    }
}
