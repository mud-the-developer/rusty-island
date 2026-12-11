//! `.desktop` files as launcher apps (W4): the `[Desktop Entry]` group's `Name`, `GenericName` and `Keywords`
//! (localized where the file has the user's language), `Icon` and `Exec`, without the entries the menu would hide.

use super::App;

/// What decides which entries are shown and in which language.
#[derive(Debug, Clone, Default)]
pub struct Env {
    /// Locale tags to look for, best first ("ko_KR", "ko").
    pub locales: Vec<String>,
    /// `$XDG_CURRENT_DESKTOP`'s names, lower case ("niri").
    pub desktops: Vec<String>,
}

impl Env {
    /// The tags for a POSIX locale ("ko_KR.UTF-8@x" → "ko_KR", "ko") and the desktops of `XDG_CURRENT_DESKTOP`.
    #[must_use]
    pub fn new(locale: &str, current_desktop: &str) -> Self {
        let base = locale.split(['.', '@']).next().unwrap_or("");
        let mut locales = Vec::new();
        if !base.is_empty() && base != "C" && base != "POSIX" {
            locales.push(base.to_string());
            if let Some((lang, _)) = base.split_once('_') {
                locales.push(lang.to_string());
            }
        }
        let desktops = current_desktop.split(':').map(|d| d.trim().to_lowercase()).filter(|d| !d.is_empty()).collect();
        Self { locales, desktops }
    }
}

/// App `id`'s entry from its `.desktop` text; None for what a menu does not show (`NoDisplay`, `Hidden`, not an
/// `Application`, another desktop's `OnlyShowIn` / this one's `NotShowIn`, no `Name` or `Exec`). `has_program` says
/// whether a `TryExec` program is installed.
#[must_use]
pub fn parse(id: &str, text: &str, env: &Env, has_program: &dyn Fn(&str) -> bool) -> Option<App> {
    let mut plain: [Option<String>; 3] = Default::default(); // Name, GenericName, Keywords
    let mut local: [Option<(usize, String)>; 3] = Default::default(); // the best locale's, by rank
    let (mut icon, mut exec, mut kind) = (String::new(), String::new(), String::new());
    let mut main = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            main = line == "[Desktop Entry]";
            continue;
        }
        if !main || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        let (base, locale) = match key.split_once('[') {
            Some((b, rest)) => (b, rest.strip_suffix(']')),
            None => (key, None),
        };
        let slot = match base {
            "Name" => Some(0),
            "GenericName" => Some(1),
            "Keywords" => Some(2),
            _ => None,
        };
        match (slot, locale) {
            (Some(i), None) => plain[i] = Some(value.to_string()),
            (Some(i), Some(l)) => {
                if let Some(rank) = env.locales.iter().position(|want| want == l)
                    && local[i].as_ref().is_none_or(|(r, _)| rank < *r)
                {
                    local[i] = Some((rank, value.to_string()));
                }
            }
            (None, Some(_)) => {}
            (None, None) => match base {
                "Type" => kind = value.to_string(),
                "Icon" => icon = value.to_string(),
                "Exec" => exec = value.to_string(),
                "NoDisplay" | "Hidden" if value == "true" => return None,
                "OnlyShowIn" if !shown_in(value, &env.desktops) => return None,
                "NotShowIn" if shown_in(value, &env.desktops) => return None,
                "TryExec" if !value.is_empty() && !has_program(value) => return None,
                _ => {}
            },
        }
    }
    if kind != "Application" || exec.is_empty() {
        return None;
    }
    let pick = |i: usize| local[i].as_ref().map(|l| l.1.clone()).or_else(|| plain[i].clone()).unwrap_or_default();
    let name = pick(0);
    if name.is_empty() {
        return None;
    }
    // what a localized field replaced is searched too ("Files" for "파일")
    let replaced = (0..3).filter(|i| local[*i].is_some()).filter_map(|i| plain[i].clone());
    let keywords: Vec<String> = std::iter::once(pick(2)).chain(replaced).flat_map(|k| k.split(';').map(str::to_string).collect::<Vec<_>>()).collect();
    let keywords = keywords.into_iter().filter(|k| !k.trim().is_empty()).collect::<Vec<_>>().join(";");
    let program = exec.split_whitespace().next().unwrap_or("").trim_matches('"');
    let program = program.rsplit('/').next().unwrap_or(program).to_string();
    Some(App { id: id.to_string(), name, generic: pick(1), keywords, icon, exec: program })
}

/// Whether a `;`-list of desktop names has one of `desktops`.
fn shown_in(list: &str, desktops: &[String]) -> bool {
    list.split(';').any(|d| !d.is_empty() && desktops.contains(&d.trim().to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Env {
        Env::new("ko_KR.UTF-8", "niri")
    }

    #[test]
    fn localized_names_and_search_fields() {
        let text = "[Desktop Entry]\nType=Application\nName=Files\nName[ko]=파일\nName[ko_KR]=파일 관리자\nGenericName=File Manager\n\
                    Keywords=folder;manager;\nKeywords[ko]=폴더;\nIcon=org.gnome.Nautilus\nExec=/usr/bin/nautilus --new-window %U\n\
                    [Desktop Action x]\nName=Other\n";
        let a = parse("org.gnome.Nautilus", text, &env(), &|_| true).unwrap();
        assert_eq!(a.name, "파일 관리자", "the most specific locale");
        assert_eq!(a.generic, "File Manager");
        assert_eq!(a.keywords, "폴더;Files;folder;manager");
        assert_eq!((a.icon.as_str(), a.exec.as_str()), ("org.gnome.Nautilus", "nautilus"));
        let en = parse("x", text, &Env::new("C", ""), &|_| true).unwrap();
        assert_eq!((en.name.as_str(), en.keywords.as_str()), ("Files", "folder;manager"));
    }

    #[test]
    fn hidden_entries_are_left_out() {
        let base = "[Desktop Entry]\nType=Application\nName=A\nExec=a\n";
        assert!(parse("a", base, &env(), &|_| true).is_some());
        for extra in ["NoDisplay=true", "Hidden=true", "OnlyShowIn=GNOME;KDE;", "NotShowIn=niri;", "TryExec=missing"] {
            assert_eq!(parse("a", &format!("{base}{extra}\n"), &env(), &|p| p != "missing"), None, "{extra}");
        }
        assert!(parse("a", &format!("{base}OnlyShowIn=GNOME;niri;\n"), &env(), &|_| true).is_some());
        assert_eq!(parse("a", "[Desktop Entry]\nType=Link\nName=A\nURL=x\n", &env(), &|_| true), None);
        assert_eq!(parse("a", "[Desktop Entry]\nType=Application\nName=A\n", &env(), &|_| true), None, "no Exec");
    }
}
