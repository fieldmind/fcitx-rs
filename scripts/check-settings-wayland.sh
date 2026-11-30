#!/usr/bin/env bash
# Prove that the Rust settings window maps and saves through a native Wayland UI.
set -euo pipefail
cd "$(dirname "$0")/.."
labwc_bin=${LABWC_BIN:-labwc}
grim_bin=${GRIM_BIN:-grim}
command -v "$labwc_bin" >/dev/null || { echo 'labwc missing' >&2; exit 2; }
command -v "$grim_bin" >/dev/null || { echo 'grim missing' >&2; exit 2; }
if [ "${FCITX_SKIP_BUILD:-0}" != 1 ]; then
    build_args=(-p fcitx-settings)
    if [ "${FCITX_SETTINGS_ADD_WORD:-0}" = 1 ] ||
        [ "${FCITX_SETTINGS_CLEAR_LEARNING:-0}" = 1 ]; then
        build_args+=(-p fcitx-daemon)
    fi
    cargo build --offline "${build_args[@]}"
fi
mkdir -p target/tmp
root=$(mktemp -d "$PWD/target/tmp/settings-wayland.XXXXXX")
mkdir -p "$root/runtime" "$root/config"
chmod 700 "$root/runtime"
printf 'version = 1\n' >"$root/config.toml"
export XDG_RUNTIME_DIR="$root/runtime"
export XDG_CONFIG_HOME="$root/config"
export FCITX_RS_CONFIG="$root/config.toml"
export WAYLAND_DISPLAY=wayland-0
export WLR_BACKENDS=headless
export WLR_RENDERER=pixman
export WLR_HEADLESS_OUTPUTS=1
export WLR_LIBINPUT_NO_DEVICES=1
unset DISPLAY
compositor_pid=
settings_pid=
daemon_pid=
cleanup() {
    [ -z "$settings_pid" ] || kill "$settings_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || kill "$daemon_pid" 2>/dev/null || true
    [ -z "$compositor_pid" ] || kill "$compositor_pid" 2>/dev/null || true
    [ -z "$settings_pid" ] || wait "$settings_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || wait "$daemon_pid" 2>/dev/null || true
    [ -z "$compositor_pid" ] || wait "$compositor_pid" 2>/dev/null || true
}
trap cleanup EXIT
if [ -n "${LABWC_LIBDIR:-}" ]; then
    LD_LIBRARY_PATH="$LABWC_LIBDIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
        "$labwc_bin" -C "$root/config" >"$root/labwc.out" 2>"$root/labwc.err" &
else
    "$labwc_bin" -C "$root/config" >"$root/labwc.out" 2>"$root/labwc.err" &
fi
compositor_pid=$!
for _ in {1..50}; do
    [ -S "$root/runtime/wayland-0" ] && break
    sleep 0.1
done
[ -S "$root/runtime/wayland-0" ] || { cat "$root/labwc.err" >&2; exit 1; }
if [ "${FCITX_SETTINGS_ADD_WORD:-0}" = 1 ] ||
    [ "${FCITX_SETTINGS_CLEAR_LEARNING:-0}" = 1 ]; then
    WAYLAND_DISPLAY=fcitx-no-compositor target/debug/fcitxd run \
        >"$root/daemon.out" 2>"$root/daemon.err" &
    daemon_pid=$!
    for _ in {1..50}; do
        [ -f "$root/runtime/fcitx-rs/socket" ] && break
        kill -0 "$daemon_pid" 2>/dev/null || { cat "$root/daemon.err" >&2; exit 1; }
        sleep 0.1
    done
    [ -f "$root/runtime/fcitx-rs/socket" ] || { cat "$root/daemon.err" >&2; exit 1; }
fi
if [ "${FCITX_SETTINGS_CLEAR_LEARNING:-0}" = 1 ]; then
    [ "$(target/debug/fcitxd user-word add pinyin "xi'an" 新案)" = changed ]
    /usr/bin/python3 - "$root/runtime/fcitx-rs/socket" <<'PY'
import json, socket, sys

with socket.socket(socket.AF_UNIX) as connection:
    connection.connect(open(sys.argv[1]).read().strip())
    reader = connection.makefile('r', encoding='utf-8')
    assert json.loads(reader.readline())['version'] == 11
    def request(frame):
        connection.sendall((json.dumps(frame) + '\n').encode())
        replies = []
        while True:
            reply = json.loads(reader.readline())
            if reply['effect'] == 'done':
                return replies
            replies.append(reply)
    request({'op': 'focus'})
    for key in 'shi3':
        replies = request({'op': 'key', 'keysym': ord(key),
                           'modifiers': 0, 'utf8': key})
    assert any(reply.get('effect') == 'commit' and reply.get('text') == '时'
               for reply in replies), replies
PY
fi
settings_args=()
if [ "${FCITX_SETTINGS_PAGE:-}" = user-words ] ||
    [ "${FCITX_SETTINGS_ADD_WORD:-0}" = 1 ] ||
    [ "${FCITX_SETTINGS_CLEAR_LEARNING:-0}" = 1 ]; then
    settings_args=(--user-words)
fi
if [ "${FCITX_SETTINGS_NO_SYSTEM_FONTS:-0}" = 1 ]; then
    # fontdb falls back to system directories if Fontconfig has no <dir>.
    # An explicit empty directory keeps its Fontconfig load successful.
    mkdir -p "$root/empty-font-dir"
    cat >"$root/empty-fontconfig.xml" <<EOF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig><dir>$root/empty-font-dir</dir></fontconfig>
EOF
    command -v fc-list >/dev/null || { echo 'fc-list is required for font isolation' >&2; exit 2; }
    [ -z "$(FONTCONFIG_FILE="$root/empty-fontconfig.xml" fc-list)" ] || {
        echo 'Fontconfig isolation still exposes installed fonts' >&2
        exit 1
    }
    FONTCONFIG_FILE="$root/empty-fontconfig.xml" WAYLAND_DEBUG=1 \
        target/debug/fcitx-settings "${settings_args[@]}" >"$root/settings.out" 2>"$root/settings.err" &
else
    WAYLAND_DEBUG=1 target/debug/fcitx-settings "${settings_args[@]}" >"$root/settings.out" 2>"$root/settings.err" &
fi
settings_pid=$!
for _ in {1..50}; do
    if grep -q 'xdg_toplevel#.*set_title("fcitx-rs Settings")' "$root/settings.err"; then
        break
    fi
    kill -0 "$settings_pid" 2>/dev/null || { cat "$root/settings.err" >&2; exit 1; }
    sleep 0.1
done
grep -q 'xdg_toplevel#.*set_title("fcitx-rs Settings")' "$root/settings.err" || {
    cat "$root/settings.err" >&2
    exit 1
}
grep -q 'xdg_toplevel#.*set_app_id("org.fcitx.FcitxSettings")' "$root/settings.err" || {
    echo 'Wayland settings window has no matching desktop app ID' >&2
    exit 1
}
sleep 4.0
if [ "${FCITX_SETTINGS_SHORTCUT:-0}" = 1 ]; then
    command -v wtype >/dev/null || { echo 'wtype is required for Settings shortcut' >&2; exit 2; }
    # Let labwc focus the new virtual keyboard before it sends the key press.
    wtype -M ctrl -s 100 s -m ctrl
    saved=0
    for _ in {1..30}; do
        if grep -Fq '[hotkeys]' "$root/config.toml"; then
            saved=1
            break
        fi
        sleep 0.1
    done
    [ "$saved" = 1 ] || {
        cat "$root/config.toml" >&2
        echo 'Settings Ctrl+S did not save' >&2
        exit 1
    }
    echo 'Settings Ctrl+S saved through its Wayland UI'
fi
if [ "${FCITX_SETTINGS_SCROLL:-0}" = 1 ] ||
    [ "${FCITX_SETTINGS_TOGGLE:-0}" = 1 ] ||
    [ "${FCITX_SETTINGS_PAGE:-}" = shortcuts ] ||
    [ "${FCITX_SETTINGS_PAGE:-}" = appearance ] ||
    [ "${FCITX_SETTINGS_ADD_WORD:-0}" = 1 ] ||
    [ "${FCITX_SETTINGS_CLEAR_LEARNING:-0}" = 1 ]; then
    mkdir -p "$root/pointer"
    wayland-scanner client-header \
        tests/protocols/wlr-virtual-pointer-unstable-v1.xml \
        "$root/pointer/wlr-virtual-pointer-unstable-v1-client-protocol.h"
    wayland-scanner private-code \
        tests/protocols/wlr-virtual-pointer-unstable-v1.xml \
        "$root/pointer/wlr-virtual-pointer-unstable-v1-protocol.c"
    cc -std=c11 -Wall -Wextra -Werror -I"$root/pointer" \
        tests/virtual-pointer-click.c \
        "$root/pointer/wlr-virtual-pointer-unstable-v1-protocol.c" \
        $(pkg-config --cflags --libs wayland-client) -o "$root/pointer/click"
    if [ "${FCITX_SETTINGS_SCROLL:-0}" = 1 ]; then
        for _ in 1 2 3 4 5 6; do
            "$root/pointer/click" 800 550 1280 720 scroll
        done
        sleep 0.4
    fi
    if [ "${FCITX_SETTINGS_PAGE:-}" = shortcuts ] ||
        [ "${FCITX_SETTINGS_TOGGLE:-0}" = 1 ]; then
        "$root/pointer/click" 536 82 1280 720 single
        sleep 0.4
    fi
    if [ "${FCITX_SETTINGS_PAGE:-}" = appearance ]; then
        "$root/pointer/click" 435 82 1280 720 single
        sleep 0.4
    fi
    if [ "${FCITX_SETTINGS_TOGGLE:-0}" = 1 ]; then
        "$root/pointer/click" 322 342 1280 720 single
        sleep 0.3
        "$root/pointer/click" 322 398 1280 720 single
        sleep 0.3
        "$root/pointer/click" 320 627 1280 720 single
        saved=0
        for _ in {1..30}; do
            if grep -Fq 'toggle_direct = "disabled"' "$root/config.toml"; then
                saved=1
                break
            fi
            sleep 0.1
        done
        [ "$saved" = 1 ] || {
            cat "$root/config.toml" >&2
            echo "Settings did not save the disabled Shift tap: $root" >&2
            exit 1
        }
    fi
    if [ "${FCITX_SETTINGS_ADD_WORD:-0}" = 1 ]; then
        wtype_bin=${WTYPE_BIN:-wtype}
        command -v "$wtype_bin" >/dev/null || { echo 'wtype is required for Settings user-word entry' >&2; exit 2; }
        "$root/pointer/click" 480 207 1280 720 single
        sleep 0.3
        "$wtype_bin" -d 50 z -k BackSpace "xi'an"
        "$root/pointer/click" 700 207 1280 720 single
        sleep 0.3
        "$wtype_bin" -d 50 z -k BackSpace '新案'
        "$root/pointer/click" 960 207 1280 720 single
        found=0
        for _ in {1..50}; do
            if target/debug/fcitxd user-word list 2>/dev/null |
                grep -Fqx $'pinyin\txi\'an\t新案\t1'; then
                found=1
                break
            fi
            sleep 0.1
        done
        [ "$found" = 1 ] || {
            cat "$root/settings.err" "$root/daemon.err" >&2
            echo 'Settings did not add the apostrophe Pinyin user word' >&2
            exit 1
        }
        persisted=0
        for _ in {1..50}; do
            if [ -f "$root/learned.toml" ] &&
                grep -Fq "code = \"xi'an\"" "$root/learned.toml" &&
                grep -Fq 'text = "新案"' "$root/learned.toml"; then
                persisted=1
                break
            fi
            sleep 0.1
        done
        [ "$persisted" = 1 ] || {
            echo 'Settings word was not written to learning history' >&2
            exit 1
        }
        sleep 0.5
    fi
    if [ "${FCITX_SETTINGS_CLEAR_LEARNING:-0}" = 1 ]; then
        "$root/pointer/click" 350 470 1280 720 single
        sleep 0.4
        "$root/pointer/click" 330 470 1280 720 single
        persisted=0
        for _ in {1..50}; do
            if [ -f "$root/learned.toml" ] &&
                grep -Fq 'text = "新案"' "$root/learned.toml" &&
                ! grep -Fq 'text = "时"' "$root/learned.toml"; then
                persisted=1
                break
            fi
            sleep 0.1
        done
        [ "$persisted" = 1 ] || {
            echo 'Settings learning reset did not persist while preserving the user word' >&2
            exit 1
        }
        [ "$(target/debug/fcitxd learning clear)" = unchanged ] || {
            echo 'Settings left learned choices in memory' >&2
            exit 1
        }
        target/debug/fcitxd user-word list |
            grep -Fqx $'pinyin\txi\'an\t新案\t1'
    fi
fi
if [ -n "${LABWC_LIBDIR:-}" ]; then
    LD_LIBRARY_PATH="$LABWC_LIBDIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
        "$grim_bin" "$root/settings.png"
else
    "$grim_bin" "$root/settings.png"
fi
[ -s "$root/settings.png" ] || exit 1
if [ "${FCITX_SETTINGS_NO_SYSTEM_FONTS:-0}" = 1 ]; then
    /usr/bin/python3 - "$root/settings.png" <<'PY'
import sys

from PIL import Image

image = Image.open(sys.argv[1]).convert("RGB")
# The fixed settings heading and form labels occupy this area. Without the
# bundled font these glyphs are absent, even if the toplevel still maps.
region = image.crop((270, 100, 1020, 340))
pixels = region.load()
dark_pixels = sum(
    all(channel < 80 for channel in pixels[x, y])
    for y in range(region.height)
    for x in range(region.width)
)
if dark_pixels < 500:
    raise SystemExit(f"Settings text did not render with isolated fonts ({dark_pixels} dark pixels)")
print(f"Settings rendered text with no installed fonts ({dark_pixels} dark pixels)")
PY
fi
echo "Wayland settings window mapped; screenshot: $root/settings.png"
[ "${FCITX_SETTINGS_TOGGLE:-0}" != 1 ] || echo 'Settings saved disabled Shift tap through its Wayland UI'
[ "${FCITX_SETTINGS_ADD_WORD:-0}" != 1 ] || echo "Settings added xi'an user word through its Wayland UI"
