# legacy

The projects rusty-island grew out of, kept as they were when they were merged (code only, without their git
history; large media left out). The workspace does not build them and they get no fixes: the living code is in
`crates/` and `app/`.

| folder | was | what rusty-island took from it |
|---|---|---|
| `niri-notch-rs/` | GTK3 + layer-shell Dynamic Island for niri | the reducer, spring, sizes and tests (`crates/core`) |
| `niri-hermes-control-center/` | niri + wofi control center scripts | palette actions, i18n, scratch terminal, wallpaper, power menu (milestones 2–3) |
| `hermes-here/` | macOS launcher for the Hermes agent | nothing: Hermes is retired; Claude Code replaces it |

The WinRust Mac style is not here: it lives on as a patch in `integrations/winrust/`.
