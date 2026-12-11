//! The dock's pins written back to `~/.config/rusty-island/config.toml` (milestone 4, W3 owns this file, V12): only
//! the `pins = [...]` value of `[dock]` is replaced (from `pins =` to its matching `]`, counting brackets and skipping
//! strings and comments); the key is inserted after `[dock]` when absent, and `[dock]` is created when missing; CRLF
//! is kept. Written to a temporary file renamed onto the canonicalised path, so a dotfile symlink stays.

/// `text` (the config file, possibly empty) with `[dock] pins` set to `pins`, the rest kept byte for byte.
#[must_use]
pub fn rewrite(text: &str, pins: &[String]) -> String {
    let _ = (text, pins);
    todo!("contract stub (W3)")
}

/// Writes `pins` into the config file, off the main thread.
pub fn save(pins: Vec<String>) {
    // contract stub (W3)
    let _ = pins;
}
