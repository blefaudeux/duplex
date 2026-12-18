#!/bin/bash
# Exercise the packaged extension and SIGINT handling in a separate headless Shell.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
cleanup() {
    # Give the isolated document portal time to release its FUSE mount.
    for _ in {1..50}; do
        mountpoint -q "$tmp/run/doc" || break
        sleep 0.1
    done
    rm -r --one-file-system -- "$tmp"
}
trap cleanup EXIT
export HOME="$tmp" XDG_RUNTIME_DIR="$tmp/run" XDG_DATA_HOME="$tmp/data"
export XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" XDG_STATE_HOME="$tmp/state"
export LIBGL_ALWAYS_SOFTWARE=1 GSETTINGS_BACKEND=memory
unset DISPLAY WAYLAND_DISPLAY SESSION_MANAGER DBUS_SESSION_BUS_ADDRESS
mkdir -m 700 "$XDG_RUNTIME_DIR"
# The stock date menu starts a calendar server even in a headless Shell.
# Give only this test an empty event source without changing desktop settings.
mkdir -p "$tmp/share/gnome-shell/modes"
echo '{"parentMode":"user","showCalendarEvents":false,"components":[]}' >"$tmp/share/gnome-shell/modes/duplex-test.json"
export XDG_DATA_DIRS="$tmp/share:/usr/local/share:/usr/share"
export GNOME_SHELL_SESSION_MODE=duplex-test
backend=${1:-npu}
root="$tmp/checkout with spaces"
mkdir "$root"
case "$backend" in
    npu) install -m 755 tests/panel-recorder.py "$root/duplex-npu" ;;
    cpu) install -m 755 tests/panel-recorder.py "$root/duplex" ;;
    *) exit 2 ;;
esac
bash gnome/pack.sh "$backend" "$tmp" "$root"
# Ubuntu may not ship the wallpapers referenced by GNOME's performance test.
export SHELL_BACKGROUND_IMAGE=/usr/share/pixmaps/debian-logo.png
export GDK_BACKEND=wayland GTK_A11Y=none
timeout 30 dbus-run-session --config-file="$PWD/tests/panel-bus.conf" -- \
    gnome-shell-test-tool --headless \
    --extension "$tmp/duplex@blefaudeux.github.io.shell-extension.zip" "$PWD/tests/panel.js"
files=("$tmp"/Documents/Duplex-*.md)
[[ ${#files[@]} == 2 ]]
for file in "${files[@]}"; do grep -qx finished "$file"; done

