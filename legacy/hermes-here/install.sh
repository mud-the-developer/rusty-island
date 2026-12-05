#!/usr/bin/env bash
set -euo pipefail

prefix="${PREFIX:-$HOME/.local}"
bin_dir="$prefix/bin"
repo_raw="https://raw.githubusercontent.com/mud-the-developer/hermes-here/main/bin"

mkdir -p "$bin_dir"

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL "$1" -o "$2"; }
elif command -v python3 >/dev/null 2>&1; then
  fetch() { python3 -c 'import sys,urllib.request; urllib.request.urlretrieve(sys.argv[1], sys.argv[2])' "$1" "$2"; }
else
  echo "Need curl or python3 to install." >&2
  exit 1
fi

fetch "$repo_raw/hermes-here" "$bin_dir/hermes-here"
fetch "$repo_raw/paper-hermes" "$bin_dir/paper-hermes"
chmod +x "$bin_dir/hermes-here" "$bin_dir/paper-hermes"

case ":$PATH:" in
  *:"$bin_dir":*) ;;
  *)
    echo "Installed to $bin_dir, but it is not on PATH. Add this to your shell profile:" >&2
    echo "  export PATH=\"$bin_dir:\$PATH\"" >&2
    ;;
esac

cat <<MSG
Installed:
  $bin_dir/hermes-here
  $bin_dir/paper-hermes

Try:
  cd /path/to/project
  hermes-here --version

LaTeX paper helper:
  cd ~/Documents/latex-papers/my-paper
  paper-hermes
MSG
