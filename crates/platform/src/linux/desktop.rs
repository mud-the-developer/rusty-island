//! `.desktop` files: an app id or desktop-entry name to the name people call the app, its icon and its command line.

use super::{desk::DeskMsg, icons};
use island_core::dock::AppLook;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// What the island takes from a `.desktop` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    /// `Name=`.
    pub name: Option<String>,
    /// `Icon=`: a theme name or a path.
    pub icon: Option<String>,
    /// `Exec=`, as written (string escapes and quoting still in).
    pub exec: Option<String>,
}

/// The XDG data dirs, most important first: `$XDG_DATA_HOME` (`~/.local/share`), then `$XDG_DATA_DIRS`
/// (`/usr/local/share:/usr/share`).
#[must_use]
pub fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.trim().is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter().chain(dirs.split(':').filter(|d| d.starts_with('/')).map(PathBuf::from)).collect()
}

/// The `.desktop` entry of `id` ("firefox", "org.gnome.Nautilus"; with or without `.desktop`), cached.
#[must_use]
pub fn entry(id: &str) -> Option<Arc<Entry>> {
    static CACHE: Mutex<Option<HashMap<String, Option<Arc<Entry>>>>> = Mutex::new(None);
    let id = id.trim().trim_end_matches(".desktop");
    // a desktop id is a file name (NAME_MAX), and the cache keeps it
    if id.is_empty() || id.len() > 255 || id.contains('/') {
        return None;
    }
    if let Some(hit) = CACHE.lock().ok()?.as_ref().and_then(|c| c.get(id).cloned()) {
        return hit;
    }
    let found = find(&data_dirs(), id).and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Arc::new(parse(&t)));
    let mut cache = CACHE.lock().ok()?;
    let cache = cache.get_or_insert_with(HashMap::new);
    // a few dozen apps at most; a full cache starts over rather than growing
    if cache.len() >= 64 {
        cache.clear();
    }
    cache.insert(id.to_string(), found.clone());
    found
}

/// The name people call app `id` by: its `.desktop` file's `Name=`, else the id itself.
#[must_use]
pub fn name(id: &str) -> String {
    entry(id).and_then(|e| e.name.clone()).unwrap_or_else(|| id.to_string())
}

/// The command line of app `id`'s `.desktop` `Exec=`, split into arguments with the field codes (`%f`, `%U`, …)
/// removed; None when there is no entry, no `Exec=` or one the spec calls invalid. For niri's `Spawn`.
#[must_use]
pub fn exec_argv(id: &str) -> Option<Vec<String>> {
    split_exec(entry(id)?.exec.as_deref()?)
}

/// Resolves each of `app_ids` to its [`AppLook`] (`Name=`, `Icon=` through the icon theme at `px`, PNG or SVG) on a
/// short thread, and sends them as one [`DeskMsg::DockIcons`] tagged with `px`.
pub(super) fn looks(app_ids: Vec<String>, px: u32, tx: Sender<DeskMsg>) {
    let run = move || {
        let looks = app_ids
            .into_iter()
            .map(|id| {
                let e = entry(&id);
                let name = e.as_ref().and_then(|e| e.name.clone()).unwrap_or_else(|| id.clone());
                let icon = match e.as_ref().and_then(|e| e.icon.as_deref()) {
                    Some(icon) => icons::lookup(icon, px),
                    // an app id is never a path: a window must not make the island read a file
                    None if !id.contains('/') => icons::lookup(&id, px),
                    None => None,
                };
                AppLook { app_id: id, name, icon }
            })
            .collect();
        let _ = tx.send(DeskMsg::DockIcons(px, looks));
    };
    if let Err(e) = std::thread::Builder::new().name("dock-icons".into()).spawn(run) {
        eprintln!("rusty-island: no thread: {e}");
    }
}

/// An `Exec=` value as arguments (Desktop Entry spec 1.5): the string escapes (`\s`, `\n`, `\t`, `\r`, `\\`) undone,
/// then split at unquoted blanks, double quotes with their `\"`, `` \` ``, `\$` and `\\` escapes resolved, the field
/// codes removed (an argument that was only field codes goes) and `%%` made `%`. None for an unknown field code, an
/// unterminated quote or no arguments at all.
fn split_exec(value: &str) -> Option<Vec<String>> {
    let mut unescaped = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            unescaped.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => unescaped.push(' '),
            Some('n') => unescaped.push('\n'),
            Some('t') => unescaped.push('\t'),
            Some('r') => unescaped.push('\r'),
            Some('\\') => unescaped.push('\\'),
            // left for the quoting rules below
            Some(other) => {
                unescaped.push('\\');
                unescaped.push(other);
            }
            None => unescaped.push('\\'),
        }
    }
    let mut args = Vec::new();
    // the argument so far; whether it had quotes or a field code; whether it began at all
    let (mut arg, mut quoted, mut coded, mut open) = (String::new(), false, false, false);
    let mut chars = unescaped.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' => {
                if open && (!arg.is_empty() || quoted || !coded) {
                    args.push(std::mem::take(&mut arg));
                }
                (quoted, coded, open) = (false, false, false);
            }
            '"' => {
                (quoted, open) = (true, true);
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            e @ ('"' | '`' | '$' | '\\') => arg.push(e),
                            other => {
                                arg.push('\\');
                                arg.push(other);
                            }
                        },
                        other => arg.push(other),
                    }
                }
            }
            '%' => {
                open = true;
                match chars.next()? {
                    '%' => arg.push('%'),
                    'f' | 'F' | 'u' | 'U' | 'i' | 'c' | 'k' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm' => coded = true,
                    _ => return None,
                }
            }
            '\\' => {
                open = true;
                arg.extend(chars.next());
            }
            other => {
                open = true;
                arg.push(other);
            }
        }
    }
    if open && (!arg.is_empty() || quoted || !coded) {
        args.push(arg);
    }
    (!args.is_empty()).then_some(args)
}

/// `<dir>/applications/<id>.desktop` in the first of `dirs` that has it, the file name compared without case.
fn find(dirs: &[PathBuf], id: &str) -> Option<PathBuf> {
    let file = format!("{id}.desktop");
    dirs.iter().map(|d| d.join("applications")).find_map(|apps| {
        let exact = apps.join(&file);
        if exact.is_file() {
            return Some(exact);
        }
        std::fs::read_dir(&apps).ok()?.flatten().map(|e| e.path()).find(|p| same_name(p, &file))
    })
}

fn same_name(p: &Path, file: &str) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(file))
}

/// `Name=`, `Icon=` and `Exec=` of a `.desktop` file's `[Desktop Entry]` group.
#[must_use]
pub fn parse(text: &str) -> Entry {
    let mut e = Entry::default();
    let mut main = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            main = line == "[Desktop Entry]";
            continue;
        }
        if !main {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "Name" => e.name = Some(value.to_string()),
            "Icon" => e.icon = Some(value.to_string()),
            "Exec" => e.exec = Some(value.to_string()),
            _ => {}
        }
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_icon_and_exec_come_from_the_main_group_only() {
        let e = parse(
            "# c\n[Desktop Entry]\nType=Application\nName=Firefox\nName[ko]=파이어폭스\nGenericName=Web Browser\nIcon=firefox\n\
             Exec=/usr/lib/firefox/firefox %u\n\n[Desktop Action new-window]\nName=New Window\nIcon=other\nExec=firefox --new-window %u\n",
        );
        let exec = Some("/usr/lib/firefox/firefox %u".into());
        assert_eq!(e, Entry { name: Some("Firefox".into()), icon: Some("firefox".into()), exec });
        assert_eq!(parse("Name=Loose\n[Other]\nName=x\n"), Entry::default());
    }

    #[test]
    fn exec_lines_lose_their_field_codes_and_keep_their_quoting() {
        let argv = |s: &str| split_exec(s);
        let v = |a: &[&str]| Some(a.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());
        assert_eq!(argv("kitty"), v(&["kitty"]));
        assert_eq!(argv("/usr/lib/firefox/firefox %u"), v(&["/usr/lib/firefox/firefox"]));
        assert_eq!(argv("thunar %F"), v(&["thunar"]));
        assert_eq!(argv("app %f %F %u %U %i %c %k %d %D %n %N %v %m  --x"), v(&["app", "--x"]), "every code, deprecated ones too");
        assert_eq!(argv("app --icon=%i --name=%c"), v(&["app", "--icon=", "--name="]), "a code inside an argument leaves the rest");
        assert_eq!(argv("app 100%% %%U"), v(&["app", "100%", "%U"]));
        assert_eq!(argv(r#""/opt/My App/run" --title "a \"b\" \`c\` \$d \\e" """#), v(&["/opt/My App/run", "--title", r#"a "b" `c` $d \e"#, ""]));
        assert_eq!(argv(r#"sh -c "echo \\"hi\\"""#), v(&["sh", "-c", r#"echo "hi""#]), "string escapes first, then quoting");
        assert_eq!(argv(r"a\sb c\\\\d"), v(&["a", "b", r"c\d"]));
        assert_eq!(argv("env  FOO=1\tapp"), v(&["env", "FOO=1", "app"]));
        assert_eq!(argv(r#"app "unterminated"#), None);
        assert_eq!(argv("app %x"), None, "an unknown field code makes it invalid");
        assert_eq!(argv("app %"), None);
        assert_eq!(argv("%U"), None, "nothing left");
    }

    #[test]
    fn ids_that_are_no_file_name_are_not_looked_up() {
        assert_eq!(entry(&"x".repeat(256)), None);
        assert_eq!(entry("../applications/kitty"), None);
        assert_eq!(entry(""), None);
    }

    #[test]
    fn the_file_is_found_without_case_in_the_first_dir_that_has_it() {
        let root = std::env::temp_dir().join(format!("ri-desktop-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d.join("applications")).unwrap();
        }
        std::fs::write(b.join("applications/org.Gnome.Nautilus.desktop"), "[Desktop Entry]\nName=Files\n").unwrap();
        std::fs::write(a.join("applications/kitty.desktop"), "[Desktop Entry]\nName=kitty\n").unwrap();
        std::fs::write(b.join("applications/kitty.desktop"), "[Desktop Entry]\nName=other\n").unwrap();
        let dirs = vec![a.clone(), b.clone()];
        assert_eq!(find(&dirs, "org.gnome.nautilus"), Some(b.join("applications/org.Gnome.Nautilus.desktop")));
        assert_eq!(find(&dirs, "kitty"), Some(a.join("applications/kitty.desktop")));
        assert_eq!(find(&dirs, "nothing"), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
