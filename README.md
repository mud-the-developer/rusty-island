# rusty-island

A Dynamic Island and control center for **Windows** and **Arch Linux (niri)**, in one small Rust program.
It merges niri-notch-rs, the niri control center scripts and the WinRust Mac style into one codebase that draws
the same pixels on both systems. The old projects are kept in [`legacy/`](legacy/README.md); the WinRust Mac style
(menu bar + dock that the notch sits in) is a patch in [`integrations/winrust/`](integrations/winrust/MAC-STYLE.md).

> Status: **milestone 3** — the island runs on Windows and on niri (Linux), where it is also the notification
> server. The palette, the small tools and a scrolling tiler for Windows follow (see the roadmap).

## The island

A black notch hanging from the top centre of the screen, as tall as WinRust's Mac menu bar when that runs.

| | compact | open (hover, a notification, an action) |
|---|---|---|
| shows | workspace dots, the front app, a status dot | app chip, the song or notification, workspace pills, play state |

- **Left click**: play / pause, or dismiss the notification on show.
- **Right click**: the control center (milestone 2; nothing yet on Linux).
- **Wheel**: previous / next workspace (Windows virtual desktops, niri workspaces of the island's output), or
  scrolls the notification list under the pointer.

On Windows it reads the front window, the media session (SMTC), notifications that arrive while it runs
(`UserNotificationListener`; allow notification access in Settings > Privacy) and the virtual desktops.
Notifications stay in Windows' history unless `dismiss_shown = true`.

## Linux (niri)

A layer-shell surface at the top centre of one output (crisp at fractional scales such as 125 %); clicks on the
transparent rest go to the windows below. It shows niri's focused app and the workspaces of its output, the MPRIS
player that plays (cover art from `file://` PNG or JPEG), and it **is the notification server**
(`org.freedesktop.Notifications`) in place of mako: banners, a list that keeps them until closed or cleared,
replacement, icons, click-to-open (activation tokens, default actions) and expiry.

```
cargo install --path app                 # into ~/.cargo/bin
rusty-island install --user              # systemd user unit + D-Bus activation; stops mako
rusty-island doctor                      # one line per check: Wayland, niri, the bus, who has the name, fonts
rusty-island dismiss                     # the newest notification (bind it in niri instead of makoctl dismiss)
rusty-island clear                       # all of them
rusty-island uninstall --user            # back to mako
```

`install` refuses to overwrite files it did not write (`--force` does). niri should start through `niri-session`,
so `graphical-session.target` runs and systemd knows `WAYLAND_DISPLAY` and `NIRI_SOCKET`; remove a
`spawn-at-startup "mako"` line from niri's config. Not there yet: SVG icons, http(s) covers and notification
action buttons (only the default action, by clicking the card).

## Build and run

```
cargo build --release
target\release\rusty-island.exe          # --demo shows a made-up notification every few seconds
```

Config (optional): `%APPDATA%\rusty-island\config.toml` on Windows, `~/.config/rusty-island/config.toml` on Linux.

```toml
language = "auto"        # "ko", "en"; RUSTY_ISLAND_LANGUAGE overrides it
[island]
top = 0                  # px from the screen's top edge at 100 % scale (0: a notch; Linux: negative sits over a bar)
font_px = 13.0
# dismiss_shown = false  # drop a notification from the system once shown (default: no)
# output = "eDP-1"       # Linux: the output the island sits on (default: the first)
# font = "Noto Sans"     # Linux: the font family, through fontconfig (default: sans-serif)
[agent]
command = "claude"       # the coding agent the control center runs (milestone 2)
```

## Layout

```
crates/core      pure logic, no I/O: island reducer, springs, i18n (en/ko), config     (tested)
crates/draw      tiny-skia + ab_glyph renderer -> premultiplied RGBA, the same on both systems
crates/platform  Island controller + backends: win/ (layered window, SMTC, notifications, desktops),
                 linux/ (layer shell, niri IPC, notification server, MPRIS, install/doctor)
app              the rusty-island binary
integrations/    winrust/: the WinRust Mac style patch and its installer
legacy/          the projects this grew out of, as they were (not built)
```

Memory: about 4 MB private on Windows (fonts are memory-mapped, frames are drawn only while the pill moves).

## Roadmap

1. Core, renderer, Windows island ✅
2. Control center palette with Claude Code actions, window HUD, scratch terminal, wallpaper, power menu (Windows)
3. Linux backend: layer-shell surface, niri IPC, notification server, MPRIS, `install --user`, `doctor` ✅
4. A niri-style scrolling tiler for Windows

## Credits

The island's state machine and spring come from niri-notch-rs (MIT). The Windows notification and media calls follow
WinRust's topbar (MIT / Apache-2.0).

MIT licensed.
