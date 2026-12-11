//! The island's fonts through fontconfig (`fc-match`): the configured family, then a Korean face, then a symbol face.

use island_draw::FontSpec;
use std::process::Command;

/// What follows the configured family in each chain: Hangul, then the symbols the island draws.
const FALLBACKS: [&str; 2] = ["sans-serif:lang=ko", "Noto Sans Symbols 2"];

/// Regular and bold chains for `family` (None: "sans-serif"); the old fixed Noto paths when `fc-match` is missing.
#[must_use]
pub fn resolve(family: Option<&str>) -> (Vec<FontSpec>, Vec<FontSpec>) {
    let first = family.map_or_else(|| "sans-serif".to_owned(), escape);
    let regular: Vec<String> = std::iter::once(first).chain(FALLBACKS.map(String::from)).collect();
    let bold: Vec<String> = regular.iter().map(|p| format!("{p}:weight=bold")).collect();
    match (chain(&regular), chain(&bold)) {
        (Some(r), Some(b)) => (r, b),
        _ => noto(),
    }
}

/// The faces fontconfig picks for `patterns`, in order, each once. None when `fc-match` cannot run.
fn chain(patterns: &[String]) -> Option<Vec<FontSpec>> {
    let mut out = Vec::new();
    for p in patterns {
        let found = Command::new("fc-match").args(["-f", "%{file}\t%{index}", p]).output().ok()?;
        if found.status.success()
            && let Some(spec) = parse(&String::from_utf8_lossy(&found.stdout))
            && !out.contains(&spec)
        {
            out.push(spec);
        }
    }
    Some(out)
}

/// `fc-match -f '%{file}\t%{index}'`'s answer: a path and the face's index in it.
fn parse(text: &str) -> Option<FontSpec> {
    let (path, index) = text.trim_end_matches('\n').split_once('\t')?;
    let index = index.trim().parse().ok()?;
    (!path.is_empty()).then(|| FontSpec { path: path.into(), index })
}

/// A family name as a fontconfig pattern: `-`, `:`, `,` and `\` are pattern syntax.
fn escape(family: &str) -> String {
    let mut out = String::with_capacity(family.len());
    for c in family.chars() {
        if matches!(c, '\\' | '-' | ':' | ',') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Arch's noto-fonts and noto-fonts-cjk (KR is face 1 of the collection), for systems without fontconfig's tools.
fn noto() -> (Vec<FontSpec>, Vec<FontSpec>) {
    let f = |p: &str, index| FontSpec { path: p.into(), index };
    (
        vec![f("/usr/share/fonts/noto/NotoSans-Regular.ttf", 0), f("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 1)],
        vec![f("/usr/share/fonts/noto/NotoSans-Bold.ttf", 0), f("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc", 1)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_a_path_and_a_face() {
        let s = parse("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc\t1").unwrap();
        assert_eq!(s, FontSpec { path: "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc".into(), index: 1 });
        assert_eq!(parse("/a b/c.ttf\t0\n").unwrap().path.to_str(), Some("/a b/c.ttf"));
        assert_eq!(parse(""), None);
        assert_eq!(parse("\t0"), None);
        assert_eq!(parse("/x.ttf\t"), None);
        assert_eq!(parse("/x.ttf"), None);
    }

    #[test]
    fn family_names_are_escaped_for_patterns() {
        assert_eq!(escape("D2KodingLigature Nerd Font Propo"), "D2KodingLigature Nerd Font Propo");
        assert_eq!(escape("Foo-Bar:x,y\\"), "Foo\\-Bar\\:x\\,y\\\\");
    }
}
