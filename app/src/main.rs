//! `rusty-island`: the island daemon. Flags: `--demo` shows a made-up notification every few seconds.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use island_core::{config::Config, i18n};
use island_draw::Fonts;
use island_platform::{Island, default_fonts};

fn config(dir: Option<std::path::PathBuf>) -> Config {
    let Some(text) = dir.and_then(|d| std::fs::read_to_string(d.join("config.toml")).ok()) else { return Config::default() };
    Config::parse(&text).unwrap_or_else(|e| {
        eprintln!("rusty-island: config.toml: {e}; using the defaults");
        Config::default()
    })
}

#[cfg(windows)]
fn main() {
    use island_platform::win;
    if !win::single_instance() {
        // already running: a second start brings a hidden notch back
        let _ = win::wake_running();
        return;
    }
    let demo = std::env::args().any(|a| a == "--demo");
    let config = config(win::config_dir());
    let lang = i18n::pick(std::env::var("RUSTY_ISLAND_LANGUAGE").ok().as_deref(), &config.language, &win::locale());
    let (regular, bold) = default_fonts();
    let island = Island::new(config, lang, Fonts::new(&regular, &bold), 1.0);
    win::run(island, demo);
}

#[cfg(not(windows))]
fn main() {
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .map(|d| d.join("rusty-island"));
    let config = config(dir);
    let locale = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let lang = i18n::pick(std::env::var("RUSTY_ISLAND_LANGUAGE").ok().as_deref(), &config.language, &locale);
    let (regular, bold) = default_fonts();
    let mut island = Island::new(config, lang, Fonts::new(&regular, &bold), 1.0);
    island.frame(16.0);
    eprintln!("rusty-island: the Wayland backend is not here yet (milestone 3); fonts found: {}", !regular.is_empty());
}
