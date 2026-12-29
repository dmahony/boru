#!/bin/sh
set -eu
repo=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
bin_home=${XDG_BIN_HOME:-"$HOME/.local/bin"}
data_home=${XDG_DATA_HOME:-"$HOME/.local/share"}
applications="$data_home/applications"
mkdir -p "$bin_home" "$applications"
install -m 0755 "$repo/scripts/boru-desktop" "$bin_home/boru-desktop"
install -m 0644 "$repo/desktop/boru-desktop.desktop" "$applications/boru-desktop.desktop"
printf 'Installed stable launcher: %s/boru-desktop\nDesktop entry: %s/boru-desktop.desktop\n' "$bin_home" "$applications"
printf 'Ensure %s is on PATH. Install the Tauri native package for bootstrap.\n' "$bin_home"
