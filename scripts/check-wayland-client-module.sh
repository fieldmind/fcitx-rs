#!/usr/bin/env bash
# Real GTK Wayland key events through the fcitx-rs client modules and IPC.
# Optionally bind native IM simultaneously to check that GTK fields use only one path.
set -euo pipefail
cd "$(dirname "$0")/.."
LABWC_BIN="${LABWC_BIN:-labwc}"
WTYPE_BIN="${WTYPE_BIN:-wtype}"
command -v "$LABWC_BIN" >/dev/null || { echo "labwc missing" >&2; exit 2; }
command -v "$WTYPE_BIN" >/dev/null || { echo "wtype missing" >&2; exit 2; }
mkdir -p target/tmp
root=$(mktemp -d "$PWD/target/tmp/wayland-module.XXXXXX")
mkdir -p "$root/runtime" "$root/config" "$root/modules/4.0.0/linux/immodules"
chmod 700 "$root/runtime"
printf 'version = 1\n' >"$root/config.toml"
if [ "${FCITX_TEST_NO_CONFIG:-0}" = 1 ]; then
    rm -- "$root/config.toml"
fi
if [ "${FCITX_TEST_ENGINE_VARIANTS:-0}" = 1 ]; then
    printf "engines = ['pinyin', 'aosp-pinyin', 'wubi', 'direct']\n" >>"$root/config.toml"
fi
if [ "${FCITX_TEST_SOURCE_PUNCT:-0}" = 1 ]; then
    printf "[punctuation]\nstyle = 'ascii'\n[punctuation.by_source]\npinyin = 'chinese'\n" >>"$root/config.toml"
fi
if [ "${FCITX_TEST_CANDIDATE_NAV_VERTICAL:-0}" = 1 ]; then
    printf "[candidate_window]\npinyin = 'vertical'\n" >>"$root/config.toml"
fi
if [ "${FCITX_TEST_SHIFT_DISABLED:-0}" = 1 ]; then
    printf "[hotkeys]\ntoggle_direct = 'disabled'\n" >>"$root/config.toml"
fi
build_packages=(-p fcitx-daemon -p fcitx-gtk4)
[ "${FCITX_TEST_GTK3:-0}" != 1 ] || build_packages+=(-p fcitx-gtk3)
if [ "${FCITX_SKIP_BUILD:-0}" != 1 ]; then cargo build --offline "${build_packages[@]}"; fi
daemon_bin="${FCITX_DAEMON_BIN:-target/debug/fcitxd}"
gtk4_lib="${FCITX_GTK4_LIB:-target/debug/libfcitx_gtk4.so}"
gtk3_lib="${FCITX_GTK3_LIB:-target/debug/libfcitx_gtk3.so}"
cp "$gtk4_lib" "$root/modules/4.0.0/linux/immodules/libfcitx_gtk4.so"
cc tests/native-wayland-entry.c -o "$root/entry" $(pkg-config --cflags --libs gtk4)
if [ "${FCITX_TEST_GTK3:-0}" = 1 ]; then
    mkdir -p "$root/gtk3/3.0.0/linux/immodules"
    cp "$gtk3_lib" "$root/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so"
    "${GTK3_QUERY:-/usr/lib/x86_64-linux-gnu/libgtk-3-0t64/gtk-query-immodules-3.0}" \
        "$root/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" \
        >"$root/gtk3/immodules.cache"
    cc tests/gtk3-wayland-entry.c -o "$root/gtk3-entry" \
        $(pkg-config --cflags --libs gtk+-3.0)
    cc -std=c11 -Wall -Wextra -Werror tests/gtk3-reset.c -o "$root/gtk3-reset" \
        $(pkg-config --cflags --libs gtk+-3.0)
fi

export XDG_RUNTIME_DIR="$root/runtime"
export XDG_CONFIG_HOME="$root/config"
if [ "${FCITX_TEST_NO_CONFIG:-0}" = 1 ]; then
    unset FCITX_RS_CONFIG
else
    export FCITX_RS_CONFIG="$root/config.toml"
fi
export WLR_BACKENDS=headless
export WLR_RENDERER=pixman
export WLR_HEADLESS_OUTPUTS=1
export WLR_LIBINPUT_NO_DEVICES=1
compositor_pid=
daemon_pid=
app_pid=
wtype_pid=
cleanup() {
    [ -z "$wtype_pid" ] || kill "$wtype_pid" 2>/dev/null || true
    [ -z "$app_pid" ] || kill "$app_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || kill "$daemon_pid" 2>/dev/null || true
    [ -z "$compositor_pid" ] || kill "$compositor_pid" 2>/dev/null || true
    [ -z "$wtype_pid" ] || wait "$wtype_pid" 2>/dev/null || true
    [ -z "$app_pid" ] || wait "$app_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || wait "$daemon_pid" 2>/dev/null || true
    [ -z "$compositor_pid" ] || wait "$compositor_pid" 2>/dev/null || true
}
trap cleanup EXIT
if [ -n "${LABWC_LIBDIR:-}" ]; then
    LD_LIBRARY_PATH="$LABWC_LIBDIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
        "$LABWC_BIN" -C "$root/config" >"$root/labwc.out" 2>"$root/labwc.err" &
else
    "$LABWC_BIN" -C "$root/config" >"$root/labwc.out" 2>"$root/labwc.err" &
fi
compositor_pid=$!
for attempt in {1..40}; do
    [ -S "$root/runtime/wayland-0" ] && break
    sleep 0.1
done
[ -S "$root/runtime/wayland-0" ] || { cat "$root/labwc.err" >&2; exit 1; }
if [ -n "${FCITX_OUTPUT_SCALE:-}" ]; then
    WAYLAND_DISPLAY=wayland-0 "${WLR_RANDR_BIN:-wlr-randr}" \
        --output "${FCITX_OUTPUT_NAME:-HEADLESS-1}" --scale "$FCITX_OUTPUT_SCALE" \
        >"$root/output.out" 2>"$root/output.err" || {
            cat "$root/output.err" >&2; exit 1;
        }
    export FCITX_EXPECT_SCALE="$FCITX_OUTPUT_SCALE"
fi

start_daemon() {
    local daemon_wayland=fcitx-no-compositor
    [ "${FCITX_TEST_NATIVE_CONCURRENT:-0}" != 1 ] || daemon_wayland=wayland-0
    local daemon_env=("WAYLAND_DISPLAY=$daemon_wayland")
    [ "${FCITX_NATIVE_TRACE:-0}" != 1 ] || daemon_env+=(WAYLAND_DEBUG=1)
    if [ "${FCITX_NATIVE_TRACE:-0}" = 1 ] && [ -f "$root/daemon.err" ]; then
        cat "$root/daemon.err" >>"$root/native.trace"
    fi
    env "${daemon_env[@]}" "$daemon_bin" run \
        >"$root/daemon.out" 2>"$root/daemon.err" &
    daemon_pid=$!
    for attempt in {1..20}; do
        [ -e "$root/runtime/fcitx-rs/socket" ] && break
        sleep 0.1
    done
    [ -e "$root/runtime/fcitx-rs/socket" ] || { cat "$root/daemon.err" >&2; return 1; }
    local expected_placement='using client placement'
    [ "${FCITX_TEST_NATIVE_CONCURRENT:-0}" != 1 ] || expected_placement='bound native input-method-v2 seat'
    for attempt in {1..30}; do
        grep -q "$expected_placement" "$root/daemon.err" && break
        kill -0 "$daemon_pid" 2>/dev/null || break
        sleep 0.1
    done
    if [ "${FCITX_TEST_NATIVE_CONCURRENT:-0}" = 1 ]; then
        grep -q 'bound native input-method-v2 seat' "$root/daemon.err"
    else
        grep -q 'using client placement' "$root/daemon.err"
    fi
}
start_daemon
export WAYLAND_DISPLAY=wayland-0
if [ "${FCITX_TEST_SHIFT_DISABLED:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是，' \
        "$root/entry" >"$root/shift-disabled-gtk4.out" \
        2>"$root/shift-disabled-gtk4.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape
    sleep 0.3
    "$WTYPE_BIN" -k Shift_L -d 30 'shi,'
    wait "$app_pid" || {
        cat "$root/shift-disabled-gtk4.err" "$root/daemon.err" >&2
        exit 1
    }
    app_pid=
    cat "$root/shift-disabled-gtk4.out"
    if [ "${FCITX_TEST_GTK3:-0}" = 1 ]; then
        GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
            GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
            FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是，' \
            "$root/gtk3-entry" >"$root/shift-disabled-gtk3.out" \
            2>"$root/shift-disabled-gtk3.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -k Escape
        sleep 0.3
        "$WTYPE_BIN" -k Shift_L -d 30 'shi,'
        wait "$app_pid" || {
            cat "$root/shift-disabled-gtk3.err" "$root/daemon.err" >&2
            exit 1
        }
        app_pid=
        cat "$root/shift-disabled-gtk3.out"
    fi
    echo 'disabled Shift tap left GTK conversion source active'
    exit 0
fi
if [ "${FCITX_TEST_ENGINE_VARIANTS:-0}" = 1 ]; then
    for case in 'aosp-pinyin:shi:是' 'wubi:wq:你'; do
        IFS=: read -r engine code expected <<<"$case"
        [ "$("$daemon_bin" engine "$engine")" = "$engine" ]
        GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
            GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
            FCITX_MANUAL_TEST=1 FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
            FCITX_EXPECT_TEXT="$expected" "$root/entry" \
            >"$root/$engine-gtk4.out" 2>"$root/$engine-gtk4.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -k Escape
        sleep 0.3
        "$WTYPE_BIN" -d 30 "$code" -k space \
            >"$root/$engine-gtk4-wtype.out" 2>"$root/$engine-gtk4-wtype.err"
        wait "$app_pid" || {
            cat "$root/$engine-gtk4.err" "$root/daemon.err" \
                "$root/$engine-gtk4-wtype.err" >&2
            exit 1
        }
        app_pid=
        cat "$root/$engine-gtk4.out"
        if [ "${FCITX_TEST_GTK3:-0}" = 1 ]; then
            GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
                GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
                FCITX_MANUAL_TEST=1 FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT="$expected" "$root/gtk3-entry" \
                >"$root/$engine-gtk3.out" 2>"$root/$engine-gtk3.err" &
            app_pid=$!
            sleep 0.7
            "$WTYPE_BIN" -k Escape
            sleep 0.3
            "$WTYPE_BIN" -d 30 "$code" -k space \
                >"$root/$engine-gtk3-wtype.out" 2>"$root/$engine-gtk3-wtype.err"
            wait "$app_pid" || {
                cat "$root/$engine-gtk3.err" "$root/daemon.err" \
                    "$root/$engine-gtk3-wtype.err" >&2
                exit 1
            }
            app_pid=
            cat "$root/$engine-gtk3.out"
        fi
    done
    echo 'AOSP Pinyin and Wubi 86 committed through GTK4 and optional GTK3 modules'
    exit 0
fi
if [ "${FCITX_TEST_GTK3_RELOCATE:-0}" = 1 ]; then
    [ "${FCITX_TEST_GTK3:-0}" = 1 ] || {
        echo 'FCITX_TEST_GTK3_RELOCATE requires FCITX_TEST_GTK3=1' >&2
        exit 2
    }
    command -v grim >/dev/null || { echo 'grim is required for relocation test' >&2; exit 2; }
    [ -z "${FCITX_OUTPUT_SCALE:-}" ] ||
        [ "$FCITX_OUTPUT_SCALE" = 1 ] || [ "$FCITX_OUTPUT_SCALE" = 2 ] || {
        echo 'GTK3 relocation test supports output scales 1 and 2' >&2
        exit 2
    }
    if [ "${FCITX_TEST_GTK3_RELOCATE_MOUSE:-0}" = 1 ] &&
        [ "${FCITX_OUTPUT_SCALE:-1}" != 2 ]; then
        echo 'GTK3 relocation pointer fixture requires output scale 2' >&2
        exit 2
    fi
    relocate_expected='是，'
    [ "${FCITX_TEST_GTK3_RELOCATE_MOUSE:-0}" != 1 ] || relocate_expected='市'
    GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
        GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
        FCITX_MANUAL_TEST=1 FCITX_RELOCATE_ENTRY=1 FCITX_CHECK_POPUP=1 \
        FCITX_EXPECT_TEXT="$relocate_expected" "$root/gtk3-entry" \
        >"$root/relocate.out" 2>"$root/relocate.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape
    sleep 0.3
    if [ "${FCITX_TEST_GTK3_RELOCATE_MOUSE:-0}" = 1 ]; then
        # Keep the virtual keyboard attached while the virtual pointer clicks.
        # Dropping the only keyboard seat first makes GTK hide the popup.
        "$WTYPE_BIN" -d 30 shi -s 8000 -k Escape \
            >"$root/relocate-wtype.out" 2>"$root/relocate-wtype.err" &
        wtype_pid=$!
    else
        "$WTYPE_BIN" -d 30 shi
    fi
    sleep 0.5
    grim -t ppm "$root/relocate-before.ppm"
    grim "$root/relocate-before.png"
    sleep 1.5
    grim -t ppm "$root/relocate-after.ppm"
    grim "$root/relocate-after.png"
    grep -Fq ENTRY_RELOCATED "$root/relocate.out" || {
        cat "$root/relocate.out" >&2
        echo 'GTK3 entry relocation was not observed' >&2
        exit 1
    }
    python3 - "$root/relocate-before.ppm" "$root/relocate-after.ppm" \
        "${FCITX_OUTPUT_SCALE:-1}" <<'PY'
import sys

scale = int(sys.argv[3])
def panel_span(path):
    with open(path, 'rb') as image:
        assert image.readline() == b'P6\n'
        width, height = map(int, image.readline().split())
        assert image.readline() == b'255\n'
        pixels = image.read()
    assert (width, height) == (1280, 720), (path, width, height)
    row = 450 if scale == 1 else 550  # Through the panel below the test window.
    occupied = [x for x in range(0, width)
                if max(pixels[(row * width + x) * 3:(row * width + x) * 3 + 3]) > 30]
    if not occupied or max(occupied) - min(occupied) < 300:
        raise SystemExit(f'candidate panel is not visible in {path}')
    return min(occupied), max(occupied)

before_span, after_span = map(panel_span, sys.argv[1:3])
if after_span[1] - after_span[0] < before_span[1] - before_span[0] - 3:
    raise SystemExit(f'candidate panel is clipped after caret movement: '
                     f'{before_span} -> {after_span}')
before, after = before_span[0], after_span[0]
minimum, maximum = (130, 190) if scale == 1 else (260, 320)
if not minimum <= after - before <= maximum:
    raise SystemExit(f'GTK3 candidate panel did not follow the caret: {before} -> {after}')
print(f'GTK3 candidate panel followed the caret: {before} -> {after}')
PY
    if [ "${FCITX_TEST_GTK3_RELOCATE_MOUSE:-0}" = 1 ]; then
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
        "$root/pointer/click" 480 630 1280 720
        grim "$root/relocate-after-click.png"
    else
        "$WTYPE_BIN" -k space -k comma
    fi
    wait "$app_pid" || { cat "$root/relocate.err" "$root/daemon.err" >&2; exit 1; }
    app_pid=
    if [ -n "$wtype_pid" ]; then
        kill "$wtype_pid" 2>/dev/null || true
        wait "$wtype_pid" 2>/dev/null || true
        wtype_pid=
    fi
    cat "$root/relocate.out"
    echo "GTK3 caret relocation screenshots: $root"
    exit 0
fi
if [ "${FCITX_TEST_MOUSE_CANDIDATE:-0}" = 1 ] ||
    [ "${FCITX_TEST_MOUSE_SCROLL:-0}" = 1 ]; then
    mouse_toolkit=GTK4
    mouse_entry="$root/entry"
    mouse_default_x=420
    mouse_default_y=443
    mouse_env=(GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules"
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs)
    if [ "${FCITX_TEST_MOUSE_GTK3:-0}" = 1 ]; then
        [ "${FCITX_TEST_GTK3:-0}" = 1 ] || {
            echo 'FCITX_TEST_MOUSE_GTK3 requires FCITX_TEST_GTK3=1' >&2
            exit 2
        }
        mouse_toolkit=GTK3
        mouse_entry="$root/gtk3-entry"
        mouse_default_x=655
        mouse_default_y=443
        mouse_env=(GDK_BACKEND=wayland GTK_PATH="$root/gtk3"
            GTK_IM_MODULE=fcitx-rs GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache")
    fi
    if [ "${FCITX_OUTPUT_SCALE:-}" = 2 ]; then
        if [ "$mouse_toolkit" = GTK3 ]; then
            mouse_default_x=480
            mouse_default_y=525
        else
            mouse_default_x=190
            mouse_default_y=527
        fi
    fi
    mouse_expected='市'
    mouse_finish_key=Escape
    pointer_action=()
    if [ "${FCITX_TEST_MOUSE_SCROLL:-0}" = 1 ]; then
        mouse_expected='师'
        mouse_finish_key=space
        pointer_action=(scroll)
    fi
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
    env "${mouse_env[@]}" \
        FCITX_MANUAL_TEST=1 FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
        FCITX_EXPECT_TEXT="$mouse_expected" \
        "$mouse_entry" >"$root/mouse.out" 2>"$root/mouse.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape
    sleep 0.3
    "$WTYPE_BIN" -d 30 shi -s 6000 -k "$mouse_finish_key" \
        >"$root/mouse-wtype.out" \
        2>"$root/mouse-wtype.err" &
    wtype_pid=$!
    sleep 0.7
    if [ -n "${GRIM_BIN:-}" ]; then "$GRIM_BIN" "$root/mouse-before.png"; fi
    "$root/pointer/click" "${FCITX_MOUSE_X:-$mouse_default_x}" "${FCITX_MOUSE_Y:-$mouse_default_y}" \
        "${FCITX_MOUSE_WIDTH:-1280}" "${FCITX_MOUSE_HEIGHT:-720}" \
        "${pointer_action[@]}"
    if [ -n "${GRIM_BIN:-}" ]; then "$GRIM_BIN" -c "$root/mouse-after.png"; fi
    wait "$wtype_pid" || { cat "$root/mouse-wtype.err" >&2; exit 1; }
    wtype_pid=
    wait "$app_pid" || {
        cat "$root/mouse.err" "$root/daemon.err" >&2
        exit 1
    }
    app_pid=
    cat "$root/mouse.out"
    echo "$mouse_toolkit pointer candidate interaction passed: $root"
    exit 0
fi
if [ "${FCITX_TEST_CANDIDATE_NAV:-0}" = 1 ] ||
    [ "${FCITX_TEST_CANDIDATE_PAGE:-0}" = 1 ]; then
    nav_key=Right
    nav_expected='市'
    [ "${FCITX_TEST_CANDIDATE_NAV_VERTICAL:-0}" != 1 ] || nav_key=Down
    if [ "${FCITX_TEST_CANDIDATE_PAGE:-0}" = 1 ]; then
        nav_key=equal
        nav_expected='师'
    fi
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT="$nav_expected" \
        "$root/entry" >"$root/candidate-nav.out" 2>"$root/candidate-nav.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape
    sleep 0.3
    "$WTYPE_BIN" -d 30 shi -k "$nav_key" -k space \
        >"$root/candidate-nav-wtype.out" 2>"$root/candidate-nav-wtype.err"
    wait "$app_pid" || {
        cat "$root/candidate-nav.err" "$root/daemon.err" "$root/candidate-nav-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$root/candidate-nav.out"
    echo "GTK4 module selected the highlighted candidate with $nav_key and Space"
    if [ "${FCITX_TEST_GTK3:-0}" = 1 ]; then
        kill "$daemon_pid"
        wait "$daemon_pid" 2>/dev/null || true
        daemon_pid=
        rm -f "$root/learned.toml"
        start_daemon
        GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
            GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
            FCITX_EXPECT_TEXT="$nav_expected" FCITX_CHECK_PREEDIT=1 \
            "$root/gtk3-entry" >"$root/gtk3-candidate-nav.out" \
            2>"$root/gtk3-candidate-nav.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -k Escape
        sleep 0.3
        "$WTYPE_BIN" -d 30 shi -k "$nav_key" -k space \
            >"$root/gtk3-candidate-nav-wtype.out" \
            2>"$root/gtk3-candidate-nav-wtype.err"
        wait "$app_pid" || {
            cat "$root/gtk3-candidate-nav.err" "$root/daemon.err" \
                "$root/gtk3-candidate-nav-wtype.err" >&2
            exit 1
        }
        app_pid=
        cat "$root/gtk3-candidate-nav.out"
        echo "GTK3 module selected the highlighted candidate with $nav_key and Space"
    fi
    exit 0
fi
if [ "${FCITX_TEST_PINYIN_MIXED:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='北京大学' \
        "$root/entry" >"$root/pinyin-mixed.out" 2>"$root/pinyin-mixed.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape
    sleep 0.3
    "$WTYPE_BIN" -d 30 beijingdx -k space \
        >"$root/pinyin-mixed-wtype.out" 2>"$root/pinyin-mixed-wtype.err"
    wait "$app_pid" || {
        cat "$root/pinyin-mixed.err" "$root/daemon.err" "$root/pinyin-mixed-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$root/pinyin-mixed.out"
    echo 'GTK4 module committed a four-character mixed Pinyin phrase'
    if [ "${FCITX_TEST_GTK3:-0}" = 1 ]; then
        GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
            GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
            FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='北京大学' \
            "$root/gtk3-entry" >"$root/gtk3-pinyin-mixed.out" \
            2>"$root/gtk3-pinyin-mixed.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -k Escape
        sleep 0.3
        "$WTYPE_BIN" -d 30 beijingdx -k space \
            >"$root/gtk3-pinyin-mixed-wtype.out" \
            2>"$root/gtk3-pinyin-mixed-wtype.err"
        wait "$app_pid" || {
            cat "$root/gtk3-pinyin-mixed.err" "$root/daemon.err" \
                "$root/gtk3-pinyin-mixed-wtype.err" >&2
            exit 1
        }
        app_pid=
        cat "$root/gtk3-pinyin-mixed.out"
        echo 'GTK3 module committed a four-character mixed Pinyin phrase'
    fi
    exit 0
fi
if [ "${FCITX_TEST_PINYIN_SEPARATOR:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='西安' \
        "$root/entry" >"$root/pinyin-separator.out" 2>"$root/pinyin-separator.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape
    sleep 0.3
    "$WTYPE_BIN" -d 30 "xi'an" -k space \
        >"$root/pinyin-separator-wtype.out" 2>"$root/pinyin-separator-wtype.err"
    wait "$app_pid" || {
        cat "$root/pinyin-separator.err" "$root/daemon.err" "$root/pinyin-separator-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$root/pinyin-separator.out"
    if [ "${FCITX_TEST_GTK3:-0}" = 1 ]; then
        GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
            GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
            FCITX_EXPECT_CONTEXT=fcitx-rs FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='西安' \
            "$root/gtk3-entry" >"$root/gtk3-pinyin-separator.out" \
            2>"$root/gtk3-pinyin-separator.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -d 30 "xi'an" -k space \
            >"$root/gtk3-pinyin-separator-wtype.out" \
            2>"$root/gtk3-pinyin-separator-wtype.err"
        wait "$app_pid" || {
            cat "$root/gtk3-pinyin-separator.err" "$root/daemon.err" \
                "$root/gtk3-pinyin-separator-wtype.err" >&2
            exit 1
        }
        app_pid=
        cat "$root/gtk3-pinyin-separator.out"
    fi
    echo 'GTK modules selected the dictionary phrase for separated Pinyin'
    exit 0
fi
if [ "${FCITX_TEST_GTK3:-0}" = 1 ]; then
    GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
        GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" "$root/gtk3-reset"
fi
GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
    GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
    FCITX_MANUAL_TEST=1 FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是' \
    FCITX_RESET_MARKER="$root/gtk4-reset.ready" \
    "$root/entry" >"$root/gtk4-reset.out" 2>"$root/gtk4-reset.err" &
app_pid=$!
sleep 0.7
"$WTYPE_BIN" -k Escape
sleep 0.2
"$WTYPE_BIN" -d 30 shi
for attempt in {1..50}; do
    [ -f "$root/gtk4-reset.ready" ] && break
    kill -0 "$app_pid" 2>/dev/null || break
    sleep 0.1
done
[ -f "$root/gtk4-reset.ready" ] || { cat "$root/gtk4-reset.err" >&2; exit 1; }
"$WTYPE_BIN" -d 30 shi -k space
wait "$app_pid" || { cat "$root/gtk4-reset.err" >&2; exit 1; }
app_pid=
cat "$root/gtk4-reset.out"
if [ "${FCITX_TEST_MODULE_FOCUS:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_FOCUS_TEST=1 FCITX_EXPECT_TEXT='是，' \
        "$root/entry" >"$root/focus.out" 2>"$root/focus.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape >"$root/focus-key.out" 2>"$root/focus-key.err"
    sleep 0.3
    "$WTYPE_BIN" -d 30 'shi,' >"$root/focus-wtype.out" 2>"$root/focus-wtype.err"
    sleep 1.7
    "$WTYPE_BIN" -d 30 'shi,' >>"$root/focus-wtype.out" 2>>"$root/focus-wtype.err"
    wait "$app_pid" || { cat "$root/focus.err" "$root/daemon.err" >&2; exit 1; }
    app_pid=
    cat "$root/focus.out"
fi
GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
    GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
    FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是，abc' \
    "$root/entry" >"$root/app.out" 2>"$root/app.err" &
app_pid=$!
sleep 0.7
"$WTYPE_BIN" -k Escape >"$root/focus-key.out" 2>"$root/focus-key.err"
sleep 0.3
notice_pause=()
[ "${FCITX_TEST_SOURCE_NOTICE:-0}" != 1 ] || notice_pause=(-s 1500)
"$WTYPE_BIN" -d 30 shi -s 2200 ',' -M ctrl -k space -m ctrl \
    "${notice_pause[@]}" abc \
    >"$root/wtype.out" 2>"$root/wtype.err" &
wtype_pid=$!
if [ -n "${GRIM_BIN:-}" ]; then
    sleep 1.8
    "$GRIM_BIN" "$root/candidates.png"
    if [ "${FCITX_TEST_SOURCE_NOTICE:-0}" = 1 ]; then
        sleep 1.0
        "$GRIM_BIN" "$root/source-notice.png"
    fi
fi
wait "$wtype_pid" || { cat "$root/wtype.err" >&2; exit 1; }
wtype_pid=
wait "$app_pid" || { cat "$root/app.err" "$root/daemon.err" >&2; exit 1; }
app_pid=
kill -0 "$daemon_pid"
cat "$root/app.out"
if [ "${FCITX_TEST_IDLE_PUNCT:-0}" = 1 ]; then
    "$daemon_bin" engine pinyin >"$root/punct-engine.out"
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_EXPECT_TEXT='是，，。' "$root/entry" \
        >"$root/punct.out" 2>"$root/punct.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape >"$root/punct-focus.out" 2>"$root/punct-focus.err"
    sleep 0.3
    "$WTYPE_BIN" -d 30 'shi,,.' >"$root/punct-wtype.out" 2>"$root/punct-wtype.err"
    wait "$app_pid" || { cat "$root/punct.err" "$root/daemon.err" >&2; exit 1; }
    app_pid=
    cat "$root/punct.out"
fi
if [ "${FCITX_TEST_IDLE_COMPOSITION:-0}" = 1 ]; then
    "$daemon_bin" engine pinyin >"$root/idle-engine.out"
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_IDLE_TEST=1 FCITX_MANUAL_TEST=1 FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
        FCITX_EXPECT_TEXT='是，' "$root/entry" \
        >"$root/idle.out" 2>"$root/idle.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape >"$root/idle-focus.out" 2>"$root/idle-focus.err"
    "$WTYPE_BIN" -d 30 sh >"$root/idle-open.out" 2>"$root/idle-open.err"
    before_idle=$(find "/proc/$daemon_pid/fd" -maxdepth 1 -type l | wc -l)
    sleep 31
    after_idle=$(find "/proc/$daemon_pid/fd" -maxdepth 1 -type l | wc -l)
    [ "$after_idle" -eq "$before_idle" ] || {
        echo "daemon lost the focused client during idle ($before_idle -> $after_idle descriptors)" >&2
        exit 1
    }
    "$WTYPE_BIN" -d 30 i -s 600 ',' >"$root/idle-wtype.out" 2>"$root/idle-wtype.err"
    wait "$app_pid" || { cat "$root/idle.err" "$root/daemon.err" >&2; exit 1; }
    app_pid=
    cat "$root/idle.out"
    echo "focused composition survived 31-second idle ($before_idle -> $after_idle descriptors)"
fi
if [ "${FCITX_TEST_PASSWORD:-0}" = 1 ]; then
    kill "$daemon_pid"
    wait "$daemon_pid" 2>/dev/null || true
    daemon_pid=
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" GTK_IM_MODULE=fcitx-rs \
        FCITX_EXPECT_CONTEXT=fcitx-rs FCITX_PASSWORD_TEST=1 \
        FCITX_EXPECT_TEXT='safe9' "$root/entry" \
        >"$root/password.out" 2>"$root/password.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape >"$root/password-focus.out" 2>"$root/password-focus.err"
    sleep 0.3
    "$WTYPE_BIN" -d 30 'safe9' >"$root/password-wtype.out" 2>"$root/password-wtype.err"
    wait "$app_pid" || { cat "$root/password.err" "$root/daemon.err" >&2; exit 1; }
    app_pid=
    cat "$root/password.out"
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" GTK_IM_MODULE=fcitx-rs \
        FCITX_EXPECT_CONTEXT=fcitx-rs FCITX_EXPECT_TEXT='safe9' "$root/entry" \
        >"$root/no-daemon.out" 2>"$root/no-daemon.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape >"$root/no-daemon-focus.out" 2>"$root/no-daemon-focus.err"
    sleep 0.3
    "$WTYPE_BIN" -d 30 'safe9' >"$root/no-daemon-wtype.out" 2>"$root/no-daemon-wtype.err"
    wait "$app_pid" || { cat "$root/no-daemon.err" >&2; exit 1; }
    app_pid=
    cat "$root/no-daemon.out"
    start_daemon
fi
if [ "${FCITX_TEST_MODULE_RESTART:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_EXPECT_TEXT='是，是，' \
        "$root/entry" >"$root/restart.out" 2>"$root/restart.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape >"$root/restart-focus.out" 2>"$root/restart-focus.err"
    sleep 0.3
    restart_toggle=(-M ctrl -k space -m ctrl)
    [ "${FCITX_TEST_PASSWORD:-0}" != 1 ] || restart_toggle=()
    "$WTYPE_BIN" -d 30 "${restart_toggle[@]}" 'shi,' \
        >"$root/restart-wtype.out" 2>"$root/restart-wtype.err"
    kill "$daemon_pid"
    wait "$daemon_pid" 2>/dev/null || true
    daemon_pid=
    start_daemon
    "$WTYPE_BIN" -d 30 'shi,' >>"$root/restart-wtype.out" 2>>"$root/restart-wtype.err"
    wait "$app_pid" || { cat "$root/restart.err" "$root/daemon.err" >&2; exit 1; }
    app_pid=
    cat "$root/restart.out"
fi
if [ "${FCITX_TEST_GTK3:-0}" = 1 ]; then
    kill "$daemon_pid"
    wait "$daemon_pid" 2>/dev/null || true
    daemon_pid=
    start_daemon
    if [ "${FCITX_TEST_GTK3_FOCUS:-0}" = 1 ]; then
        GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
            GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
            FCITX_FOCUS_TEST=1 FCITX_EXPECT_TEXT='是，' \
            "$root/gtk3-entry" >"$root/gtk3-focus.out" 2>"$root/gtk3-focus.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -k Escape >"$root/gtk3-focus-key.out" 2>"$root/gtk3-focus-key.err"
        sleep 0.3
        "$WTYPE_BIN" -d 30 'shi,' >"$root/gtk3-focus-wtype.out" 2>"$root/gtk3-focus-wtype.err"
        sleep 1.7
        "$WTYPE_BIN" -d 30 'shi,' >>"$root/gtk3-focus-wtype.out" 2>>"$root/gtk3-focus-wtype.err"
        wait "$app_pid" || { cat "$root/gtk3-focus.err" "$root/daemon.err" >&2; exit 1; }
        app_pid=
        cat "$root/gtk3-focus.out"
    fi
    GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
        GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
        FCITX_EXPECT_TEXT='是，abc' FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
        "$root/gtk3-entry" >"$root/gtk3.out" 2>"$root/gtk3.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Escape >"$root/gtk3-focus.out" 2>"$root/gtk3-focus.err"
    sleep 0.3
    "$WTYPE_BIN" -d 30 shi -s 2200 ',' \
        -M ctrl -k space -m ctrl "${notice_pause[@]}" abc \
        >"$root/gtk3-wtype.out" 2>"$root/gtk3-wtype.err" &
    wtype_pid=$!
    if [ -n "${GRIM_BIN:-}" ]; then
        sleep 1.8
        "$GRIM_BIN" "$root/gtk3-candidates.png"
        if [ "${FCITX_TEST_SOURCE_NOTICE:-0}" = 1 ]; then
            sleep 1.0
            "$GRIM_BIN" "$root/gtk3-source-notice.png"
        fi
    fi
    wait "$wtype_pid" || { cat "$root/gtk3-wtype.err" >&2; exit 1; }
    wtype_pid=
    wait "$app_pid" || { cat "$root/gtk3.err" "$root/daemon.err" >&2; exit 1; }
    app_pid=
    if grep -q 'Gtk-CRITICAL' "$root/gtk3.err"; then
        cat "$root/gtk3.err" >&2
        exit 1
    fi
    cat "$root/gtk3.out"
    if [ "${FCITX_TEST_PASSWORD:-0}" = 1 ]; then
        kill "$daemon_pid"
        wait "$daemon_pid" 2>/dev/null || true
        daemon_pid=
        GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
            GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
            FCITX_PASSWORD_TEST=1 FCITX_EXPECT_TEXT='safe9' \
            "$root/gtk3-entry" >"$root/gtk3-password.out" 2>"$root/gtk3-password.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -k Escape >"$root/gtk3-password-focus.out" 2>"$root/gtk3-password-focus.err"
        sleep 0.3
        "$WTYPE_BIN" -d 30 'safe9' >"$root/gtk3-password-wtype.out" 2>"$root/gtk3-password-wtype.err"
        wait "$app_pid" || { cat "$root/gtk3-password.err" "$root/daemon.err" >&2; exit 1; }
        app_pid=
        cat "$root/gtk3-password.out"
        GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
            GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
            FCITX_EXPECT_TEXT='safe9' "$root/gtk3-entry" \
            >"$root/gtk3-no-daemon.out" 2>"$root/gtk3-no-daemon.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -k Escape >"$root/gtk3-no-daemon-focus.out" 2>"$root/gtk3-no-daemon-focus.err"
        sleep 0.3
        "$WTYPE_BIN" -d 30 'safe9' >"$root/gtk3-no-daemon-wtype.out" 2>"$root/gtk3-no-daemon-wtype.err"
        wait "$app_pid" || { cat "$root/gtk3-no-daemon.err" >&2; exit 1; }
        app_pid=
        cat "$root/gtk3-no-daemon.out"
        start_daemon
    fi
    if [ "${FCITX_TEST_GTK3_RESTART:-0}" = 1 ]; then
        GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
            GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
            FCITX_EXPECT_TEXT='是，是，' \
            "$root/gtk3-entry" >"$root/gtk3-restart.out" 2>"$root/gtk3-restart.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -k Escape >"$root/gtk3-restart-focus.out" 2>"$root/gtk3-restart-focus.err"
        sleep 0.3
        restart_toggle=(-M ctrl -k space -m ctrl)
        [ "${FCITX_TEST_PASSWORD:-0}" != 1 ] || restart_toggle=()
        "$WTYPE_BIN" -d 30 "${restart_toggle[@]}" 'shi,' \
            >"$root/gtk3-restart-wtype.out" 2>"$root/gtk3-restart-wtype.err"
        kill "$daemon_pid"
        wait "$daemon_pid" 2>/dev/null || true
        daemon_pid=
        start_daemon
        sleep 0.4
        "$WTYPE_BIN" -d 30 'shi,' >>"$root/gtk3-restart-wtype.out" 2>>"$root/gtk3-restart-wtype.err"
        wait "$app_pid" || { cat "$root/gtk3-restart.err" "$root/daemon.err" >&2; exit 1; }
        app_pid=
        cat "$root/gtk3-restart.out"
    fi
fi
if [ "${FCITX_TEST_SURROUND:-0}" = 1 ]; then
    command -v strace >/dev/null || { echo 'strace missing' >&2; exit 2; }
    kill "$daemon_pid"
    wait "$daemon_pid" 2>/dev/null || true
    daemon_pid=
    start_daemon
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" GTK_IM_MODULE=fcitx-rs \
        FCITX_EXPECT_CONTEXT=fcitx-rs FCITX_SURROUND_TEST=1 \
        FCITX_EXPECT_TEXT='α是是，β' \
        strace -f -s 1024 -e trace=sendto,sendmsg,write,writev -o "$root/gtk4-surround.strace" \
        "$root/entry" >"$root/gtk4-surround.out" 2>"$root/gtk4-surround.err" &
    app_pid=$!
    for attempt in {1..50}; do
        grep -q '^SURROUND_READY$' "$root/gtk4-surround.out" && break
        kill -0 "$app_pid" 2>/dev/null || break
        sleep 0.1
    done
    grep -q '^SURROUND_READY$' "$root/gtk4-surround.out" || {
        cat "$root/gtk4-surround.err" >&2; exit 1;
    }
    "$WTYPE_BIN" -d 30 'shi,' >"$root/gtk4-surround-wtype.out" 2>"$root/gtk4-surround-wtype.err"
    wait "$app_pid" || { cat "$root/gtk4-surround.err" "$root/daemon.err" >&2; exit 1; }
    app_pid=
    cat "$root/gtk4-surround.out"
    if [ "${FCITX_TEST_GTK3:-0}" = 1 ]; then
        kill "$daemon_pid"
        wait "$daemon_pid" 2>/dev/null || true
        daemon_pid=
        start_daemon
        GDK_BACKEND=wayland GTK_PATH="$root/gtk3" GTK_IM_MODULE=fcitx-rs \
            GTK_IM_MODULE_FILE="$root/gtk3/immodules.cache" \
            FCITX_SURROUND_TEST=1 FCITX_EXPECT_TEXT='α是是，β' \
            strace -f -s 1024 -e trace=sendto,sendmsg,write,writev -o "$root/gtk3-surround.strace" \
            "$root/gtk3-entry" >"$root/gtk3-surround.out" 2>"$root/gtk3-surround.err" &
        app_pid=$!
        for attempt in {1..50}; do
            grep -q '^SURROUND_READY$' "$root/gtk3-surround.out" && break
            kill -0 "$app_pid" 2>/dev/null || break
            sleep 0.1
        done
        grep -q '^SURROUND_READY$' "$root/gtk3-surround.out" || {
            cat "$root/gtk3-surround.err" >&2; exit 1;
        }
        "$WTYPE_BIN" -d 30 'shi,' >"$root/gtk3-surround-wtype.out" 2>"$root/gtk3-surround-wtype.err"
        wait "$app_pid" || { cat "$root/gtk3-surround.err" "$root/daemon.err" >&2; exit 1; }
        app_pid=
        cat "$root/gtk3-surround.out"
    fi
    traces=("$root/gtk4-surround.strace")
    [ "${FCITX_TEST_GTK3:-0}" != 1 ] || traces+=("$root/gtk3-surround.strace")
    python3 - "${traces[@]}" <<'PY'
import ast
import json
import re
import sys

frame = re.compile(r'sendto\(\d+, ("(?:\\.|[^"\\])*"),')
for path in sys.argv[1:]:
    found = False
    for line in open(path, encoding="utf-8"):
        match = frame.search(line)
        if not match:
            continue
        try:
            raw = ast.literal_eval(match.group(1)).encode("latin1")
            message = json.loads(raw.decode("utf-8"))
        except (SyntaxError, ValueError, UnicodeError, json.JSONDecodeError):
            continue
        if message.get("op") == "surround" and message.get("text") == "α是β" and message.get("cursor") == 5:
            found = True
            break
    if not found:
        raise SystemExit(f"missing non-ASCII surrounding text at byte cursor 5: {path}")
    print(f"verified non-ASCII surrounding text at byte cursor 5: {path}")
PY
fi
if [ "${FCITX_TEST_NATIVE_CONCURRENT:-0}" = 1 ] && [ "${FCITX_NATIVE_TRACE:-0}" = 1 ]; then
    cat "$root/daemon.err" >>"$root/native.trace"
    expected_binds=1
    [ "${FCITX_TEST_GTK3:-0}" != 1 ] || expected_binds=2
    [ "$(grep -c 'get_input_method(wl_seat@' "$root/native.trace")" -ge "$expected_binds" ] || {
        echo 'native IM trace does not cover both GTK module runs' >&2
        exit 1
    }
    if grep -Eq 'zwp_input_method_v2@[^ ]+\.activate, \(\)' "$root/native.trace"; then
        echo 'native input method activated for a GTK client-module field' >&2
        exit 1
    fi
    echo 'native IM bound but did not activate for GTK client-module fields'
fi
if [ "${FCITX_TEST_FULL_WIDTH:-0}" = 1 ]; then
    printf "version = 1\nengines = ['direct']\ntext_width = 'full'\n" >"$root/config.toml"
    "$daemon_bin" reload >/dev/null
    sleep 0.2
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_EXPECT_TEXT='ａｂｃ　１２' \
        "$root/entry" >"$root/gtk4-full-width.out" 2>"$root/gtk4-full-width.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 'abc 12' >"$root/gtk4-full-width-wtype.out" 2>"$root/gtk4-full-width-wtype.err"
    wait "$app_pid" || {
        cat "$root/gtk4-full-width.err" "$root/daemon.err" "$root/gtk4-full-width-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$root/gtk4-full-width.out"
fi
if [ "${FCITX_TEST_COMMON_PUNCT:-0}" = 1 ]; then
    if [ "${FCITX_TEST_FULL_WIDTH:-0}" = 1 ]; then
        printf 'version = 1\n' >"$root/config.toml"
        "$daemon_bin" reload >/dev/null
        sleep 0.2
    fi
    "$daemon_bin" engine pinyin >"$root/common-punct-engine.out"
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH="$root/modules" \
        GTK_IM_MODULE=fcitx-rs FCITX_EXPECT_CONTEXT=fcitx-rs \
        FCITX_EXPECT_TEXT='是？“”' \
        "$root/entry" >"$root/gtk4-common-punct.out" 2>"$root/gtk4-common-punct.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 'shi?""' >"$root/gtk4-common-punct-wtype.out" 2>"$root/gtk4-common-punct-wtype.err"
    wait "$app_pid" || {
        cat "$root/gtk4-common-punct.err" "$root/daemon.err" "$root/gtk4-common-punct-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$root/gtk4-common-punct.out"
fi
echo "Wayland client-module evidence: $root"
