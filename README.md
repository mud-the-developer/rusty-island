# rusty-island

A Dynamic Island and control center for **Windows** and **Arch Linux (niri)**, in one small Rust program.
It merges niri-notch-rs, the niri control center scripts and the WinRust Mac style into one codebase that draws
the same pixels on both systems. See [`legacy/`](legacy/README.md) for the old scripts and the
[archived niri-notch-rs source](https://github.com/mud-the-developer/rusty-island/tree/d13c8eb862b31bee06a5af682b6b844591585082/legacy/niri-notch-rs). The WinRust Mac style
(menu bar + dock that the notch sits in) is a patch in [`integrations/winrust/`](integrations/winrust/MAC-STYLE.md).

> Status: **milestone 1** — the island runs on Windows. The palette, the small tools, the Linux backend and a
> scrolling tiler for Windows follow (see the roadmap).

## The island

A black notch hanging from the top centre of the screen, as tall as WinRust's Mac menu bar when that runs.

| | compact | open (hover, a notification, an action) |
|---|---|---|
| shows | workspace dots, the front app, a status dot | app chip, the song or notification, workspace pills, play state |

- **Left click**: play / pause, or dismiss the notification on show.
- **Right click**: the control center (milestone 2).
- **Wheel**: previous / next workspace (Windows virtual desktops, niri workspaces).

On Windows it reads the front window, the media session (SMTC), notifications that arrive while it runs
(`UserNotificationListener`; allow notification access in Settings > Privacy) and the virtual desktops.
Notifications stay in Windows' history unless `dismiss_shown = true`.

## Build and run

```
cargo build --release
target\release\rusty-island.exe          # --demo shows a made-up notification every few seconds
```

Config (optional): `%APPDATA%\rusty-island\config.toml` on Windows, `~/.config/rusty-island/config.toml` on Linux.

```toml
language = "auto"        # "ko", "en"; RUSTY_ISLAND_LANGUAGE overrides it
[island]
top = 0                  # px from the screen's top edge at 100 % scale (0: a notch)
font_px = 13.0
# dismiss_shown = false  # drop a notification from the system once shown (Linux default: yes)
[agent]
command = "claude"       # the coding agent the control center runs (milestone 2)
```

## Layout

```
crates/core      pure logic, no I/O: island reducer, springs, i18n (en/ko), config     (tested)
crates/draw      tiny-skia + ab_glyph renderer -> premultiplied RGBA, the same on both systems
crates/platform  Island controller + backends: win/ (layered window, SMTC, notifications, desktops)
app              the rusty-island binary
integrations/    winrust/: the WinRust Mac style patch and its installer
legacy/          old scripts and links to archived source (not built)
```

Memory: about 4 MB private on Windows (fonts are memory-mapped, frames are drawn only while the pill moves).

## Roadmap

1. Core, renderer, Windows island ✅
2. Control center palette with Claude Code actions, window HUD, scratch terminal, wallpaper, power menu (Windows)
3. Linux backend: layer-shell surfaces, niri IPC, mako / playerctl, `install --user`, `doctor`
4. A niri-style scrolling tiler for Windows

## Credits

The island's state machine and spring come from niri-notch-rs (MIT). The Windows notification and media calls follow
WinRust's topbar (MIT / Apache-2.0).

MIT licensed.
