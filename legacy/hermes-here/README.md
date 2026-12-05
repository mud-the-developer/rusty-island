# hermes-here

Tiny macOS launcher scripts for running [Hermes Agent](https://github.com/NousResearch/hermes-agent) from the folder you are currently looking at, with a `sandbox-exec` profile that limits project file access to that folder.

## What this installs

- `hermes-here` — launch Hermes in the current directory under a macOS sandbox.
- `paper-hermes` — convenience launcher for LaTeX paper folders containing `main.tex`; preloads the `latex-paper-workflow` skill.

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/mud-the-developer/hermes-here/main/install.sh | bash
```

Or clone manually:

```bash
git clone https://github.com/mud-the-developer/hermes-here.git
cd hermes-here
PREFIX="$HOME/.local" ./install.sh
```

Make sure `~/.local/bin` is on your PATH:

```bash
export PATH="$HOME/.local/bin:$PATH"
```

## Usage

```bash
cd /path/to/project
hermes-here
```

One-shot query:

```bash
cd /path/to/project
hermes-here chat -q "Summarize this project"
```

LaTeX helper:

```bash
cd ~/Documents/latex-papers/my-paper
paper-hermes
```

Or by paper folder name under `~/Documents/latex-papers`:

```bash
paper-hermes my-paper
```

Override the paper base directory:

```bash
PAPER_HERMES_BASE="$HOME/papers" paper-hermes my-paper
```

## Sandbox model

`hermes-here` uses Apple's legacy `sandbox-exec` on macOS:

- read/write is allowed for the directory where you launch it
- Hermes runtime exceptions are allowed so Hermes can boot:
  - `~/.hermes` config/auth/session/log/cache paths
  - Hermes source/venv paths
  - Python runtime installed by `uv`
  - macOS system libraries, certs, devices, and temp dirs
- user files outside the launched folder are not intentionally readable/writable

This is a convenience confinement wrapper, not a formally verified security boundary. For stronger isolation, use Hermes' Docker terminal backend when Docker is available.

## Requirements

- macOS
- Hermes Agent installed and on PATH, or at `~/.hermes/hermes-agent/venv/bin/hermes`
- `python3`
- `sandbox-exec` (included on current macOS versions, but deprecated by Apple)

## Zotero / LaTeX workflow note

Recommended bibliography flow:

```text
Zotero collection → Better BibTeX keep-updated export → paper-folder/refs.bib → Hermes/VimTeX/Tectonic
```

Do not have Hermes fabricate citations. Zotero owns bibliography metadata; Hermes should use existing BibTeX keys or leave `TODO: citation needed`.

## Uninstall

```bash
rm -f ~/.local/bin/hermes-here ~/.local/bin/paper-hermes
```
