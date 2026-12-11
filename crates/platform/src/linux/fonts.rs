//! The island's fonts through fontconfig (`fc-match`): the configured family, then a Korean face, then a symbol face.

use island_draw::FontSpec;

/// Regular and bold chains for `family` (None: "sans-serif"); the old fixed Noto paths when `fc-match` is missing.
#[must_use]
pub fn resolve(family: Option<&str>) -> (Vec<FontSpec>, Vec<FontSpec>) {
    let _ = family;
    todo!("A")
}
