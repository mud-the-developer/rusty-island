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
rusty-island doctor                      # one line per check: Wayland, niri, the bus, who has the name, fonts, the bar's sources
rusty-island dismiss                     # the newest notification (bind it in niri instead of makoctl dismiss)
rusty-island clear                       # all of them
rusty-island uninstall --user            # back to mako
```

`install` refuses to overwrite files it did not write (`--force` does). niri should start through `niri-session`,
so `graphical-session.target` runs and systemd knows `WAYLAND_DISPLAY` and `NIRI_SOCKET`; remove a
`spawn-at-startup "mako"` line from niri's config. Not there yet: http(s) covers and notification action buttons
(only the default action, by clicking the card).

### The bar and the dock

On the island's output rusty-island also draws a top bar and a dock, in the notch's look. Either can be turned off
in the config (`[bar]` / `[dock]` `enabled = false`).

**The bar** runs across the top, 28 px tall; windows start below it. The notch hangs over its empty centre and stays
on top of it, open or not.

- Left: the output's workspaces (click one to go there) and the focused app's name.
- Right: the tray, the UE dashboard's status, 한/EN, volume, Wi-Fi, battery and the clock. An item whose source is
  missing (no battery, no fcitx5, the dashboard idle or down) is left out.
- **Volume**: click mutes or unmutes; the wheel turns it up or down by 5 %.
- **한/EN**: click switches fcitx5 between Hangul and English.
- **Tray**: rusty-island is the tray host for apps that show a tray icon. Left click activates the icon, middle click
  does its second action, right click opens its menu (left click too, for icons that are only a menu). The menu
  closes when you pick an entry, click anywhere else or right-click again. fcitx5's own icon is left out: 한/EN
  stands for it.
- **UE**: link, core ping and RSRP from the ue2-gui dashboard, shown while it collects logs. Click opens the dashboard
  in the browser.

**The dock** sits at the bottom centre; windows end above it. It shows the pinned apps in the config's order, then
the other running apps. A dot marks a running app, the focused app is highlighted, and hovering shows the app's name.
A click launches an app that is not running and brings up one that is; clicking it again cycles through its windows.

With the bar on, `[island] top` below 0 counts as 0: the notch hangs from the screen's edge over the bar.

## Build and run

```
cargo build --release
target\release\rusty-island.exe          # --demo shows a made-up notification every few seconds
```

Config (optional): `%APPDATA%\rusty-island\config.toml` on Windows, `~/.config/rusty-island/config.toml` on Linux.

```toml
language = "auto"        # "ko", "en"; RUSTY_ISLAND_LANGUAGE overrides it
[island]
top = 0                  # px from the screen's top edge at 100 % scale (0: a notch; Linux without the bar: negative sits over another bar)
font_px = 13.0
# dismiss_shown = false  # drop a notification from the system once shown (default: no)
# output = "eDP-1"       # Linux: the output the island sits on (default: the first)
# font = "Noto Sans"     # Linux: the font family, through fontconfig (default: sans-serif)
[bar]
enabled = true           # Linux: the top bar
[dock]
enabled = true           # Linux: the dock
pins = ["kitty", "firefox", "thunar"]  # the pinned apps in order, by app id
icon_px = 40             # icon size at 100 % scale
[ue]
url = "http://127.0.0.1:8790"          # the ue2-gui dashboard the bar shows ("": no UE item)
[agent]
command = "claude"       # the coding agent the control center runs (milestone 2)
```

## Layout

```
crates/core      pure logic, no I/O: island reducer, springs, i18n (en/ko), config     (tested)
crates/draw      tiny-skia + ab_glyph renderer -> premultiplied RGBA, the same on both systems
crates/platform  Island controller + backends: win/ (layered window, SMTC, notifications, desktops),
                 linux/ (layer shell: island, bar, dock, tray menu; niri IPC, notification server, MPRIS,
                 UPower, NetworkManager, PipeWire, fcitx5, tray, install/doctor)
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
