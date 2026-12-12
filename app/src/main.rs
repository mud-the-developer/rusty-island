//! `rusty-island`: the island daemon. Flags: `--demo` shows a made-up notification every few seconds. On Linux also
//! `dismiss`, `clear`, `launcher`, `apps`, `osd volume|brightness`, `install --user`, `uninstall --user` and `doctor`.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use island_core::{config::Config, i18n};
use island_draw::Fonts;
use island_platform::Island;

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
        return;
    }
    let demo = std::env::args().any(|a| a == "--demo");
    let config = config(win::config_dir());
    let lang = i18n::pick(std::env::var("RUSTY_ISLAND_LANGUAGE").ok().as_deref(), &config.language, &win::locale());
    let (regular, bold) = island_platform::default_fonts();
    let island = Island::new(config, lang, Fonts::new(&regular, &bold), 1.0);
    win::run(island, demo);
}

/// Keeps the daemon's memory small where transparent huge pages are `always`: there each thread's malloc arena would
/// take a 2 MB page. Inherited by every thread started after it; failure only costs memory.
#[cfg(target_os = "linux")]
fn no_huge_pages() {
    use std::ffi::{c_int, c_ulong};
    unsafe extern "C" {
        fn prctl(option: c_int, ...) -> c_int;
    }
    const PR_SET_THP_DISABLE: c_int = 41;
    // SAFETY: PR_SET_THP_DISABLE reads four integer arguments and touches no memory of ours.
    unsafe { prctl(PR_SET_THP_DISABLE, 1 as c_ulong, 0 as c_ulong, 0 as c_ulong, 0 as c_ulong) };
}

#[cfg(target_os = "linux")]
fn main() {
    use island_platform::linux::{self, cli, desk::Control};
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match cli::parse(&args) {
        Ok(cli::Command::Run { demo }) => {
            no_huge_pages();
            let config = config(cli::config_dir());
            let locale = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).unwrap_or_default();
            let lang = i18n::pick(std::env::var("RUSTY_ISLAND_LANGUAGE").ok().as_deref(), &config.language, &locale);
            let (regular, bold) = linux::fonts::resolve(config.island.font.as_deref());
            linux::run(Island::new(config, lang, Fonts::new(&regular, &bold), 1.0), demo)
        }
        Ok(cli::Command::Dismiss) => cli::control(Control::Dismiss),
        Ok(cli::Command::Clear) => cli::control(Control::Clear),
        Ok(cli::Command::Launcher) => cli::control(Control::Launcher),
        Ok(cli::Command::Apps) => cli::control(Control::Apps),
        Ok(cli::Command::Osd(kind)) => cli::control(Control::Osd(kind)),
        Ok(cli::Command::Install { force }) => cli::install(force),
        Ok(cli::Command::Uninstall) => cli::uninstall(),
        Ok(cli::Command::Doctor) => cli::doctor(),
        Ok(cli::Command::Help) => {
            println!("{}", cli::USAGE);
            0
        }
        Err(e) => {
            eprintln!("rusty-island: {e}\n{}", cli::USAGE);
            2
        }
    };
    std::process::exit(code);
}
