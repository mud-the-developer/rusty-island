//! The launcher's ranking (W4): prefix > word start > fuzzy, plus the history's boost.

/// How well `candidate` matches `query` (higher is better); None when it does not match.
#[must_use]
pub fn score(query: &str, candidate: &str) -> Option<u32> {
    let _ = (query, candidate);
    todo!("contract stub (W4)")
}
