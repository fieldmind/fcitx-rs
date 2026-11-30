#!/usr/bin/env bash
# Exercise a Chromium-style GTK3 IM client window without a GtkWidget owner.
set -euo pipefail
cd "$(dirname "$0")/.."
xvfb=${XVFB_BIN:-Xvfb}
command -v "$xvfb" >/dev/null || { echo 'Xvfb required' >&2; exit 2; }
query=${FCITX_GTK3_QUERY:-$(command -v gtk-query-immodules-3.0 || true)}
if [ -z "$query" ]; then
    query=$(find /usr/lib -type f -name gtk-query-immodules-3.0 -print -quit 2>/dev/null)
fi
[ -x "$query" ] || { echo 'GTK3 module query tool required' >&2; exit 2; }
mkdir -p target/tmp
root=$(mktemp -d "$PWD/target/tmp/gtk3-foreign.XXXXXX")
mkdir -p "$root/runtime" "$root/3.0.0/immodules"
chmod 700 "$root/runtime"
cargo build --locked -p fcitx-daemon -p fcitx-gtk3
cp target/debug/libfcitx_gtk3.so "$root/3.0.0/immodules/"
"$query" "$root/3.0.0/immodules/libfcitx_gtk3.so" >"$root/immodules.cache"
cc tests/gtk3-foreign-window.c -o "$root/foreign-client" \
    $(pkg-config --cflags --libs gtk+-3.0 gdk-x11-3.0 x11)
display_num=90
while [ -e "/tmp/.X11-unix/X$display_num" ] || [ -e "/tmp/.X$display_num-lock" ]; do
    display_num=$((display_num + 1))
done
"$xvfb" ":$display_num" -screen 0 1280x800x24 -nolisten tcp -ac \
    >"$root/xvfb.out" 2>"$root/xvfb.err" &
xvfb_pid=$!
daemon_pid=
cleanup() {
    [ -z "$daemon_pid" ] || kill "$daemon_pid" 2>/dev/null || true
    kill "$xvfb_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || wait "$daemon_pid" 2>/dev/null || true
    wait "$xvfb_pid" 2>/dev/null || true
}
trap cleanup EXIT
for _ in {1..20}; do
    [ -S "/tmp/.X11-unix/X$display_num" ] && break
    sleep 0.1
done
test -S "/tmp/.X11-unix/X$display_num"
export DISPLAY=":$display_num" XDG_RUNTIME_DIR="$root/runtime"
export WAYLAND_DISPLAY=fcitx-no-compositor GDK_BACKEND=x11
export GTK_IM_MODULE=fcitx-rs GTK_IM_MODULE_FILE="$root/immodules.cache"
export FCITX_RS_CONFIG="$root/config.toml"
printf 'version = 1\n' >"$FCITX_RS_CONFIG"
target/debug/fcitxd run >"$root/daemon.out" 2>"$root/daemon.err" &
daemon_pid=$!
for _ in {1..30}; do
    [ -f "$root/runtime/fcitx-rs/socket" ] && break
    sleep 0.1
done
test -f "$root/runtime/fcitx-rs/socket"
timeout 10s "$root/foreign-client"
printf 'foreign GTK3 X11 client passed: %s\n' "$root"
