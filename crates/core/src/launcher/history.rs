//! The launcher's usage history (W4): at most 200 entries, persisted by the Linux backend as
//! `~/.local/state/rusty-island/launcher.json` (`$XDG_STATE_HOME` honoured; not configurable).

/// How many entries the history keeps.
pub const CAP: usize = 200;

/// Uses per entry key, most recent first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    // contract stub (W4): fields are W4's
}

impl History {
    /// The history in `json` (empty when it does not parse).
    #[must_use]
    pub fn parse(json: &str) -> Self {
        let _ = json;
        todo!("contract stub (W4)")
    }

    /// The history as the file holds it.
    #[must_use]
    pub fn to_json(&self) -> String {
        todo!("contract stub (W4)")
    }

    /// Entry `key` was chosen.
    pub fn used(&mut self, key: &str) {
        let _ = key;
        todo!("contract stub (W4)")
    }

    /// The ranking boost of entry `key`.
    #[must_use]
    pub fn boost(&self, key: &str) -> u32 {
        let _ = key;
        todo!("contract stub (W4)")
    }
}
