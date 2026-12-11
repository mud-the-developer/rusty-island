//! The dock's pins written back to `~/.config/rusty-island/config.toml` (milestone 4, W3 owns this file, V12): only
//! the `pins = [...]` value of `[dock]` is replaced (from `pins =` to its matching `]`, counting brackets and skipping
//! strings and comments); the key is inserted after `[dock]` when absent, and `[dock]` is created when missing; CRLF
//! is kept. Written to a temporary file renamed onto the canonicalised path, so a dotfile symlink stays.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

/// `text` (the config file, possibly empty) with `[dock] pins` set to `pins`, the rest kept byte for byte.
#[must_use]
pub fn rewrite(text: &str, pins: &[String]) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let value = toml_array(pins);
    match find(text) {
        Found::Value(start, end) => format!("{}{value}{}", &text[..start], &text[end..]),
        Found::Table(at) => {
            let (head, tail) = text.split_at(at);
            let sep = if head.ends_with('\n') { "" } else { nl };
            format!("{head}{sep}pins = {value}{nl}{tail}")
        }
        Found::Nothing if text.trim().is_empty() => format!("{text}[dock]{nl}pins = {value}{nl}"),
        Found::Nothing => {
            let sep = if text.ends_with('\n') { nl.to_string() } else { format!("{nl}{nl}") };
            format!("{text}{sep}[dock]{nl}pins = {value}{nl}")
        }
    }
}

/// The newest [`save`]: an older one still waiting for the lock has nothing to write.
static LATEST: AtomicU64 = AtomicU64::new(0);
/// One write at a time.
static WRITING: Mutex<()> = Mutex::new(());

/// Writes `pins` into the config file, off the main thread.
pub fn save(pins: Vec<String>) {
    let Some(path) = super::cli::config_dir().map(|d| d.join("config.toml")) else {
        eprintln!("rusty-island: no $HOME: the dock's pins are not saved");
        return;
    };
    let generation = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
    let run = move || {
        let _one = WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if LATEST.load(Ordering::SeqCst) != generation {
            return;
        }
        if let Err(e) = store(&path, &pins) {
            eprintln!("rusty-island: saving the dock's pins to {}: {e}", path.display());
        }
    };
    if let Err(e) = std::thread::Builder::new().name("dock-pins".into()).spawn(run) {
        eprintln!("rusty-island: no thread: {e}");
    }
}

/// Rewrites the pins in the file at `path` (created with only `[dock]` when missing): into a temporary file next to
/// the real file (a symlink followed), then renamed onto it, with the old file's permissions. A rewrite that would
/// break a config that parses is not written.
fn store(path: &Path, pins: &[String]) -> io::Result<()> {
    let real = real_path(path)?;
    let old = match fs::read_to_string(&real) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let new = rewrite(&old, pins);
    if new == old {
        return Ok(());
    }
    use island_core::config::Config;
    if let Err(e) = Config::parse(&new)
        && Config::parse(&old).is_ok()
    {
        return Err(io::Error::other(format!("the file would not parse after the change ({e}); left alone")));
    }
    let dir = real.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let name = real.file_name().map_or_else(|| "config.toml".into(), |n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let written = (|| {
        fs::write(&tmp, new.as_bytes())?;
        if let Ok(meta) = fs::metadata(&real) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::File::open(&tmp)?.sync_all()?;
        fs::rename(&tmp, &real)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// The file `path` names: its canonical path, through symlinks (a dangling one's target too, so it is created
/// rather than replaced).
fn real_path(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(p) => Ok(p),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut p = path.to_path_buf();
            // a dangling symlink (or a chain of them): write where it points
            for _ in 0..16 {
                match fs::read_link(&p) {
                    Ok(target) => p = p.parent().map_or_else(|| target.clone(), |d| d.join(&target)),
                    Err(_) => return Ok(p),
                }
            }
            Err(io::Error::other("too many levels of symbolic links"))
        }
        Err(e) => Err(e),
    }
}

/// `pins` as a one-line TOML array of basic strings.
fn toml_array(pins: &[String]) -> String {
    let mut out = String::from("[");
    for (i, p) in pins.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('"');
        for c in p.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
    }
    out.push(']');
    out
}

/// What the config has of `[dock] pins`.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    /// The value's byte range.
    Value(usize, usize),
    /// `[dock]` without the key: where the line after its header starts (the end when the header is the last line).
    Table(usize),
    Nothing,
}

/// Finds `[dock] pins` statement by statement: table headers and keys only at the start of a statement, values
/// skipped whole (strings, multi-line strings, arrays and inline tables with their comments), so brackets and
/// `[dock]` inside strings or comments are not taken.
fn find(text: &str) -> Found {
    let b = text.as_bytes();
    let mut i = 0;
    let mut table: Option<usize> = None;
    let mut in_dock = false;
    while i < b.len() {
        let j = skip_blank(b, i);
        match b.get(j) {
            None => break,
            Some(b'\n' | b'\r' | b'#') => i = next_line(b, j),
            Some(b'[') => {
                let array = b.get(j + 1) == Some(&b'[');
                let start = j + if array { 2 } else { 1 };
                let end = skip_key(b, start, b']');
                in_dock = !array && unquote(&text[start..end.min(b.len())]) == "dock";
                i = next_line(b, end);
                if in_dock && table.is_none() {
                    table = Some(i);
                }
            }
            Some(_) => {
                let eq = skip_key(b, j, b'=');
                if eq >= b.len() || b[eq] != b'=' {
                    i = next_line(b, eq);
                    continue;
                }
                let start = skip_blank(b, eq + 1);
                let end = skip_value(b, start);
                if in_dock && unquote(&text[j..eq]) == "pins" {
                    return Found::Value(start, end);
                }
                i = next_line(b, end);
            }
        }
    }
    table.map_or(Found::Nothing, Found::Table)
}

/// A key or table name without its surrounding blanks and quotes.
fn unquote(key: &str) -> &str {
    let k = key.trim();
    let quoted = k.len() >= 2 && ((k.starts_with('"') && k.ends_with('"')) || (k.starts_with('\'') && k.ends_with('\'')));
    if quoted { &k[1..k.len() - 1] } else { k }
}

fn skip_blank(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

/// Past the next newline (the end when there is none).
fn next_line(b: &[u8], i: usize) -> usize {
    b[i.min(b.len())..].iter().position(|&c| c == b'\n').map_or(b.len(), |p| i + p + 1)
}

/// The position of `stop` after a key or table name starting at `i` (quoted parts skipped), or of the newline or
/// end it runs into first.
fn skip_key(b: &[u8], mut i: usize, stop: u8) -> usize {
    while i < b.len() {
        match b[i] {
            c if c == stop => return i,
            b'\n' => return i,
            b'"' | b'\'' => i = skip_string(b, i),
            _ => i += 1,
        }
    }
    i
}

/// The end of the value starting at `i`: a string, an array or inline table to its matching bracket, else a bare
/// value up to a comment or the line's end (trailing blanks left out).
fn skip_value(b: &[u8], i: usize) -> usize {
    match b.get(i) {
        Some(b'"' | b'\'') => skip_string(b, i),
        Some(b'[' | b'{') => {
            let mut depth = 0usize;
            let mut k = i;
            while k < b.len() {
                match b[k] {
                    b'[' | b'{' => {
                        depth += 1;
                        k += 1;
                    }
                    b']' | b'}' => {
                        depth -= 1;
                        k += 1;
                        if depth == 0 {
                            return k;
                        }
                    }
                    b'"' | b'\'' => k = skip_string(b, k),
                    b'#' => k = next_line(b, k),
                    _ => k += 1,
                }
            }
            k
        }
        _ => {
            let mut k = i;
            while k < b.len() && !matches!(b[k], b'\n' | b'\r' | b'#') {
                k += 1;
            }
            while k > i && matches!(b[k - 1], b' ' | b'\t') {
                k -= 1;
            }
            k
        }
    }
}

/// Past the string starting at `i` (basic or literal, one- or multi-line); an unclosed one runs to the end (a
/// one-line one to its line's end).
fn skip_string(b: &[u8], i: usize) -> usize {
    let q = b[i];
    let basic = q == b'"';
    if b.get(i + 1) == Some(&q) && b.get(i + 2) == Some(&q) {
        let mut k = i + 3;
        while k < b.len() {
            if basic && b[k] == b'\\' {
                k += 2;
            } else if b[k] == q && b.get(k + 1) == Some(&q) && b.get(k + 2) == Some(&q) {
                // up to two more quotes belong to the content ("""a""""")
                let mut end = k + 3;
                while end < b.len() && b[end] == q && end < k + 5 {
                    end += 1;
                }
                return end;
            } else {
                k += 1;
            }
        }
        return b.len();
    }
    let mut k = i + 1;
    while k < b.len() {
        match b[k] {
            b'\\' if basic => k += 2,
            b'\n' => return k,
            c if c == q => return k + 1,
            _ => k += 1,
        }
    }
    b.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use island_core::config::Config;

    fn pins(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| (*s).to_string()).collect()
    }

    fn parsed(text: &str) -> Vec<String> {
        Config::parse(text).unwrap().dock.pins
    }

    #[test]
    fn a_one_line_value_is_replaced_and_the_rest_kept() {
        let text = "language = \"ko\"\n\n[dock]\nenabled = true\npins = [\"kitty\", \"firefox\"]   # mine\nicon_px = 44\n\n[bar]\nenabled = true\n";
        let out = rewrite(text, &pins(&["firefox", "kitty", "foot"]));
        assert_eq!(out, text.replace("[\"kitty\", \"firefox\"]", "[\"firefox\", \"kitty\", \"foot\"]"));
        assert_eq!(parsed(&out), ["firefox", "kitty", "foot"]);
        assert_eq!(Config::parse(&out).unwrap().dock.icon_px, 44);
        assert_eq!(rewrite(&out, &pins(&["firefox", "kitty", "foot"])), out, "the same pins: the same bytes");
        assert_eq!(parsed(&rewrite(text, &[])), Vec::<String>::new());
    }

    #[test]
    fn a_multi_line_value_with_comments_and_brackets_in_strings_is_replaced_whole() {
        let text = "[dock]\npins = [\n  \"kitty\", # the terminal ]\n  \"we]ird[\",\n  'lit]eral',\n  \"\"\"multi\n] line\"\"\",\n]\nicon_px = 40\n# [dock] in a comment\n";
        let out = rewrite(text, &pins(&["a\"b", "c\\d"]));
        assert_eq!(out, "[dock]\npins = [\"a\\\"b\", \"c\\\\d\"]\nicon_px = 40\n# [dock] in a comment\n");
        assert_eq!(parsed(&out), ["a\"b", "c\\d"]);
    }

    #[test]
    fn only_the_dock_tables_key_counts() {
        let text = "title = \"\"\"\n[dock]\npins = [\"no\"]\n\"\"\"\n[other]\npins = [\"x\"]\n[dock.extra]\npins = [\"y\"]\n[dock]\n'pins' = [\"old\"]\n";
        let out = rewrite(text, &pins(&["new"]));
        assert_eq!(out, text.replace("'pins' = [\"old\"]", "'pins' = [\"new\"]"));
        // a [[dock]] array table is not the dock table
        let arrays = "[[dock]]\npins = [\"x\"]\n";
        assert_eq!(rewrite(arrays, &pins(&["k"])), format!("{arrays}\n[dock]\npins = [\"k\"]\n"));
    }

    #[test]
    fn a_missing_key_goes_right_after_the_header() {
        let text = "[dock] # the dock\nenabled = true\n[bar]\nenabled = false\n";
        let out = rewrite(text, &pins(&["kitty"]));
        assert_eq!(out, "[dock] # the dock\npins = [\"kitty\"]\nenabled = true\n[bar]\nenabled = false\n");
        assert_eq!(rewrite("[dock]", &pins(&["kitty"])), "[dock]\npins = [\"kitty\"]\n", "the header on the last line");
        assert_eq!(parsed(&out), ["kitty"]);
    }

    #[test]
    fn a_missing_table_is_added_at_the_end() {
        assert_eq!(rewrite("", &pins(&["kitty"])), "[dock]\npins = [\"kitty\"]\n", "a new file: only [dock]");
        let text = "language = \"ko\"\n[bar]\nenabled = true";
        let out = rewrite(text, &pins(&["kitty", "foot"]));
        assert_eq!(out, format!("{text}\n\n[dock]\npins = [\"kitty\", \"foot\"]\n"));
        assert_eq!(parsed(&out), ["kitty", "foot"]);
        assert_eq!(rewrite("a = 1\n", &pins(&[])), "a = 1\n\n[dock]\npins = []\n");
    }

    #[test]
    fn crlf_files_stay_crlf() {
        let text = "language = \"ko\"\r\n[dock]\r\npins = [\r\n  \"kitty\",\r\n]\r\n";
        assert_eq!(rewrite(text, &pins(&["foot"])), "language = \"ko\"\r\n[dock]\r\npins = [\"foot\"]\r\n");
        let no_key = "[dock]\r\nenabled = true\r\n";
        assert_eq!(rewrite(no_key, &pins(&["foot"])), "[dock]\r\npins = [\"foot\"]\r\nenabled = true\r\n");
        let no_table = "[bar]\r\nenabled = true\r\n";
        let out = rewrite(no_table, &pins(&["foot"]));
        assert_eq!(out, "[bar]\r\nenabled = true\r\n\r\n[dock]\r\npins = [\"foot\"]\r\n");
        assert!(!out.replace("\r\n", "").contains('\n'), "no bare LF");
        assert_eq!(parsed(&out), ["foot"]);
    }

    /// A fresh directory under the system's temp dir, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("ri-pins-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_file_is_replaced_through_a_symlink_which_stays() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let t = TempDir::new("link");
        let dots = t.0.join("dots");
        let conf = t.0.join("conf");
        fs::create_dir_all(&dots).unwrap();
        fs::create_dir_all(&conf).unwrap();
        let real = dots.join("config.toml");
        fs::write(&real, "# mine\n[dock]\npins = [\"kitty\"]\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        let link = conf.join("config.toml");
        symlink("../dots/config.toml", &link).unwrap();
        store(&link, &pins(&["foot", "kitty"])).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link stays a link");
        assert_eq!(fs::read_to_string(&real).unwrap(), "# mine\n[dock]\npins = [\"foot\", \"kitty\"]\n");
        assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600, "its permissions too");
        let leftovers: Vec<_> = fs::read_dir(&dots).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(leftovers.len(), 1, "no temporary file left: {leftovers:?}");
        // a dangling link: its target is created, the link kept
        let gone = conf.join("gone.toml");
        symlink("../dots/new.toml", &gone).unwrap();
        store(&gone, &pins(&["kitty"])).unwrap();
        assert!(fs::symlink_metadata(&gone).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(dots.join("new.toml")).unwrap(), "[dock]\npins = [\"kitty\"]\n");
    }

    #[test]
    fn a_missing_file_is_created_and_a_broken_config_is_not_made_worse() {
        let t = TempDir::new("new");
        let path = t.0.join("rusty-island/config.toml");
        store(&path, &pins(&["kitty"])).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "[dock]\npins = [\"kitty\"]\n");
        // a file that does not parse already is still rewritten (only the pins change)
        let broken = t.0.join("broken.toml");
        fs::write(&broken, "language = \n[dock]\npins = []\n").unwrap();
        store(&broken, &pins(&["foot"])).unwrap();
        assert_eq!(fs::read_to_string(&broken).unwrap(), "language = \n[dock]\npins = [\"foot\"]\n");
    }
}
