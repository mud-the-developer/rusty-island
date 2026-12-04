//! Small text helpers shared by the platforms.

/// At most `max` characters, with an ellipsis when cut.
#[must_use]
pub fn trim(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Text lines joined into one, whitespace collapsed (a toast's text elements, a multi-line body).
#[must_use]
pub fn one_line<S: AsRef<str>>(parts: &[S]) -> String {
    parts.iter().flat_map(|p| p.as_ref().split_whitespace()).collect::<Vec<_>>().join(" ")
}

/// `1h02m03s`, `2m05s`, `7s`: how long an agent task took (as niri-agent-run prints it).
#[must_use]
pub fn duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    match (h, m) {
        (0, 0) => format!("{s}s"),
        (0, _) => format!("{m}m{s:02}s"),
        _ => format!("{h}h{m:02}m{s:02}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_by_characters_not_bytes() {
        assert_eq!(trim("안녕하세요 반갑습니다", 6), "안녕하세요…");
        assert_eq!(trim("short", 10), "short");
    }

    #[test]
    fn joins_lines() {
        assert_eq!(one_line(&["Build", "  finished\nok "]), "Build finished ok");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(7), "7s");
        assert_eq!(duration(125), "2m05s");
        assert_eq!(duration(3723), "1h02m03s");
    }
}
