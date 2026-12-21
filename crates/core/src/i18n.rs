//! English and Korean labels. The language comes from (in order) the `RUSTY_ISLAND_LANGUAGE` variable, the config
//! file's `language`, and the system locale, as the niri control center picks it.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Ko,
}

/// `setting` is "auto", "ko" or "en"; `env` the override variable; `locale` the system's ("ko_KR.UTF-8", "ko-KR").
#[must_use]
pub fn pick(env: Option<&str>, setting: &str, locale: &str) -> Lang {
    let choice = env.filter(|e| !e.trim().is_empty()).unwrap_or(setting).trim().to_ascii_lowercase();
    match choice.as_str() {
        "ko" => Lang::Ko,
        "en" => Lang::En,
        _ if locale.to_ascii_lowercase().starts_with("ko") => Lang::Ko,
        _ => Lang::En,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Desktop,
    MediaToggle,
    ControlCenter,
    Workspace,
    Notification,
    Nothing,
    NowPlaying,
    PauseNotifications,
    ResumeNotifications,
    HideNotch,
    ForAnHour,
    ForToday,
    UntilResumed,
    UntilResumedHint,
    Paused,
}

#[must_use]
pub fn t(lang: Lang, key: Key) -> &'static str {
    use Key::*;
    match (lang, key) {
        (Lang::En, Desktop) => "Desktop",
        (Lang::Ko, Desktop) => "바탕화면",
        (Lang::En, MediaToggle) => "Play / pause",
        (Lang::Ko, MediaToggle) => "재생 / 일시정지",
        (Lang::En, ControlCenter) => "Control Center",
        (Lang::Ko, ControlCenter) => "제어 센터",
        (Lang::En, Workspace) => "Workspace",
        (Lang::Ko, Workspace) => "작업 공간",
        (Lang::En, Notification) => "Notification",
        (Lang::Ko, Notification) => "알림",
        (Lang::En, Nothing) => "Nothing playing",
        (Lang::Ko, Nothing) => "재생 중인 항목 없음",
        (Lang::En, NowPlaying) => "Now playing",
        (Lang::Ko, NowPlaying) => "지금 재생 중",
        (Lang::En, PauseNotifications) => "Pause pop-ups",
        (Lang::Ko, PauseNotifications) => "알림 일시중지",
        (Lang::En, ResumeNotifications) => "Resume pop-ups",
        (Lang::Ko, ResumeNotifications) => "알림 다시 켜기",
        (Lang::En, HideNotch) => "Hide the notch",
        (Lang::Ko, HideNotch) => "노치 숨기기",
        (Lang::En, ForAnHour) => "For 1 hour",
        (Lang::Ko, ForAnHour) => "1시간",
        (Lang::En, ForToday) => "Until tomorrow",
        (Lang::Ko, ForToday) => "오늘 하루",
        (Lang::En, UntilResumed) => "Until I turn them back on",
        (Lang::Ko, UntilResumed) => "다시 켤 때까지",
        (Lang::En, UntilResumedHint) => "Until Ctrl+Alt+N",
        (Lang::Ko, UntilResumedHint) => "Ctrl+Alt+N을 누를 때까지",
        (Lang::En, Paused) => "Paused",
        (Lang::Ko, Paused) => "일시중지됨",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_beats_the_setting_which_beats_the_locale() {
        assert_eq!(pick(Some("en"), "ko", "ko_KR.UTF-8"), Lang::En);
        assert_eq!(pick(None, "ko", "en_US"), Lang::Ko);
        assert_eq!(pick(None, "auto", "ko-KR"), Lang::Ko);
        assert_eq!(pick(Some(""), "auto", "en-US"), Lang::En);
    }
}
