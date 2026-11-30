#!/usr/bin/env bash
# Isolated Xvfb application-level GTK4 typing proof. XVFB_BIN may name an
# unpacked Xvfb binary; no active desktop key events are generated.
set -euo pipefail
cd "$(dirname "$0")/.."
XVFB_BIN="${XVFB_BIN:-Xvfb}"
command -v "$XVFB_BIN" >/dev/null || {
    echo "check-gtk4-typing: Xvfb missing; set XVFB_BIN to a local binary" >&2
    exit 2
}
mkdir -p target/tmp
ROOT=$(mktemp -d "$PWD/target/tmp/gtk4-typing.XXXXXX")
mkdir -p "$ROOT/runtime" "$ROOT/4.0.0/linux/immodules"
chmod 700 "$ROOT/runtime"
cargo build --offline -p fcitx-daemon -p fcitx-gtk4
cp target/debug/libfcitx_gtk4.so "$ROOT/4.0.0/linux/immodules/"
cc tests/gtk4-typing.c -o "$ROOT/gtk4-typing" $(pkg-config --cflags --libs gtk4-x11 x11 xtst)

display_num=90
while [ -e "/tmp/.X11-unix/X$display_num" ] || [ -e "/tmp/.X$display_num-lock" ]; do
    display_num=$((display_num + 1))
done
"$XVFB_BIN" ":$display_num" -screen 0 1280x800x24 -nolisten tcp -ac \
    >"$ROOT/xvfb.out" 2>"$ROOT/xvfb.err" &
xvfb_pid=$!
daemon_pid=
cleanup() {
    [ -z "$daemon_pid" ] || kill "$daemon_pid" 2>/dev/null || true
    kill "$xvfb_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || wait "$daemon_pid" 2>/dev/null || true
    wait "$xvfb_pid" 2>/dev/null || true
}
trap cleanup EXIT
for attempt in 1 2 3 4 5 6 7 8 9 10; do
    [ -e "/tmp/.X11-unix/X$display_num" ] && break
    sleep 0.1
done
export DISPLAY=":$display_num"
export XDG_RUNTIME_DIR="$ROOT/runtime"
export WAYLAND_DISPLAY=fcitx-test-no-compositor
export GDK_BACKEND=x11
export GSK_RENDERER=cairo
export GTK_PATH="$ROOT"
export GTK_IM_MODULE=fcitx-rs
export FCITX_RS_CONFIG="$ROOT/config.toml"
printf 'version = 1\n' > "$FCITX_RS_CONFIG"
target/debug/fcitxd run >"$ROOT/daemon.out" 2>"$ROOT/daemon.err" &
daemon_pid=$!
for attempt in 1 2 3 4 5 6 7 8 9 10; do
    [ -e "$ROOT/runtime/fcitx-rs/socket" ] && break
    sleep 0.1
done
timeout 5s "$ROOT/gtk4-typing"
python3 - "$ROOT/learned.toml" <<'PY'
import pathlib
import sys
import time
import tomllib

history = pathlib.Path(sys.argv[1])
for _ in range(100):
    if history.is_file():
        entries = tomllib.loads(history.read_text())["entries"]
        if any(entry["code"] == "shi" for entry in entries):
            break
    time.sleep(0.02)
else:
    raise AssertionError("normal GTK4 field did not update learning")
assert [(entry["code"], entry["text"], entry["selections"]) for entry in entries] == [
    ("shi", "是", 1)
], entries
print("GTK4 PRIVATE field converted without updating personalized history")
PY
