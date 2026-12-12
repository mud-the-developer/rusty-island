//! The launcher's providers (W4): apps, calculator, clipboard, commands, SSH hosts, emoji. Each turns the query and
//! what the backend read into scored entries ([`super::Scored`]): the match ([`rank`]) plus the history's boost.

use super::{
    Action, App, Clip, Command, Entry, History, Kind, Scored, app_key,
    calc::{self, CalcError},
    rank,
};
use crate::{control::Profile, emoji, i18n::Lang};

fn entry(kind: Kind, title: impl Into<String>, subtitle: impl Into<String>, action: Action) -> Entry {
    Entry { kind, title: title.into(), subtitle: subtitle.into(), action, icon: None }
}

/// The match plus the history's boost for `e`.
fn boosted(score: u32, e: Entry, history: &History) -> Scored {
    let boost = e.key().map_or(0, |k| history.boost(&k));
    (score + boost, e)
}

/// The rest of `q` after one of `words` ("ssh lab" → "lab"), when `q` starts with one as a whole word.
fn after_keyword<'a>(q: &'a str, words: &[&str]) -> Option<&'a str> {
    words.iter().find_map(|w| {
        let head = q.get(..w.len()).filter(|h| h.eq_ignore_ascii_case(w))?;
        let rest = &q[head.len()..];
        (rest.is_empty() || rest.starts_with(' ')).then(|| rest.trim())
    })
}

/// The calculator's row for `q` when it is a calculation: the result (Enter copies it), or why there is none.
#[must_use]
pub fn calc(q: &str, lang: Lang) -> Option<Entry> {
    let expr = calc::wanted(q)?;
    let ko = lang == Lang::Ko;
    let (title, action) = match calc::eval(expr) {
        Ok(v) => {
            let s = calc::format(v);
            (s.clone(), Action::Copy(s))
        }
        Err(CalcError::NotAnExpression) => return None,
        Err(CalcError::DivideByZero) => ((if ko { "0으로 나눌 수 없음" } else { "Division by zero" }).to_string(), Action::None),
        Err(CalcError::Overflow) => ((if ko { "값이 너무 큼" } else { "Too large" }).to_string(), Action::None),
        Err(CalcError::Undefined) => ((if ko { "정의되지 않음" } else { "Undefined" }).to_string(), Action::None),
    };
    Some(entry(Kind::Calc, title, expr.to_string(), action))
}

/// The apps matching `q` by name, generic name, keywords and program; with an empty query the ones used before.
#[must_use]
pub fn apps(q: &str, apps: &[App], history: &History) -> Vec<Scored> {
    apps.iter()
        .filter_map(|a| {
            let score = app_score(q, a, history)?;
            Some((score, entry(Kind::App, &a.name, &a.generic, Action::Launch(a.id.clone()))))
        })
        .collect()
}

/// The app's match plus the history boost, shared by the launcher and the drawer.
#[must_use]
pub fn app_score(q: &str, app: &App, history: &History) -> Option<u32> {
    if q.is_empty() {
        let boost = history.boost(&app_key(&app.id));
        return (boost > 0).then_some(boost);
    }
    let fields = [app.name.as_str(), app.generic.as_str(), app.exec.as_str()].into_iter().chain(app.keywords.split(';')).filter(|f| !f.is_empty());
    rank::best(q, fields).map(|s| s + history.boost(&app_key(&app.id)))
}

struct Cmd {
    c: Command,
    en: &'static str,
    ko: &'static str,
    keywords: &'static str,
}

fn command_list(dnd: bool) -> [Cmd; 9] {
    let (dnd_en, dnd_ko) = if dnd { ("Turn Off Do Not Disturb", "방해 금지 끄기") } else { ("Turn On Do Not Disturb", "방해 금지 켜기") };
    [
        Cmd { c: Command::Lock, en: "Lock Screen", ko: "화면 잠금", keywords: "lock;swaylock;잠금" },
        Cmd { c: Command::Overview, en: "Show Overview", ko: "전체 창 보기", keywords: "overview;windows;niri;창" },
        Cmd { c: Command::ToggleDnd, en: dnd_en, ko: dnd_ko, keywords: "dnd;do not disturb;focus;notifications;방해 금지;알림" },
        Cmd { c: Command::UeLogs(true), en: "Start UE Logs", ko: "UE 로그 시작", keywords: "ue;5g;logs;dashboard;start;로그" },
        Cmd { c: Command::UeLogs(false), en: "Stop UE Logs", ko: "UE 로그 중지", keywords: "ue;5g;logs;dashboard;stop;로그" },
        Cmd { c: Command::UeDashboard, en: "Open UE Dashboard", ko: "UE 대시보드 열기", keywords: "ue;5g;dashboard;open;대시보드" },
        Cmd { c: Command::Profile(Profile::PowerSaver), en: "Power Saver Mode", ko: "절전 모드", keywords: "power;battery;saver;profile;전원;배터리" },
        Cmd { c: Command::Profile(Profile::Balanced), en: "Balanced Power Mode", ko: "균형 모드", keywords: "power;balanced;profile;전원" },
        Cmd { c: Command::Profile(Profile::Performance), en: "Performance Mode", ko: "성능 모드", keywords: "power;performance;profile;전원" },
    ]
}

/// The launcher's commands matching `q` in either language, titled in `lang` (with an empty query all of them, the
/// used ones first). `dnd`: do not disturb is on, so its command turns it off.
#[must_use]
pub fn commands(q: &str, lang: Lang, dnd: bool, history: &History) -> Vec<Scored> {
    command_list(dnd)
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let (title, other) = if lang == Lang::Ko { (c.ko, c.en) } else { (c.en, c.ko) };
            let e = entry(Kind::Command, title, other, Action::Command(c.c));
            if q.is_empty() {
                return Some(boosted(100 - i as u32, e, history));
            }
            let fields = [title, other].into_iter().chain(c.keywords.split(';'));
            rank::best(q, fields).map(|s| boosted(s, e, history))
        })
        .collect()
}

/// The SSH hosts matching `q`; "ssh" alone lists them all, "ssh lab" those matching "lab". None for an empty query.
#[must_use]
pub fn ssh(q: &str, hosts: &[String], history: &History) -> Vec<Scored> {
    let (q, all) = match after_keyword(q, &["ssh"]) {
        Some(rest) => (rest, true),
        None => (q, false),
    };
    if q.is_empty() && !all {
        return Vec::new();
    }
    hosts
        .iter()
        .filter_map(|h| {
            let e = entry(Kind::Ssh, h, format!("kitty ssh {h}"), Action::Ssh(h.clone()));
            let s = if q.is_empty() { Some(rank::WORD) } else { rank::score(q, h) };
            s.map(|s| boosted(s, e, history))
        })
        .collect()
}

/// The clipboard rows matching `q` (prefix, word start or anywhere in the text), newest first among equals; with an
/// empty query, or after "clip" / "클립보드", the newest ones.
#[must_use]
pub fn clips(q: &str, clips: &[Clip]) -> Vec<Scored> {
    let (q, all) = match after_keyword(q, &["clipboard", "clip", "클립보드", "클립"]) {
        Some(rest) => (rest, true),
        None => (q, q.is_empty()),
    };
    let lower = q.to_lowercase();
    clips
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let newer = 300u32.saturating_sub(i as u32);
            let s = if q.is_empty() {
                Some(if all { rank::WORD } else { 0 })
            } else {
                rank::score(q, &c.preview).filter(|s| *s >= rank::WORD).or_else(|| c.preview.to_lowercase().contains(&lower).then_some(rank::FUZZY))
            }?;
            Some((s + newer, entry(Kind::Clip, &c.preview, "", Action::Clip(c.line.clone()))))
        })
        .collect()
}

/// The emoji whose English or Korean name or keywords start with `q` (or a word of them do), titled in `lang` with
/// the other language's name under it; with an empty query all of them in the table's order.
#[must_use]
pub fn emoji(q: &str, lang: Lang, history: &History) -> Vec<Scored> {
    emoji::TABLE
        .iter()
        .enumerate()
        .filter_map(|(i, em)| {
            let (en, ko) = (em.name_en(), em.name_ko());
            let s = if q.is_empty() {
                emoji::TABLE.len().saturating_sub(i) as u32
            } else {
                // names before keywords; only prefix and word-start matches (fuzzy over a thousand names is noise)
                let name = [en, ko].into_iter().filter(|f| !f.is_empty()).filter_map(|f| rank::word_score(q, f)).max();
                let word = em.en.split('|').skip(1).chain(em.ko.split('|').skip(1)).filter_map(|f| rank::word_score(q, f)).max().map(|s| s.saturating_sub(60));
                name.max(word).filter(|s| *s >= rank::WORD)?
            };
            let (title, other) = if lang == Lang::Ko && !ko.is_empty() { (ko.to_string(), capitalized(en)) } else { (capitalized(en), ko.to_string()) };
            Some(boosted(s, entry(Kind::Emoji, title, other, Action::Copy(em.ch.to_string())), history))
        })
        .collect()
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculator_rows() {
        assert_eq!(calc("=2^10", Lang::En).map(|e| (e.title, e.subtitle)), Some(("1024".into(), "2^10".into())));
        assert_eq!(calc("1/0", Lang::Ko).map(|e| (e.title, e.action)), Some(("0으로 나눌 수 없음".into(), Action::None)));
        assert_eq!(calc("7z", Lang::En), None);
        assert_eq!(calc("= hello", Lang::En), None);
    }

    #[test]
    fn commands_match_in_both_languages() {
        let h = History::default();
        let titles = |q, lang| commands(q, lang, false, &h).into_iter().map(|s| s.1.title).collect::<Vec<_>>();
        assert_eq!(titles("lock", Lang::En), ["Lock Screen"]);
        assert_eq!(titles("잠금", Lang::En), ["Lock Screen"]);
        assert_eq!(titles("lock", Lang::Ko), ["화면 잠금"]);
        assert_eq!(titles("", Lang::En).len(), 9);
        assert_eq!(commands("dnd", Lang::En, true, &h)[0].1.title, "Turn Off Do Not Disturb");
        let ue: Vec<_> = commands("5g", Lang::En, false, &h).into_iter().map(|s| s.1.action).collect();
        assert_eq!(ue.len(), 3);
        assert!(ue.contains(&Action::Command(Command::UeDashboard)));
        assert_eq!(titles("대시보드", Lang::Ko), ["UE 대시보드 열기"]);
    }

    #[test]
    fn ssh_and_clipboard_keywords_list_everything() {
        let h = History::default();
        let hosts = vec!["lab1".to_string(), "x13s".to_string()];
        assert!(ssh("", &hosts, &h).is_empty());
        assert_eq!(ssh("ssh", &hosts, &h).len(), 2);
        assert_eq!(ssh("ssh x", &hosts, &h).len(), 1);
        assert_eq!(ssh("lab", &hosts, &h)[0].1.action, Action::Ssh("lab1".into()));
        let clips_in = vec![Clip { line: "2\tnew text".into(), preview: "new text".into() }, Clip { line: "1\told stuff".into(), preview: "old stuff".into() }];
        assert_eq!(clips("clip", &clips_in).len(), 2);
        assert_eq!(clips("tex", &clips_in).len(), 1);
        assert_eq!(clips("ld st", &clips_in).len(), 1, "anywhere in the text");
        let all = clips("", &clips_in);
        assert!(all[0].0 > all[1].0, "newest first");
    }

    #[test]
    fn emoji_are_found_by_english_and_korean_names() {
        let h = History::default();
        let found = |q: &str, lang| {
            let mut v = emoji(q, lang, &h);
            v.sort_by_key(|s| std::cmp::Reverse(s.0));
            v.into_iter().map(|s| s.1).collect::<Vec<_>>()
        };
        let smile = found("grinning face", Lang::En);
        assert_eq!(smile[0].action, Action::Copy("😀".into()));
        assert_eq!(smile[0].title, "Grinning face");
        let laugh = found("웃음", Lang::Ko);
        assert!(laugh.iter().any(|e| e.action == Action::Copy("😀".into())));
        assert!(laugh.iter().all(|e| !e.title.is_empty()));
        assert_eq!(laugh.iter().find(|e| e.action == Action::Copy("😀".into())).map(|e| e.title.as_str()), Some("활짝 웃는 얼굴"));
        assert!(found("zzzzqq", Lang::En).is_empty());
    }
}
