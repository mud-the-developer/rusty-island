//! SSH hosts for the launcher (W4): the `Host` entries of `~/.ssh/config` without wildcards or negations (`Match` and
//! `Include` are not followed).

/// The host names in `config` (the file's text), in order, without duplicates.
#[must_use]
pub fn hosts(config: &str) -> Vec<String> {
    let _ = config;
    todo!("contract stub (W4)")
}
