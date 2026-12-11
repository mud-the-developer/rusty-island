//! SSH hosts for the launcher (W4): the `Host` entries of `~/.ssh/config` and the files it `Include`s, without
//! wildcard patterns (`*`, `?`), negations (`!`) or `Match` blocks.

/// How deep `Include` may nest (ssh's own limit is 16).
const DEPTH: usize = 8;

/// The host names in `config` (the file's text), in order, without duplicates. `include` reads an `Include`
/// argument (as written: `~`, relative paths and globs are the caller's to resolve) into the texts of the files it
/// names, in order.
#[must_use]
pub fn hosts(config: &str, include: &mut dyn FnMut(&str) -> Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    walk(config, include, 0, &mut out);
    out
}

fn walk(config: &str, include: &mut dyn FnMut(&str) -> Vec<String>, depth: usize, out: &mut Vec<String>) {
    for line in config.lines() {
        let Some((key, args)) = split_line(line) else { continue };
        if key.eq_ignore_ascii_case("host") {
            for name in args {
                let usable = !name.is_empty() && !name.contains(['*', '?', '!']) && !name.starts_with('-');
                if usable && !out.contains(&name) {
                    out.push(name);
                }
            }
        } else if key.eq_ignore_ascii_case("include") && depth < DEPTH {
            for pattern in args {
                for text in include(&pattern) {
                    walk(&text, include, depth + 1, out);
                }
            }
        }
        // `Match` declares no host names; its lines and anything else are skipped
    }
}

/// A config line as its keyword and arguments: `Key value value`, `Key=value`, double quotes grouping. None for
/// blank lines and comments.
fn split_line(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let split = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
    let (key, rest) = line.split_at(split);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    let mut args = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in rest.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    args.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            '#' if !quoted && !any => break, // a trailing comment
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        args.push(cur);
    }
    Some((key.to_string(), args))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Vec<String> {
        Vec::new()
    }

    #[test]
    fn host_lines_with_several_names_and_patterns() {
        let cfg = "# mine\nHost a b\n  HostName 10.0.0.1\nHost *\n  ForwardAgent no\nhost=c\nHost d*.lab !e f\nHOST \"g\" a\n";
        assert_eq!(hosts(cfg, &mut none), ["a", "b", "c", "f", "g"]);
    }

    #[test]
    fn match_blocks_declare_no_hosts() {
        let cfg = "Match host x exec \"true\"\n  User me\nHost real\nMatch all\n";
        assert_eq!(hosts(cfg, &mut none), ["real"]);
    }

    #[test]
    fn includes_are_read_in_place_and_nesting_stops() {
        let cfg = "Host first\nInclude config.d/* ~/.ssh/extra\nHost last\n";
        let mut asked = Vec::new();
        let got = hosts(cfg, &mut |p: &str| {
            asked.push(p.to_string());
            match p {
                "config.d/*" => vec!["Host lab1 lab2\n".into(), "Host first\nHost *.x\n".into()],
                "~/.ssh/extra" => vec!["Include loop\nHost extra\n".into()],
                "loop" => vec!["Include loop\n".into()],
                _ => Vec::new(),
            }
        });
        assert_eq!(got, ["first", "lab1", "lab2", "extra", "last"]);
        assert_eq!(asked.iter().filter(|p| *p == "loop").count(), DEPTH - 1, "a file including itself stops");
    }

    #[test]
    fn odd_lines() {
        assert_eq!(hosts("Host\nHost -oProxyCommand=x ok # comment\n\tHost   tabbed\n", &mut none), ["ok", "tabbed"]);
    }
}
