//! `.desktop` files: an app id or desktop-entry name to the name people call the app and its icon.

use super::desk::DeskMsg;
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
/// removed; None when there is no entry or no `Exec=`. For niri's `Spawn`.
#[must_use]
pub fn exec_argv(id: &str) -> Option<Vec<String>> {
    let _ = id; // contract stub: C2
    None
}

/// Resolves each of `app_ids` to its [`island_core::dock::AppLook`] (`Name=`, `Icon=` through the icon theme at `px`, PNG or SVG) on a
/// short thread, and sends them as one [`DeskMsg::DockIcons`].
pub(super) fn looks(app_ids: Vec<String>, px: u32, tx: Sender<DeskMsg>) {
    let _ = (app_ids, px, tx); // contract stub: C2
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

/// `Name=` and `Icon=` of a `.desktop` file's `[Desktop Entry]` group.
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
            _ => {}
        }
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_and_icon_come_from_the_main_group_only() {
        let e = parse(
            "# c\n[Desktop Entry]\nType=Application\nName=Firefox\nName[ko]=파이어폭스\nGenericName=Web Browser\nIcon=firefox\n\n\
             [Desktop Action new-window]\nName=New Window\nIcon=other\n",
        );
        assert_eq!(e, Entry { name: Some("Firefox".into()), icon: Some("firefox".into()) });
        assert_eq!(parse("Name=Loose\n[Other]\nName=x\n"), Entry::default());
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
