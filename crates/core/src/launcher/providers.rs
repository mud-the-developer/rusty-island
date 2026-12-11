//! The launcher's providers (W4): apps, calculator, clipboard, commands, SSH hosts, emoji. Each turns the query and
//! what the backend read into entries.

use super::Entry;
use crate::i18n::Lang;

/// The launcher's commands matching `query`, in `lang`.
#[must_use]
pub fn commands(query: &str, lang: Lang) -> Vec<Entry> {
    let _ = (query, lang);
    todo!("contract stub (W4)")
}
