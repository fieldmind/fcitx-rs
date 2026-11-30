#!/usr/bin/env bash
# Verify native input-method registration on two real compositor seats.
set -euo pipefail
cd "$(dirname "$0")/.."
sway_bin="${SWAY_BIN:-sway}"
swaymsg_bin="${SWAYMSG_BIN:-swaymsg}"
command -v "$sway_bin" >/dev/null || { echo 'sway missing' >&2; exit 2; }
command -v "$swaymsg_bin" >/dev/null || { echo 'swaymsg missing' >&2; exit 2; }
command -v jq >/dev/null || { echo 'jq missing' >&2; exit 2; }
if [ "${FCITX_TEST_OUTPUT_HOTPLUG:-0}" = 1 ]; then
    export FCITX_NATIVE_TRACE=1
fi
if [ "${FCITX_TEST_OUTPUT_VISUAL:-0}" = 1 ]; then
    [ "${FCITX_TEST_OUTPUT_HOTPLUG:-0}" = 1 ] || {
        echo 'output visual check requires output hotplug' >&2; exit 2;
    }
    [ -n "${GRIM_BIN:-}" ] && command -v "$GRIM_BIN" >/dev/null || {
        echo 'output visual check requires GRIM_BIN' >&2; exit 2;
    }
fi
cargo build --offline -p fcitx-daemon
cargo build --offline -p fcitx-wayland --example seat-type --example seat-text-client
mkdir -p target/tmp
root=$(mktemp -d "$PWD/target/tmp/native-multiseat.XXXXXX")
mkdir -p "$root/runtime"
chmod 700 "$root/runtime"
cat >"$root/sway.conf" <<'EOF'
seat seat0 fallback true
seat seat1 fallback false
xwayland disable
EOF
printf 'version = 1\n' >"$root/config.toml"
export XDG_RUNTIME_DIR="$root/runtime"
export FCITX_RS_CONFIG="$root/config.toml"
export WLR_BACKENDS=headless
export WLR_RENDERER=pixman
export WLR_HEADLESS_OUTPUTS=1
export WLR_LIBINPUT_NO_DEVICES=1
sway_pid=
daemon_pid=
app0_pid=
app1_pid=
type0_pid=
type1_pid=
cleanup() {
    for pid in "$type0_pid" "$type1_pid" "$app0_pid" "$app1_pid"; do
        [ -z "$pid" ] || kill "$pid" 2>/dev/null || true
    done
    [ -z "$daemon_pid" ] || kill "$daemon_pid" 2>/dev/null || true
    [ -z "$sway_pid" ] || kill "$sway_pid" 2>/dev/null || true
    for pid in "$type0_pid" "$type1_pid" "$app0_pid" "$app1_pid"; do
        [ -z "$pid" ] || wait "$pid" 2>/dev/null || true
    done
    [ -z "$daemon_pid" ] || wait "$daemon_pid" 2>/dev/null || true
    [ -z "$sway_pid" ] || wait "$sway_pid" 2>/dev/null || true
}
trap cleanup EXIT
if [ -n "${SWAY_LIBDIR:-}" ]; then
    export LD_LIBRARY_PATH="$SWAY_LIBDIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
"$sway_bin" -c "$root/sway.conf" >"$root/sway.out" 2>"$root/sway.err" &
sway_pid=$!
socket=
for attempt in {1..50}; do
    socket=$(find "$root/runtime" -maxdepth 1 -type s -name 'wayland-*' -print -quit)
    [ -n "$socket" ] && break
    sleep 0.1
done
[ -n "$socket" ] || { cat "$root/sway.err" >&2; exit 1; }
export WAYLAND_DISPLAY="${socket##*/}"
: >"$root/daemon.err"
if [ "${FCITX_NATIVE_TRACE:-0}" = 1 ]; then
    WAYLAND_DEBUG=client target/debug/fcitxd run >"$root/daemon.out" 2>"$root/daemon.err" &
else
    target/debug/fcitxd run >"$root/daemon.out" 2>"$root/daemon.err" &
fi
daemon_pid=$!
for attempt in {1..50}; do
    count=$(grep -c 'bound native input-method-v2 seat' "$root/daemon.err" || true)
    [ "$count" -ge 2 ] && break
    sleep 0.1
done
[ "$count" -ge 2 ] || { cat "$root/daemon.err" "$root/sway.err" >&2; exit 1; }
kill -0 "$daemon_pid"
sway_socket=$(find "$root/runtime" -maxdepth 1 -type s -name 'sway-ipc*' -print -quit)
[ -n "$sway_socket" ] || { cat "$root/sway.err" >&2; exit 1; }
if [ "${FCITX_TEST_OUTPUT_HOTPLUG:-0}" = 1 ]; then
    "$swaymsg_bin" -q -s "$sway_socket" create_output
    "$swaymsg_bin" -q -s "$sway_socket" output HEADLESS-2 scale 2
    "$swaymsg_bin" -q -s "$sway_socket" focus output HEADLESS-2
    for attempt in {1..30}; do
        target/debug/fcitxd display >"$root/display-hotplug.txt"
        grep -q '^HEADLESS-2 .* scale 2 logical ' "$root/display-hotplug.txt" && break
        sleep 0.1
    done
    awk '
        $1 == "HEADLESS-2" {
            split($2, physical, "x"); split($6, logical, "x");
            if ($3 != "scale" || $4 != 2 || $5 != "logical" ||
                physical[1] != logical[1] * 2 || physical[2] != logical[2] * 2)
                exit 1;
            found = 1;
        }
        END { if (!found) exit 1 }
    ' "$root/display-hotplug.txt" || {
        cat "$root/display-hotplug.txt" >&2
        echo 'hotplugged output lacks consistent logical geometry' >&2
        exit 1
    }
fi
if [ "${FCITX_TEST_OUTPUT_VISUAL:-0}" = 1 ]; then
    mkdir -p "$root/barrier"
    export FCITX_SEAT_BARRIER_DIR="$root/barrier"
    seat_keys='shi|,'
    seat_expected='是，'
elif [ "${FCITX_TEST_CROSS_SEAT_LEARNING:-0}" = 1 ]; then
    mkdir -p "$root/barrier"
    export FCITX_SEAT_BARRIER_DIR="$root/barrier"
    export FCITX_SEAT_CLIENT_TIMEOUT_SECS=12
    seat_expected='时'
elif [ "${FCITX_TEST_USER_WORD_LIVE:-0}" = 1 ]; then
    mkdir -p "$root/barrier"
    export FCITX_SEAT_BARRIER_DIR="$root/barrier"
    seat_keys='shi| '
    seat_expected='自造词'
elif [ "${FCITX_TEST_USER_WORD:-0}" = 1 ]; then
    [ "$(target/debug/fcitxd user-word add pinyin zz 自造词)" = changed ]
    seat_keys='zz '
    seat_expected='自造词'
else
    seat_keys="${FCITX_SEAT_KEYS:-shi,}"
    seat_expected="${FCITX_SEAT_EXPECT:-是，}"
fi
target/debug/examples/seat-text-client 0 "$seat_expected" >"$root/seat0.out" 2>"$root/seat0.err" &
app0_pid=$!
sleep 0.3
target/debug/examples/seat-text-client 1 "$seat_expected" >"$root/seat1.out" 2>"$root/seat1.err" &
app1_pid=$!
if [ "${FCITX_TEST_OUTPUT_HOTPLUG:-0}" = 1 ]; then
    for attempt in {1..30}; do
        "$swaymsg_bin" -s "$sway_socket" -t get_tree >"$root/tree.json"
        seat0_id=$(jq -r '.. | objects | select(.name? == "fcitx-rs seat 0") | .id' "$root/tree.json" | head -1)
        seat1_id=$(jq -r '.. | objects | select(.name? == "fcitx-rs seat 1") | .id' "$root/tree.json" | head -1)
        [ -n "$seat0_id" ] && [ -n "$seat1_id" ] && break
        sleep 0.1
    done
    [ -n "$seat0_id" ] && [ -n "$seat1_id" ] || {
        echo 'both seat windows must map before output placement' >&2
        exit 1
    }
    "$swaymsg_bin" -q -s "$sway_socket" "[con_id=$seat0_id] move container to output HEADLESS-1"
    "$swaymsg_bin" -q -s "$sway_socket" "[con_id=$seat1_id] move container to output HEADLESS-2"
    "$swaymsg_bin" -s "$sway_socket" -t get_tree >"$root/tree.json"
    "$swaymsg_bin" -s "$sway_socket" -t get_outputs >"$root/outputs.json"
    python3 - "$root/tree.json" "$root/outputs.json" <<'PY'
import json, sys
tree, outputs = (json.load(open(path)) for path in sys.argv[1:])
def find(node, name):
    if node.get('name') == name:
        return node
    for child in node.get('nodes', []) + node.get('floating_nodes', []):
        found = find(child, name)
        if found is not None:
            return found
    return None
for seat, output_name in enumerate(('HEADLESS-1', 'HEADLESS-2')):
    window = find(tree, f'fcitx-rs seat {seat}')
    output = next((item for item in outputs if item['name'] == output_name), None)
    assert window is not None and output is not None
    x, y = window['rect']['x'], window['rect']['y']
    rect = output['rect']
    assert rect['x'] <= x < rect['x'] + rect['width'], (seat, x, rect)
    assert rect['y'] <= y < rect['y'] + rect['height'], (seat, y, rect)
PY
fi
for attempt in {1..30}; do
    "$swaymsg_bin" -s "$sway_socket" -t get_tree >"$root/tree.json"
    seat0_rect=$(jq -r '.. | objects | select(.name? == "fcitx-rs seat 0") | .rect | "\(.x + 160) \(.y + 80)"' "$root/tree.json" | head -1)
    seat1_rect=$(jq -r '.. | objects | select(.name? == "fcitx-rs seat 1") | .rect | "\(.x + 160) \(.y + 80)"' "$root/tree.json" | head -1)
    [ -n "$seat0_rect" ] && [ -n "$seat1_rect" ] && break
    sleep 0.1
done
[ -n "$seat0_rect" ] && [ -n "$seat1_rect" ] || { cat "$root/tree.json" >&2; exit 1; }
if [ "${FCITX_TEST_CROSS_SEAT_LEARNING:-0}" = 1 ]; then
    target/debug/examples/seat-type 1 'shi| ' >"$root/type1.out" 2>"$root/type1.err" &
    type1_pid=$!
else
    target/debug/examples/seat-type 0 "$seat_keys" >"$root/type0.out" 2>"$root/type0.err" &
    type0_pid=$!
    target/debug/examples/seat-type 1 "$seat_keys" >"$root/type1.out" 2>"$root/type1.err" &
    type1_pid=$!
fi
sleep 0.4
for seat in 0 1; do
    if [ "$seat" = 0 ]; then read -r x y <<<"$seat0_rect"; else read -r x y <<<"$seat1_rect"; fi
    "$swaymsg_bin" -q -s "$sway_socket" "seat seat$seat cursor set $x $y"
    "$swaymsg_bin" -q -s "$sway_socket" "seat seat$seat cursor press button1"
    "$swaymsg_bin" -q -s "$sway_socket" "seat seat$seat cursor release button1"
done
if [ "${FCITX_TEST_OUTPUT_VISUAL:-0}" = 1 ]; then
    for attempt in {1..100}; do
        [ -e "$root/barrier/seat-0.ready" ] && [ -e "$root/barrier/seat-1.ready" ] && break
        sleep 0.05
    done
    [ -e "$root/barrier/seat-0.ready" ] && [ -e "$root/barrier/seat-1.ready" ] || {
        cat "$root/type0.err" "$root/type1.err" >&2
        echo 'both seats must show open composition before capture' >&2
        exit 1
    }
    "$GRIM_BIN" -o HEADLESS-1 "$root/seat0-candidate.png"
    "$GRIM_BIN" -o HEADLESS-2 "$root/seat1-candidate.png"
    /usr/bin/python3 - "$root/seat0-candidate.png" "$root/seat1-candidate.png" <<'PY'
import sys
from PIL import Image

for seat, (path, scale) in enumerate(zip(sys.argv[1:], (1, 2))):
    with Image.open(path) as source:
        image = source.convert('RGB')
    assert image.width > 450 * scale and image.height > 145 * scale
    selected = [image.getpixel((x, y))
                for y in range(90 * scale, 120 * scale)
                for x in range(20 * scale, 70 * scale)]
    footer = [image.getpixel((x, y))
              for y in range(125 * scale, 145 * scale)
              for x in range(350 * scale, 450 * scale)]
    blue = sum(b > 140 and b > r * 1.4 and b > g * 1.2
               for r, g, b in selected)
    light = sum(min(pixel) > 230 for pixel in footer)
    assert blue > len(selected) * .3, f'seat {seat}: selected candidate missing'
    assert light > len(footer) * .8, f'seat {seat}: panel footer missing'
PY
    touch "$root/barrier/continue"
fi
if [ "${FCITX_TEST_CROSS_SEAT_LEARNING:-0}" = 1 ]; then
    for attempt in {1..100}; do
        [ -e "$root/barrier/seat-1.ready" ] && break
        sleep 0.05
    done
    [ -e "$root/barrier/seat-1.ready" ] || {
        cat "$root/type1.err" >&2
        echo 'seat 1 did not reach the open-composition barrier' >&2
        exit 1
    }
    target/debug/examples/seat-type 0 'shi3' >"$root/type0.out" 2>"$root/type0.err" &
    type0_pid=$!
    wait "$type0_pid" || { cat "$root/type0.err" >&2; exit 1; }
    type0_pid=
    wait "$app0_pid" || { cat "$root/seat0.out" "$root/seat0.err" "$root/daemon.err" >&2; exit 1; }
    app0_pid=
    sleep 0.4
    touch "$root/barrier/continue"
fi
if [ "${FCITX_TEST_USER_WORD_LIVE:-0}" = 1 ]; then
    for attempt in {1..100}; do
        [ -e "$root/barrier/seat-0.ready" ] && [ -e "$root/barrier/seat-1.ready" ] && break
        sleep 0.05
    done
    [ -e "$root/barrier/seat-0.ready" ] && [ -e "$root/barrier/seat-1.ready" ] || {
        cat "$root/type0.err" "$root/type1.err" >&2
        echo 'both native seats did not reach the open-composition barrier' >&2
        exit 1
    }
    sleep 0.2
    [ "$(target/debug/fcitxd user-word add pinyin shijie 自造词)" = changed ]
    sleep 0.4
    touch "$root/barrier/continue"
fi
"$swaymsg_bin" -s "$sway_socket" -t get_seats >"$root/seats.json"
if [ -n "${GRIM_BIN:-}" ]; then "$GRIM_BIN" "$root/windows.png"; fi
if [ -n "$type0_pid" ]; then
    wait "$type0_pid" || { cat "$root/type0.err" >&2; exit 1; }
    type0_pid=
fi
wait "$type1_pid" || { cat "$root/type1.err" >&2; exit 1; }
type1_pid=
if [ -n "$app0_pid" ]; then
    wait "$app0_pid" || { cat "$root/seat0.out" "$root/seat0.err" "$root/daemon.err" >&2; exit 1; }
    app0_pid=
fi
wait "$app1_pid" || { cat "$root/seat1.out" "$root/seat1.err" "$root/daemon.err" >&2; exit 1; }
app1_pid=
cat "$root/seat0.out" "$root/seat1.out"
if [ "${FCITX_TEST_OUTPUT_HOTPLUG:-0}" = 1 ]; then
    "$swaymsg_bin" -q -s "$sway_socket" output HEADLESS-2 disable
    for attempt in {1..30}; do
        target/debug/fcitxd display >"$root/display-after-removal.txt"
        ! grep -q '^HEADLESS-2 ' "$root/display-after-removal.txt" && break
        sleep 0.1
    done
    if grep -q '^HEADLESS-2 ' "$root/display-after-removal.txt"; then
        cat "$root/display-after-removal.txt" >&2
        echo 'removed output remains in display snapshot' >&2
        exit 1
    fi
    grep -q '^HEADLESS-1 .* logical ' "$root/display-after-removal.txt" || {
        cat "$root/display-after-removal.txt" >&2
        echo 'remaining output disappeared from display snapshot' >&2
        exit 1
    }
    for attempt in {1..30}; do
        grep -q 'wl_output@.*release()' "$root/daemon.err" && break
        sleep 0.1
    done
fi
if [ "${FCITX_NATIVE_TRACE:-0}" = 1 ]; then
    [ "$(grep -c 'get_input_popup_surface' "$root/daemon.err" || true)" -eq 2 ] || {
        echo 'expected one candidate popup role per seat' >&2
        exit 1
    }
    for seat in 0 1; do
        grep -q "surrounding_text.*α是β$seat.*5, 5" "$root/daemon.err" || {
            echo "missing UTF-8 surrounding text on seat $seat" >&2
            exit 1
        }
    done
    [ "$(grep -c 'wl_surface@.*attach(wl_buffer@' "$root/daemon.err" || true)" -ge 2 ] || {
        echo 'candidate popup buffers were not attached' >&2
        exit 1
    }
    [ "$(grep -c 'wl_surface@.*attach(<anonymous>@0' "$root/daemon.err" || true)" -ge 2 ] || {
        echo 'candidate popup surfaces were not hidden after commit' >&2
        exit 1
    }
    if [ "${FCITX_TEST_OUTPUT_HOTPLUG:-0}" = 1 ]; then
        grep -q 'wl_output@.*scale, (2)' "$root/daemon.err" || {
            echo 'native frontend did not bind the hotplugged scale-2 output' >&2
            exit 1
        }
        grep -q 'set_buffer_scale(2)' "$root/daemon.err" || {
            echo 'candidate popup did not render at hotplugged output scale' >&2
            exit 1
        }
        grep -q 'wl_registry@.*global_remove' "$root/daemon.err" || {
            echo 'native frontend did not observe output removal' >&2
            exit 1
        }
        grep -q 'wl_output@.*release()' "$root/daemon.err" || {
            echo 'native frontend did not release the removed output' >&2
            exit 1
        }
    fi
fi
echo "native input-method-v2 typed independently on $count Sway seats: $root"
