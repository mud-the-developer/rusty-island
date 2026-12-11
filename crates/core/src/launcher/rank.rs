//! The launcher's ranking (W4): prefix > word start > fuzzy, plus the history's boost.
//!
//! Scores fall into tiers [`PREFIX`], [`WORD`] and [`FUZZY`], each [`TIER`] wide; inside a tier shorter candidates
//! and earlier words win. The history's boost ([`super::history::History::boost`]) is smaller than a tier, so it
//! orders matches of one kind and never lifts a fuzzy match over a prefix.

/// The width of a tier.
pub const TIER: u32 = 1000;
/// The candidate starts with the query.
pub const PREFIX: u32 = 3 * TIER;
/// A word of the candidate starts with the query, or the query is the candidate's initials.
pub const WORD: u32 = 2 * TIER;
/// The query's characters appear in the candidate in order.
pub const FUZZY: u32 = TIER;

/// How well `candidate` matches `query` (higher is better); None when it does not match. Both are compared without
/// case; `query` is expected trimmed and non-empty.
#[must_use]
pub fn score(query: &str, candidate: &str) -> Option<u32> {
    matches(query, candidate, true)
}

/// [`score`] with prefix and word-start matches only, no initials or fuzzy ones (cheap enough for the emoji table).
#[must_use]
pub fn word_score(query: &str, candidate: &str) -> Option<u32> {
    matches(query, candidate, false)
}

fn matches(query: &str, candidate: &str, fuzzy_too: bool) -> Option<u32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let c = candidate.to_lowercase();
    let extra = c.chars().count().saturating_sub(q.chars().count()).min(400) as u32;
    if c.starts_with(&q) {
        return Some(PREFIX + TIER / 2 - extra);
    }
    // a word start is a substring: most candidates of a long list stop here
    if !fuzzy_too && !q.split_whitespace().all(|part| c.contains(part)) {
        return None;
    }
    let words = words(candidate);
    if let Some(i) = words.iter().position(|w| w.starts_with(&q)) {
        return Some(WORD + TIER / 2 - (i as u32 * 20).min(200) - extra / 2);
    }
    // the query's words each start a word, in order ("vis code" → "Visual Studio Code")
    if q.contains(' ') && in_order(&q.split_whitespace().collect::<Vec<_>>(), &words) {
        return Some(WORD + TIER / 4 - extra / 2);
    }
    if !fuzzy_too {
        return None;
    }
    // initials ("vsc" → "Visual Studio Code")
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    if q.chars().count() >= 2 && initials.starts_with(&q) {
        return Some(WORD + TIER / 5 - extra / 2);
    }
    fuzzy(&q, &c).map(|gaps| FUZZY + TIER / 2 - (gaps * 15).min(400) - extra / 4)
}

/// The best score of `query` over `fields`, a field's index costing a little (the name before its keywords).
#[must_use]
pub fn best<'a>(query: &str, fields: impl IntoIterator<Item = &'a str>) -> Option<u32> {
    fields.into_iter().enumerate().filter_map(|(i, f)| score(query, f).map(|s| s.saturating_sub((i as u32 * 10).min(90)))).max()
}

/// The candidate's words, lower case: split at anything that is not a letter or digit, and at a lower-to-upper case
/// change ("LibreOffice" → "libre", "office").
fn words(candidate: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in candidate.chars() {
        if !ch.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if ch.is_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = ch.is_lowercase();
        cur.extend(ch.to_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Whether each of `parts` starts a word of `words`, in order.
fn in_order(parts: &[&str], words: &[String]) -> bool {
    let mut w = words.iter();
    parts.iter().all(|p| w.by_ref().any(|word| word.starts_with(p)))
}

/// The gaps (skipped characters between matched ones) when `q`'s characters appear in `c` in order.
fn fuzzy(q: &str, c: &str) -> Option<u32> {
    let mut gaps = 0;
    let mut started = false;
    let mut cs = c.chars();
    for qc in q.chars().filter(|c| !c.is_whitespace()) {
        let mut skipped = 0;
        loop {
            let ch = cs.next()?;
            if ch == qc {
                break;
            }
            skipped += 1;
        }
        if started {
            gaps += skipped;
        }
        started = true;
    }
    Some(gaps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order<'a>(q: &str, names: &[&'a str]) -> Vec<&'a str> {
        let mut v: Vec<_> = names.iter().filter_map(|n| score(q, n).map(|s| (s, *n))).collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        v.into_iter().map(|p| p.1).collect()
    }

    #[test]
    fn prefix_beats_word_start_beats_fuzzy() {
        let names = ["Thunar File Manager", "Firefox", "Fish", "Profile Editor", "Kitty"];
        assert_eq!(order("fi", &names), ["Fish", "Firefox", "Thunar File Manager", "Profile Editor"]);
        assert_eq!(score("fi", "Kitty"), None);
        let (p, w, f) = (score("fi", "Firefox").unwrap(), score("fi", "Thunar File Manager").unwrap(), score("fi", "Profile Editor").unwrap());
        assert!(p >= PREFIX && (WORD..PREFIX).contains(&w) && (FUZZY..WORD).contains(&f));
    }

    #[test]
    fn words_split_at_case_changes_and_initials_count() {
        assert!(score("office", "LibreOffice Writer").unwrap() >= WORD);
        assert!(score("vsc", "Visual Studio Code").unwrap() >= WORD);
        assert!(score("vis code", "Visual Studio Code").unwrap() >= WORD);
        assert_eq!(score("x", "Visual Studio Code"), None);
    }

    #[test]
    fn case_and_hangul() {
        assert_eq!(score("FIRE", "firefox"), score("fire", "Firefox"));
        assert!(score("웃음", "웃음").unwrap() >= PREFIX);
        assert!(score("얼굴", "활짝 웃는 얼굴").unwrap() >= WORD);
        assert!(score("파폭", "파이어폭스").is_some(), "fuzzy over syllables");
    }

    #[test]
    fn shorter_and_tighter_matches_win_inside_a_tier() {
        assert!(score("term", "Terminal").unwrap() > score("term", "Terminal Emulator Settings").unwrap());
        assert!(score("ffx", "Firefox").unwrap() > score("ffx", "F-Spot photo fixer").unwrap_or(0));
    }

    #[test]
    fn the_best_field_counts_and_later_fields_cost_a_little() {
        let name_hit = best("web", ["Web Browser", "firefox"]).unwrap();
        let keyword_hit = best("web", ["Firefox", "Web Browser"]).unwrap();
        assert!(name_hit > keyword_hit && keyword_hit >= WORD);
        assert_eq!(best("zzz", ["a", "b"]), None);
    }
}
