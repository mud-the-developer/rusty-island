//! English and Korean labels. The language comes from (in order) the `RUSTY_ISLAND_LANGUAGE` variable, the config
//! file's `language`, and the system locale, as the niri control center picks it.

use crate::bar::CellState;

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
    Apps,
    SearchApps,
    NoMatchingApps,
    Workspace,
    Notification,
    Nothing,
    NowPlaying,
    CellSearch,
    CellRegistration(CellState),
}

#[must_use]
pub fn t(lang: Lang, key: Key) -> &'static str {
    use CellState::*;
    use Key::*;
    match (lang, key) {
        (Lang::En, Desktop) => "Desktop",
        (Lang::Ko, Desktop) => "바탕화면",
        (Lang::En, MediaToggle) => "Play / pause",
        (Lang::Ko, MediaToggle) => "재생 / 일시정지",
        (Lang::En, ControlCenter) => "Control Center",
        (Lang::Ko, ControlCenter) => "제어 센터",
        (Lang::En, Apps) => "Apps",
        (Lang::Ko, Apps) => "앱 서랍",
        (Lang::En, SearchApps) => "Search apps",
        (Lang::Ko, SearchApps) => "앱 검색",
        (Lang::En, NoMatchingApps) => "No matching apps",
        (Lang::Ko, NoMatchingApps) => "일치하는 앱 없음",
        (Lang::En, Workspace) => "Workspace",
        (Lang::Ko, Workspace) => "작업 공간",
        (Lang::En, Notification) => "Notification",
        (Lang::Ko, Notification) => "알림",
        (Lang::En, Nothing) => "Nothing playing",
        (Lang::Ko, Nothing) => "재생 중인 항목 없음",
        (Lang::En, NowPlaying) => "Now playing",
        (Lang::Ko, NowPlaying) => "지금 재생 중",
        (Lang::En, CellSearch) => "Search",
        (Lang::Ko, CellSearch) => "검색",
        (Lang::En, CellRegistration(Idle)) => "Idle",
        (Lang::Ko, CellRegistration(Idle)) => "대기",
        (Lang::En, CellRegistration(Home)) => "Home",
        (Lang::Ko, CellRegistration(Home)) => "홈망",
        (Lang::En, CellRegistration(Searching)) => "Searching",
        (Lang::Ko, CellRegistration(Searching)) => "검색 중",
        (Lang::En, CellRegistration(Denied)) => "Denied",
        (Lang::Ko, CellRegistration(Denied)) => "거부",
        (Lang::En, CellRegistration(Unknown)) => "Unknown",
        (Lang::Ko, CellRegistration(Unknown)) => "알 수 없음",
        (Lang::En, CellRegistration(Roaming)) => "Roaming",
        (Lang::Ko, CellRegistration(Roaming)) => "로밍",
        (Lang::En, CellRegistration(HomeSmsOnly)) => "Home · SMS only",
        (Lang::Ko, CellRegistration(HomeSmsOnly)) => "홈망 · 문자만 가능",
        (Lang::En, CellRegistration(RoamingSmsOnly)) => "Roaming · SMS only",
        (Lang::Ko, CellRegistration(RoamingSmsOnly)) => "로밍 · 문자만 가능",
        (Lang::En, CellRegistration(EmergencyOnly)) => "Emergency only",
        (Lang::Ko, CellRegistration(EmergencyOnly)) => "긴급 통화만 가능",
        (Lang::En, CellRegistration(HomeCsfbNotPreferred)) => "Home · CSFB not preferred",
        (Lang::Ko, CellRegistration(HomeCsfbNotPreferred)) => "홈망 · CSFB 비선호",
        (Lang::En, CellRegistration(RoamingCsfbNotPreferred)) => "Roaming · CSFB not preferred",
        (Lang::Ko, CellRegistration(RoamingCsfbNotPreferred)) => "로밍 · CSFB 비선호",
        (Lang::En, CellRegistration(AttachedRlos)) => "Attached for restricted services",
        (Lang::Ko, CellRegistration(AttachedRlos)) => "제한 서비스에 연결됨",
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
