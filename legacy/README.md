# legacy

These projects are historical references, not build targets. The maintained code is in
`crates/` and `app/`. The old GTK3 project is linked at its last archived revision rather
than shipped here: its dependency on glib 0.18 has no compatible security fix.

| source | was | what rusty-island took from it |
|---|---|---|
| [niri-notch-rs (archived, MIT)](https://github.com/mud-the-developer/rusty-island/tree/d13c8eb862b31bee06a5af682b6b844591585082/legacy/niri-notch-rs) | GTK3 + layer-shell Dynamic Island for niri | the reducer, spring, sizes and tests (`crates/core`) |
| `niri-hermes-control-center/` | niri + wofi control center scripts | palette actions, i18n, scratch terminal, wallpaper, power menu (milestones 2–3) |
| `hermes-here/` | macOS launcher for the Hermes agent | nothing: Hermes is retired; Claude Code replaces it |

The WinRust Mac style is not here: it lives on as a patch in `integrations/winrust/`.
