#!/usr/bin/env bash
# Isolated input-method-v2 typing through headless labwc and GTK4's Wayland
# text-input client. LABWC_BIN, WTYPE_BIN, LABWC_LIBDIR support unpacked tools.
set -euo pipefail
cd "$(dirname "$0")/.."
LABWC_BIN="${LABWC_BIN:-labwc}"
WTYPE_BIN="${WTYPE_BIN:-wtype}"
command -v "$LABWC_BIN" >/dev/null || { echo "labwc missing" >&2; exit 2; }
command -v "$WTYPE_BIN" >/dev/null || { echo "wtype missing" >&2; exit 2; }
mkdir -p target/tmp
ROOT=$(mktemp -d "$PWD/target/tmp/native-wayland.XXXXXX")
mkdir -p "$ROOT/runtime" "$ROOT/config"
chmod 700 "$ROOT/runtime"
printf 'version = 1\n' >"$ROOT/config.toml"
if [ "${FCITX_TEST_ENGINE_VARIANTS:-0}" = 1 ]; then
    printf "engines = ['pinyin', 'aosp-pinyin', 'wubi', 'direct']\n" >>"$ROOT/config.toml"
fi
if [ "${FCITX_TEST_SOURCE_PUNCT:-0}" = 1 ]; then
    printf "[punctuation]\nstyle = 'ascii'\n[punctuation.by_source]\npinyin = 'chinese'\n" >>"$ROOT/config.toml"
elif [ "${FCITX_TEST_ASCII_PUNCT:-0}" = 1 ]; then
    printf "[punctuation]\nstyle = 'ascii'\n" >>"$ROOT/config.toml"
fi
if [ "${FCITX_TEST_FULL_WIDTH:-0}" = 1 ]; then
    printf "engines = ['direct']\ntext_width = 'full'\n" >>"$ROOT/config.toml"
fi
if [ "${FCITX_TEST_CANDIDATE_NAV_VERTICAL:-0}" = 1 ]; then
    printf "[candidate_window]\npinyin = 'vertical'\n" >>"$ROOT/config.toml"
fi
export FCITX_RS_CONFIG="$ROOT/config.toml"
if [ "${FCITX_SKIP_BUILD:-0}" != 1 ]; then cargo build --offline -p fcitx-daemon; fi
cc tests/native-wayland-entry.c -o "$ROOT/native-entry" $(pkg-config --cflags --libs gtk4)

export XDG_RUNTIME_DIR="$ROOT/runtime"
export XDG_CONFIG_HOME="$ROOT/config"
export WLR_BACKENDS=headless
export WLR_RENDERER=pixman
export WLR_HEADLESS_OUTPUTS=1
export WLR_LIBINPUT_NO_DEVICES=1
start_compositor() {
    if [ -n "${LABWC_LIBDIR:-}" ]; then
        LD_LIBRARY_PATH="$LABWC_LIBDIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
            "$LABWC_BIN" -C "$ROOT/config" >"$ROOT/labwc.out" 2>"$ROOT/labwc.err" &
    else
        "$LABWC_BIN" -C "$ROOT/config" >"$ROOT/labwc.out" 2>"$ROOT/labwc.err" &
    fi
    compositor_pid=$!
    for attempt in {1..40}; do
        if [ -S "$ROOT/runtime/wayland-0" ]; then
            if [ -n "${FCITX_OUTPUT_SCALE:-}${FCITX_OUTPUT_MODE:-}${FCITX_OUTPUT_TRANSFORM:-}" ]; then
                output_args=(--output "${FCITX_OUTPUT_NAME:-HEADLESS-1}")
                [ -z "${FCITX_OUTPUT_MODE:-}" ] || output_args+=(--custom-mode "$FCITX_OUTPUT_MODE")
                [ -z "${FCITX_OUTPUT_SCALE:-}" ] || output_args+=(--scale "$FCITX_OUTPUT_SCALE")
                [ -z "${FCITX_OUTPUT_TRANSFORM:-}" ] || output_args+=(--transform "$FCITX_OUTPUT_TRANSFORM")
                "${WLR_RANDR_BIN:-wlr-randr}" "${output_args[@]}" \
                    >"$ROOT/output.out" 2>"$ROOT/output.err" || {
                        cat "$ROOT/output.err" >&2
                        return 1
                    }
            fi
            return 0
        fi
        sleep 0.1
    done
    cat "$ROOT/labwc.err" >&2
    return 1
}
compositor_pid=
daemon_pid=
app_pid=
ipc_pid=
wtype_pid=
cleanup() {
    [ -z "$wtype_pid" ] || kill "$wtype_pid" 2>/dev/null || true
    [ -z "$app_pid" ] || kill "$app_pid" 2>/dev/null || true
    [ -z "$ipc_pid" ] || kill "$ipc_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || kill "$daemon_pid" 2>/dev/null || true
    [ -z "$compositor_pid" ] || kill "$compositor_pid" 2>/dev/null || true
    [ -z "$app_pid" ] || wait "$app_pid" 2>/dev/null || true
    [ -z "$ipc_pid" ] || wait "$ipc_pid" 2>/dev/null || true
    [ -z "$wtype_pid" ] || wait "$wtype_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || wait "$daemon_pid" 2>/dev/null || true
    [ -z "$compositor_pid" ] || wait "$compositor_pid" 2>/dev/null || true
}
trap cleanup EXIT
start_compositor
export WAYLAND_DISPLAY=wayland-0
if [ "${FCITX_NATIVE_TRACE:-0}" = 1 ]; then
    WAYLAND_DEBUG=1 target/debug/fcitxd run >"$ROOT/daemon.out" 2>"$ROOT/daemon.err" &
else
    target/debug/fcitxd run >"$ROOT/daemon.out" 2>"$ROOT/daemon.err" &
fi
daemon_pid=$!
for attempt in 1 2 3 4 5 6 7 8 9 10; do
    [ -e "$ROOT/runtime/fcitx-rs/socket" ] && break
    sleep 0.1
done
for attempt in {1..40}; do
    grep -q 'bound native input-method-v2 seat' "$ROOT/daemon.err" && break
    if ! kill -0 "$daemon_pid" 2>/dev/null; then
        cat "$ROOT/daemon.err" >&2
        exit 1
    fi
    sleep 0.1
done
grep -q 'bound native input-method-v2 seat' "$ROOT/daemon.err" || {
    cat "$ROOT/daemon.err" >&2
    exit 1
}

if [ "${FCITX_TEST_ENGINE_VARIANTS:-0}" = 1 ]; then
    for case in 'aosp-pinyin:shi:是' 'wubi:wq:你'; do
        IFS=: read -r engine code expected <<<"$case"
        [ "$(target/debug/fcitxd engine "$engine")" = "$engine" ]
        GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
            FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT="$expected" \
            "$ROOT/native-entry" >"$ROOT/$engine.out" 2>"$ROOT/$engine.err" &
        app_pid=$!
        sleep 0.7
        "$WTYPE_BIN" -d 30 "$code" -k space \
            >"$ROOT/$engine-wtype.out" 2>"$ROOT/$engine-wtype.err"
        wait "$app_pid" || {
            cat "$ROOT/$engine.err" "$ROOT/daemon.err" "$ROOT/$engine-wtype.err" >&2
            exit 1
        }
        app_pid=
        cat "$ROOT/$engine.out"
    done
    echo 'AOSP Pinyin and Wubi 86 committed through native input-method-v2'
    exit 0
fi

if [ "${FCITX_TEST_SHIFT_LETTER:-0}" = 1 ]; then
    # wtype's generated keymap produces lowercase x even with Shift held;
    # the assertion distinguishes a forwarded key from Pinyin's xshi phrase.
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='abcx是，' \
        "$ROOT/native-entry" >"$ROOT/shift-letter.out" 2>"$ROOT/shift-letter.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -k Shift_L -d 30 abc -k Shift_L \
        -M shift -k x -m shift -d 30 'shi,' \
        >"$ROOT/shift-letter-wtype.out" 2>"$ROOT/shift-letter-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/shift-letter.err" "$ROOT/daemon.err" \
            "$ROOT/shift-letter-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/shift-letter.out"
    echo 'native Wayland Shift taps and Shift+letter passed'
    exit 0
fi

if [ "${FCITX_TEST_MOUSE_CANDIDATE:-0}" = 1 ] ||
    [ "${FCITX_TEST_MOUSE_SCROLL:-0}" = 1 ]; then
    mouse_expected='市'
    mouse_finish_key=Escape
    pointer_action=()
    if [ "${FCITX_TEST_MOUSE_SCROLL:-0}" = 1 ]; then
        mouse_expected='师'
        mouse_finish_key=space
        pointer_action=(scroll)
    fi
    mkdir -p "$ROOT/pointer"
    wayland-scanner client-header \
        tests/protocols/wlr-virtual-pointer-unstable-v1.xml \
        "$ROOT/pointer/wlr-virtual-pointer-unstable-v1-client-protocol.h"
    wayland-scanner private-code \
        tests/protocols/wlr-virtual-pointer-unstable-v1.xml \
        "$ROOT/pointer/wlr-virtual-pointer-unstable-v1-protocol.c"
    cc -std=c11 -Wall -Wextra -Werror -I"$ROOT/pointer" \
        tests/virtual-pointer-click.c \
        "$ROOT/pointer/wlr-virtual-pointer-unstable-v1-protocol.c" \
        $(pkg-config --cflags --libs wayland-client) -o "$ROOT/pointer/click"
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_MANUAL_TEST=1 FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT="$mouse_expected" \
        "$ROOT/native-entry" >"$ROOT/mouse.out" 2>"$ROOT/mouse.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 shi -s 6000 -k "$mouse_finish_key" \
        >"$ROOT/mouse-wtype.out" 2>"$ROOT/mouse-wtype.err" &
    wtype_pid=$!
    sleep 0.7
    if [ -n "${GRIM_BIN:-}" ]; then "$GRIM_BIN" "$ROOT/mouse-before.png"; fi
    mouse_default_x=655
    mouse_default_y=443
    if [ "${FCITX_OUTPUT_SCALE:-}" = 2 ]; then
        mouse_default_x=470
        mouse_default_y=527
    fi
    "$ROOT/pointer/click" "${FCITX_MOUSE_X:-$mouse_default_x}" \
        "${FCITX_MOUSE_Y:-$mouse_default_y}" \
        "${FCITX_MOUSE_WIDTH:-1280}" "${FCITX_MOUSE_HEIGHT:-720}" \
        "${pointer_action[@]}"
    if [ -n "${GRIM_BIN:-}" ]; then "$GRIM_BIN" -c "$ROOT/mouse-after.png"; fi
    wait "$wtype_pid" || { cat "$ROOT/mouse-wtype.err" >&2; exit 1; }
    wtype_pid=
    wait "$app_pid" || {
        cat "$ROOT/mouse.err" "$ROOT/daemon.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/mouse.out"
    echo "native Wayland pointer candidate interaction passed: $ROOT"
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
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT="$nav_expected" \
        "$ROOT/native-entry" >"$ROOT/candidate-nav.out" 2>"$ROOT/candidate-nav.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 shi -k "$nav_key" -k space \
        >"$ROOT/candidate-nav-wtype.out" 2>"$ROOT/candidate-nav-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/candidate-nav.err" "$ROOT/daemon.err" "$ROOT/candidate-nav-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/candidate-nav.out"
    echo "native Wayland selected the highlighted candidate with $nav_key and Space"
    exit 0
fi

if [ "${FCITX_TEST_LIVE_APPEARANCE:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_ENTRY_BOTTOM="${FCITX_TEST_BOTTOM_CARET:-0}" \
        FCITX_MANUAL_TEST=1 FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='市' \
        "$ROOT/native-entry" >"$ROOT/live-appearance.out" 2>"$ROOT/live-appearance.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 shi -k Right >"$ROOT/live-appearance-wtype.out" 2>"$ROOT/live-appearance-wtype.err"
    if [ -n "${GRIM_BIN:-}" ]; then "$GRIM_BIN" "$ROOT/live-appearance-before.png"; fi
    cat >"$ROOT/config.toml" <<'EOF'
version = 1
[candidate_window]
pinyin = 'vertical'
[appearance]
theme = 'dark'
font_size = 20
[hotkeys]
switch_engine = 'Alt+Space'
EOF
    target/debug/fcitxd reload
    for attempt in {1..50}; do
        grep -q 'native seat .* configuration applied' "$ROOT/daemon.err" && break
        sleep 0.1
    done
    grep -q 'native seat .* configuration applied' "$ROOT/daemon.err" || {
        cat "$ROOT/daemon.err" >&2
        exit 1
    }
    if [ -n "${GRIM_BIN:-}" ]; then
        sleep 0.3
        "$GRIM_BIN" "$ROOT/live-appearance-after.png"
        /usr/bin/python3 scripts/check-panel-appearance-screenshots.py \
            "$ROOT/live-appearance-before.png" "$ROOT/live-appearance-after.png"
    fi
    if [ "${FCITX_TEST_BOTTOM_CARET:-0}" = 1 ] && [ "${FCITX_NATIVE_TRACE:-0}" = 1 ]; then
        grep -Eq 'text_input_rectangle, \([^,]+, [1-9][0-9]*,' "$ROOT/daemon.err" || {
            echo 'native compositor did not place the popup above the bottom caret' >&2
            exit 1
        }
    fi
    "$WTYPE_BIN" -k space >>"$ROOT/live-appearance-wtype.out" 2>>"$ROOT/live-appearance-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/live-appearance.err" "$ROOT/daemon.err" "$ROOT/live-appearance-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/live-appearance.out"
    echo 'native Wayland kept the highlighted candidate across appearance reload'
    exit 0
fi

if [ "${FCITX_TEST_COMMON_PUNCT:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是？“”' \
        "$ROOT/native-entry" >"$ROOT/common-punct.out" 2>"$ROOT/common-punct.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 'shi?""' >"$ROOT/common-punct-wtype.out" 2>"$ROOT/common-punct-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/common-punct.err" "$ROOT/daemon.err" "$ROOT/common-punct-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/common-punct.out"
    echo 'native Wayland seat committed common punctuation and alternating quotes'
    exit 0
fi

if [ "${FCITX_TEST_PINYIN_SEPARATOR:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='西安' \
        "$ROOT/native-entry" >"$ROOT/pinyin-separator.out" 2>"$ROOT/pinyin-separator.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 "xi'an" -k space \
        >"$ROOT/pinyin-separator-wtype.out" 2>"$ROOT/pinyin-separator-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/pinyin-separator.err" "$ROOT/daemon.err" "$ROOT/pinyin-separator-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/pinyin-separator.out"
    echo 'native Wayland seat selected the dictionary phrase for separated Pinyin'
    exit 0
fi

if [ "${FCITX_TEST_PINYIN_MIXED:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='北京大学' \
        "$ROOT/native-entry" >"$ROOT/pinyin-mixed.out" 2>"$ROOT/pinyin-mixed.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 beijingdx -k space \
        >"$ROOT/pinyin-mixed-wtype.out" 2>"$ROOT/pinyin-mixed-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/pinyin-mixed.err" "$ROOT/daemon.err" "$ROOT/pinyin-mixed-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/pinyin-mixed.out"
    echo 'native Wayland seat committed a four-character mixed Pinyin phrase'
    exit 0
fi

if [ "${FCITX_TEST_FULL_WIDTH:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_EXPECT_TEXT='ａｂｃ　１２' \
        "$ROOT/native-entry" >"$ROOT/full-width.out" 2>"$ROOT/full-width.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 'abc 12' >"$ROOT/full-width-wtype.out" 2>"$ROOT/full-width-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/full-width.err" "$ROOT/daemon.err" "$ROOT/full-width-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/full-width.out"
    echo 'native Wayland seat honored full-width text configuration'
    exit 0
fi

if [ "${FCITX_TEST_ASCII_PUNCT:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是,' \
        "$ROOT/native-entry" >"$ROOT/ascii-punct.out" 2>"$ROOT/ascii-punct.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 'shi,' >"$ROOT/ascii-punct-wtype.out" 2>"$ROOT/ascii-punct-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/ascii-punct.err" "$ROOT/daemon.err" "$ROOT/ascii-punct-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/ascii-punct.out"
    echo 'native Wayland seat honored ASCII punctuation configuration'
    exit 0
fi

if [ "${FCITX_TEST_USER_WORD:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='自造词' \
        "$ROOT/native-entry" >"$ROOT/user-word.out" 2>"$ROOT/user-word.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 shi >"$ROOT/user-word-wtype.out" 2>"$ROOT/user-word-wtype.err"
    [ "$(target/debug/fcitxd user-word add pinyin shijie 自造词)" = changed ]
    sleep 0.5
    "$WTYPE_BIN" -k space >>"$ROOT/user-word-wtype.out" 2>>"$ROOT/user-word-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/user-word.err" "$ROOT/daemon.err" "$ROOT/user-word-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$ROOT/user-word.out"
    echo 'native Wayland seat refreshed open candidates after an IPC user-word change'
    exit 0
fi

if [ "${FCITX_TEST_NATIVE_TO_IPC_LEARNING:-0}" = 1 ]; then
    python3 scripts/check-native-to-ipc-learning.py "$ROOT/ipc-ready" "$ROOT/native-selected" \
        >"$ROOT/ipc-learning.out" 2>"$ROOT/ipc-learning.err" &
    ipc_pid=$!
    for attempt in {1..100}; do
        [ -e "$ROOT/ipc-ready" ] && break
        sleep 0.05
    done
    [ -e "$ROOT/ipc-ready" ] || { cat "$ROOT/ipc-learning.err" >&2; exit 1; }
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='时' \
        "$ROOT/native-entry" >"$ROOT/native-learning.out" 2>"$ROOT/native-learning.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 shi3 >"$ROOT/native-learning-wtype.out" 2>"$ROOT/native-learning-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/native-learning.err" "$ROOT/daemon.err" "$ROOT/native-learning-wtype.err" >&2
        exit 1
    }
    app_pid=
    touch "$ROOT/native-selected"
    wait "$ipc_pid" || { cat "$ROOT/ipc-learning.err" "$ROOT/daemon.err" >&2; exit 1; }
    ipc_pid=
    cat "$ROOT/native-learning.out" "$ROOT/ipc-learning.out"
    exit 0
fi

if [ "${FCITX_TEST_FOCUS:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_FOCUS_TEST=1 FCITX_EXPECT_TEXT='是，' \
        "$ROOT/native-entry" >"$ROOT/focus.out" 2>"$ROOT/focus.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 shi >"$ROOT/focus-wtype.out" 2>"$ROOT/focus-wtype.err"
    sleep 1.7
    "$WTYPE_BIN" -d 30 'shi,' >>"$ROOT/focus-wtype.out" 2>>"$ROOT/focus-wtype.err"
    sleep 2.3
    "$WTYPE_BIN" -d 30 'shi,' >>"$ROOT/focus-wtype.out" 2>>"$ROOT/focus-wtype.err"
    wait "$app_pid" || { cat "$ROOT/focus.err" "$ROOT/daemon.err" "$ROOT/focus-wtype.err" >&2; exit 1; }
    app_pid=
    cat "$ROOT/focus.out"
    if grep -q 'native frontend lost' "$ROOT/daemon.err"; then
        cat "$ROOT/daemon.err" >&2
        exit 1
    fi
fi

if [ "${FCITX_TEST_SUSTAINED:-0}" = 1 ]; then
    sustained_expected=$(printf '是，%.0s' {1..50})
    sustained_keys=$(printf 'shi,%.0s' {1..50})
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_SUSTAINED_TEST=1 FCITX_EXPECT_TEXT="$sustained_expected" \
        "$ROOT/native-entry" >"$ROOT/sustained.out" 2>"$ROOT/sustained.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 5 "$sustained_keys" \
        >"$ROOT/sustained-wtype.out" 2>"$ROOT/sustained-wtype.err"
    wait "$app_pid" || {
        cat "$ROOT/sustained.err" "$ROOT/daemon.err" "$ROOT/sustained-wtype.err" >&2
        exit 1
    }
    app_pid=
    grep -q 'GTK4 Wayland Entry: committed' "$ROOT/sustained.out"
    if grep -q 'native frontend lost' "$ROOT/daemon.err"; then
        cat "$ROOT/daemon.err" >&2
        exit 1
    fi
    echo 'native sustained input: 50 Pinyin commits in one GTK4 Wayland Entry'
fi

if [ "${FCITX_TEST_ENGINE_CONTROL:-0}" = 1 ]; then
    [ "$(target/debug/fcitxd engine direct)" = direct ]
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_EXPECT_TEXT=abc "$ROOT/native-entry" \
        >"$ROOT/control-direct.out" 2>"$ROOT/control-direct.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 abc >"$ROOT/control-direct-wtype.out" 2>"$ROOT/control-direct-wtype.err"
    wait "$app_pid" || { cat "$ROOT/control-direct.err" "$ROOT/daemon.err" >&2; exit 1; }
    app_pid=
    [ "$(target/debug/fcitxd engine pinyin)" = pinyin ]
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_EXPECT_TEXT='是，' "$ROOT/native-entry" \
        >"$ROOT/control-pinyin.out" 2>"$ROOT/control-pinyin.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 'shi,' >"$ROOT/control-pinyin-wtype.out" 2>"$ROOT/control-pinyin-wtype.err"
    wait "$app_pid" || { cat "$ROOT/control-pinyin.err" "$ROOT/daemon.err" >&2; exit 1; }
    app_pid=
    echo 'desktop control switched native Wayland typing between direct and Pinyin'
fi

if [ "${FCITX_TEST_PHRASE_BOUNDARY:-0}" = 1 ]; then
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='你好世界' \
        "$ROOT/native-entry" >"$ROOT/phrase.out" 2>"$ROOT/phrase.err" &
    app_pid=$!
    sleep 0.7
    "$WTYPE_BIN" -d 30 nihaoshijie -k space \
        >"$ROOT/phrase-wtype.out" 2>"$ROOT/phrase-wtype.err"
    wait "$app_pid" || { cat "$ROOT/phrase.err" "$ROOT/daemon.err" "$ROOT/phrase-wtype.err" >&2; exit 1; }
    app_pid=
    cat "$ROOT/phrase.out"
    echo 'native Pinyin phrase boundary kept the next syllable inside the IM'
fi

check_typing() {
    GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
        FCITX_EXPECT_TEXT='是，abc' "$ROOT/native-entry" >"$ROOT/app.out" 2>"$ROOT/app.err" &
    app_pid=$!
    sleep 0.7
    if [ -n "${GRIM_BIN:-}" ] && [ "$1" = initial ]; then
        "$WTYPE_BIN" -d 30 shi -s 2200 ',' -M ctrl -k space -m ctrl abc \
            >"$ROOT/wtype.out" 2>"$ROOT/wtype.err" &
        wtype_pid=$!
        sleep 1.5
        if [ "${FCITX_TEST_SCALE_CHANGE:-0}" = 1 ]; then
            "${WLR_RANDR_BIN:-wlr-randr}" \
                --output "${FCITX_OUTPUT_NAME:-HEADLESS-1}" --scale 2
            sleep 0.3
        fi
        "$GRIM_BIN" "$ROOT/candidates.png"
        wait "$wtype_pid"
        wtype_pid=
    elif [ "$1" = restarted ]; then
        # The first run ends in direct mode. Restore Pinyin in the new
        # client to check that the daemon retained its engine selection.
        "$WTYPE_BIN" -d 30 -M ctrl -k space -m ctrl 'shi,' \
            -M ctrl -k space -m ctrl abc \
            >"$ROOT/wtype.out" 2>"$ROOT/wtype.err"
    else
        "$WTYPE_BIN" -d 30 'shi,' -M ctrl -k space -m ctrl abc \
            >"$ROOT/wtype.out" 2>"$ROOT/wtype.err"
    fi
    wait "$app_pid" || { cat "$ROOT/app.err" "$ROOT/daemon.err" "$ROOT/wtype.err" >&2; exit 1; }
    app_pid=
    cat "$ROOT/app.out"
}
GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
    FCITX_PASSWORD_TEST=1 FCITX_REJECT_PREEDIT=1 FCITX_EXPECT_TEXT='shi,.' \
    "$ROOT/native-entry" >"$ROOT/password.out" 2>"$ROOT/password.err" &
app_pid=$!
sleep 0.7
"$WTYPE_BIN" -d 30 'shi,.' >"$ROOT/password-wtype.out" 2>"$ROOT/password-wtype.err"
wait "$app_pid" || { cat "$ROOT/password.err" "$ROOT/daemon.err" "$ROOT/password-wtype.err" >&2; exit 1; }
app_pid=
cat "$ROOT/password.out"
password_switch_trace_start=$(wc -l <"$ROOT/daemon.err")
GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
    FCITX_PASSWORD_SWITCH_MARKER="$ROOT/password-switch.ready" FCITX_EXPECT_TEXT=',' \
    "$ROOT/native-entry" >"$ROOT/password-switch.out" 2>"$ROOT/password-switch.err" &
app_pid=$!
sleep 0.7
"$WTYPE_BIN" -d 30 shi >"$ROOT/password-switch-wtype.out" 2>"$ROOT/password-switch-wtype.err"
for attempt in {1..30}; do
    [ -f "$ROOT/password-switch.ready" ] && break
    sleep 0.05
done
[ -f "$ROOT/password-switch.ready" ] || {
    cat "$ROOT/password-switch.err" "$ROOT/daemon.err" >&2
    exit 1
}
sleep 0.2
"$WTYPE_BIN" -d 30 ',' >>"$ROOT/password-switch-wtype.out" 2>>"$ROOT/password-switch-wtype.err"
wait "$app_pid" || { cat "$ROOT/password-switch.err" "$ROOT/daemon.err" "$ROOT/password-switch-wtype.err" >&2; exit 1; }
app_pid=
cat "$ROOT/password-switch.out"
check_typing initial
if [ "${FCITX_TEST_ENGINE_CONTROL:-0}" = 1 ]; then
    [ "$(target/debug/fcitxd engine)" = direct ] || {
        echo 'native Ctrl+Space did not update desktop engine status' >&2
        exit 1
    }
    echo 'native Wayland Ctrl+Space updated desktop engine status'
fi
if [ "${FCITX_TEST_RESTART:-0}" = 1 ]; then
    kill "$compositor_pid"
    wait "$compositor_pid" 2>/dev/null || true
    compositor_pid=
    for attempt in {1..40}; do
        [ ! -S "$ROOT/runtime/wayland-0" ] && break
        sleep 0.1
    done
    for attempt in {1..50}; do
        grep -q 'native frontend lost' "$ROOT/daemon.err" && break
        sleep 0.1
    done
    grep -q 'native frontend lost' "$ROOT/daemon.err"
    kill -0 "$daemon_pid"
    start_compositor
    for attempt in {1..50}; do
        grep -q 'native input-method-v2 seat reconnected' "$ROOT/daemon.err" && break
        sleep 0.1
    done
    grep -q 'native input-method-v2 seat reconnected' "$ROOT/daemon.err"
    kill -0 "$daemon_pid"
    check_typing restarted
    echo 'native compositor restart: daemon reconnected and typing recovered'
fi
if [ "${FCITX_TEST_LEARNING:-0}" = 1 ]; then
    [ "$(target/debug/fcitxd engine pinyin)" = pinyin ]
    native_learn_case() {
        local label="$1"
        local selection="$2"
        GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_PATH= GTK_IM_MODULE=wayland \
            FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='时' \
            "$ROOT/native-entry" >"$ROOT/learn-$label.out" 2>"$ROOT/learn-$label.err" &
        app_pid=$!
        sleep 0.7
        if [ "$selection" = third ]; then
            "$WTYPE_BIN" -d 30 shi3 >"$ROOT/learn-$label-wtype.out" 2>"$ROOT/learn-$label-wtype.err"
        else
            "$WTYPE_BIN" -d 30 shi -k space >"$ROOT/learn-$label-wtype.out" 2>"$ROOT/learn-$label-wtype.err"
        fi
        wait "$app_pid" || {
            cat "$ROOT/learn-$label.err" "$ROOT/daemon.err" >&2
            exit 1
        }
        app_pid=
        cat "$ROOT/learn-$label.out"
    }
    native_learn_case selected third
    native_learn_case promoted first
    kill "$daemon_pid"
    wait "$daemon_pid"
    daemon_pid=
    grep -q 'text = "时"' "$ROOT/learned.toml"
    for attempt in {1..30}; do
        [ ! -e "$ROOT/runtime/fcitx-rs/socket" ] && break
        sleep 0.1
    done
    [ ! -e "$ROOT/runtime/fcitx-rs/socket" ]
    log_start=$(( $(wc -l <"$ROOT/daemon.err") + 1 ))
    target/debug/fcitxd run >>"$ROOT/daemon.out" 2>>"$ROOT/daemon.err" &
    daemon_pid=$!
    for attempt in {1..50}; do
        tail -n +"$log_start" "$ROOT/daemon.err" | grep -q 'bound native input-method-v2 seat' && break
        sleep 0.1
    done
    tail -n +"$log_start" "$ROOT/daemon.err" | grep -q 'bound native input-method-v2 seat'
    native_learn_case persisted first
    echo 'native selected-candidate learning survived daemon restart'
fi
[ -z "${GRIM_BIN:-}" ] || echo "native popup screenshot: $ROOT/candidates.png"
if [ "${FCITX_NATIVE_TRACE:-0}" = 1 ]; then
    grep -q 'get_input_popup_surface' "$ROOT/daemon.err"
    grep -q 'text_input_rectangle' "$ROOT/daemon.err"
    grep -q 'commit_string' "$ROOT/daemon.err"
    grep -q 'damage_buffer' "$ROOT/daemon.err"
    python3 - "$ROOT/daemon.err" "$password_switch_trace_start" <<'PY'
import re
import sys

phase = 0  # ordinary preedit, switched password, next field
for line in open(sys.argv[1], encoding="utf-8").readlines()[int(sys.argv[2]):]:
    if "zwp_input_method_v2@" not in line:
        continue
    if "content_type, (0, 0)" in line and phase in (0, 2):
        phase += 1
    elif "content_type, (192, 8)" in line and phase == 1:
        phase = 2
    elif phase == 2 and ("commit_string(" in line or
                         re.search(r'set_preedit_string\(Some\(".+"\)', line)):
        raise SystemExit("native v2 sent composition into a switched password field")
if phase != 3:
    raise SystemExit("native v2 password transition was missing from protocol trace")
PY
    if [ "${FCITX_OUTPUT_SCALE:-}" = 2 ] || [ "${FCITX_TEST_SCALE_CHANGE:-0}" = 1 ]; then
        grep -q 'wl_output@.*scale, (2)' "$ROOT/daemon.err"
        grep -q 'set_buffer_scale(2)' "$ROOT/daemon.err"
        grep -q 'create_buffer(.*640, 308,' "$ROOT/daemon.err"
    fi
    echo "native protocol trace: $ROOT/daemon.err"
fi
