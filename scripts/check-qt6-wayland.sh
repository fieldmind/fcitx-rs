#!/usr/bin/env bash
# Qt 6 QPA plugin: real Wayland keys, Rust daemon, Qt text field.
set -euo pipefail
cd "$(dirname "$0")/.."
root="${QT6_TEST_ROOT:-}"
plugin_dir="${FCITX_QT_PLUGIN_DIR:-$PWD/target/qt6-plugin}"
daemon_bin="${FCITX_DAEMON_BIN:-target/debug/fcitxd}"
if [ -n "${LABWC_LIBDIR:-}" ]; then
    export LD_LIBRARY_PATH="$LABWC_LIBDIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
if [ -n "$root" ]; then
    root=$(realpath "$root")
    export LD_LIBRARY_PATH="$root/usr/lib/x86_64-linux-gnu:$root/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    export PKG_CONFIG_PATH="$root/usr/lib/x86_64-linux-gnu/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
    export PKG_CONFIG_SYSROOT_DIR="$root"
    export QT_PLUGIN_PATH="$plugin_dir:$root/usr/lib/x86_64-linux-gnu/qt6/plugins"
    export QML_IMPORT_PATH="$root/usr/lib/x86_64-linux-gnu/qt6/qml"
else
    export QT_PLUGIN_PATH="$plugin_dir${QT_PLUGIN_PATH:+:$QT_PLUGIN_PATH}"
fi
labwc="${LABWC_BIN:-labwc}"
wtype="${WTYPE_BIN:-wtype}"
[ -x "$labwc" ] || command -v "$labwc" >/dev/null
[ -x "$wtype" ] || command -v "$wtype" >/dev/null
if [ -z "${FCITX_QT_PLUGIN_DIR:-}" ]; then
    QT6_ROOT="$root" scripts/build-qt6-plugin.sh
fi
[ -f "$plugin_dir/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ] || {
    echo 'Qt 6 input-context plugin missing' >&2
    exit 2
}
if [ -z "${FCITX_DAEMON_BIN:-}" ]; then
    cargo build --offline -p fcitx-daemon
fi
[ -x "$daemon_bin" ] || { echo "Qt 6 test daemon missing: $daemon_bin" >&2; exit 2; }
base=$(mktemp -d "$PWD/target/tmp/qt6-wayland.XXXXXX")
mkdir -p "$base/runtime" "$base/config"
chmod 700 "$base/runtime"
printf 'version = 1\n' >"$base/config.toml"
if [ "${FCITX_TEST_ENGINE_VARIANTS:-0}" = 1 ]; then
    printf "engines = ['pinyin', 'aosp-pinyin', 'wubi', 'direct']\n" >>"$base/config.toml"
fi
case "${FCITX_TEST_APPEARANCE:-light}" in
    light) ;;
    dark)
        printf '\n[appearance]\ntheme = "dark"\nfont_size = 22\n' >>"$base/config.toml"
        ;;
    *) echo 'FCITX_TEST_APPEARANCE must be light or dark' >&2; exit 2 ;;
esac
if [ "${FCITX_TEST_CANDIDATE_NAV_VERTICAL:-0}" = 1 ]; then
    printf "[candidate_window]\npinyin = 'vertical'\n" >>"$base/config.toml"
fi
if [ "${FCITX_TEST_SHIFT_DISABLED:-0}" = 1 ]; then
    printf "[hotkeys]\ntoggle_direct = 'disabled'\n" >>"$base/config.toml"
fi
read -ra flags <<< "$(pkg-config --cflags --libs Qt6Widgets)"
link_flags=()
[ -z "$root" ] || link_flags+=("-Wl,-rpath-link,$root/usr/lib/x86_64-linux-gnu")
c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/kwin-qt-entry.cpp \
    "${flags[@]}" "${link_flags[@]}" -o "$base/qt-entry"
c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/qt6-focus-entry.cpp \
    "${flags[@]}" "${link_flags[@]}" -o "$base/qt-focus-entry"
c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/qt6-restart-entry.cpp \
    "${flags[@]}" "${link_flags[@]}" -o "$base/qt-restart-entry"
quick=0
if pkg-config --exists Qt6Quick; then
    read -ra quick_flags <<< "$(pkg-config --cflags --libs Qt6Quick)"
    c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/qt6-quick-entry.cpp \
        "${quick_flags[@]}" "${link_flags[@]}" -o "$base/qt-quick-entry"
    c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/qt6-quick-focus.cpp \
        "${quick_flags[@]}" "${link_flags[@]}" -o "$base/qt-quick-focus"
    quick=1
fi
if [ "${FCITX_REQUIRE_QT_QUICK:-0}" = 1 ] && [ "$quick" != 1 ]; then
    echo 'Qt Quick development package is required for this gate' >&2
    exit 2
fi
export XDG_RUNTIME_DIR="$base/runtime"
export XDG_CONFIG_HOME="$base/config"
export FCITX_RS_CONFIG="$base/config.toml"
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_HEADLESS_OUTPUTS=1
export WLR_LIBINPUT_NO_DEVICES=1
export WAYLAND_DISPLAY=wayland-0
unset QT_IM_MODULES
export QT_QPA_PLATFORM=wayland QT_IM_MODULE=fcitx-rs
labwc_pid= daemon_pid= app_pid= wtype_pid=
cleanup() {
    [ -z "$wtype_pid" ] || kill "$wtype_pid" 2>/dev/null || true
    [ -z "$app_pid" ] || kill "$app_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || kill "$daemon_pid" 2>/dev/null || true
    [ -z "$labwc_pid" ] || kill "$labwc_pid" 2>/dev/null || true
    [ -z "$app_pid" ] || wait "$app_pid" 2>/dev/null || true
    [ -z "$wtype_pid" ] || wait "$wtype_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || wait "$daemon_pid" 2>/dev/null || true
    [ -z "$labwc_pid" ] || wait "$labwc_pid" 2>/dev/null || true
}
trap cleanup EXIT
"$labwc" -C "$base/config" >"$base/labwc.out" 2>"$base/labwc.err" &
labwc_pid=$!
for _ in {1..50}; do
    [ ! -S "$base/runtime/wayland-0" ] || break
    sleep 0.1
done
[ -S "$base/runtime/wayland-0" ] || { cat "$base/labwc.err" >&2; exit 1; }
if [ -n "${FCITX_OUTPUT_SCALE:-}" ]; then
    command -v wlr-randr >/dev/null || { echo 'wlr-randr is required for output scaling' >&2; exit 2; }
    wlr-randr --output "${FCITX_OUTPUT_NAME:-HEADLESS-1}" --scale "$FCITX_OUTPUT_SCALE" \
        >"$base/output-scale.out" 2>"$base/output-scale.err" || {
            cat "$base/output-scale.err" >&2
            exit 1
        }
fi
WAYLAND_DISPLAY=fcitx-no-compositor "$daemon_bin" run \
    >"$base/daemon.out" 2>"$base/daemon.err" &
daemon_pid=$!
for _ in {1..50}; do
    [ ! -f "$base/runtime/fcitx-rs/socket" ] || break
    sleep 0.1
done
[ -f "$base/runtime/fcitx-rs/socket" ] || { cat "$base/daemon.err" >&2; exit 1; }
ready=0
for _ in {1..100}; do
    if "$daemon_bin" engine --list >/dev/null 2>&1; then
        ready=1
        break
    fi
    kill -0 "$daemon_pid" 2>/dev/null || break
    sleep 0.1
done
[ "$ready" = 1 ] || { cat "$base/daemon.err" >&2; exit 1; }
if [ "${FCITX_TEST_SHIFT_DISABLED:-0}" = 1 ]; then
    FCITX_EXPECT_QT_TEXT='是，' FCITX_EXPECT_QT_POPUP=1 \
        "$base/qt-entry" >"$base/shift-disabled-widgets.out" \
        2>"$base/shift-disabled-widgets.err" &
    app_pid=$!
    sleep 0.8
    "$wtype" -k Escape
    sleep 0.3
    "$wtype" -k Shift_L -d 30 'shi,'
    wait "$app_pid" || {
        cat "$base/shift-disabled-widgets.err" "$base/daemon.err" >&2
        exit 1
    }
    app_pid=
    cat "$base/shift-disabled-widgets.out"
    if [ "$quick" = 1 ]; then
        FCITX_EXPECT_QT_TEXT='是，' FCITX_EXPECT_QT_POPUP=1 \
            QT_QUICK_BACKEND=software \
            "$base/qt-quick-entry" "$PWD/tests/qt6-quick-entry.qml" \
            >"$base/shift-disabled-quick.out" \
            2>"$base/shift-disabled-quick.err" &
        app_pid=$!
        sleep 0.8
        "$wtype" -k Escape
        sleep 0.3
        "$wtype" -k Shift_L -d 30 'shi,'
        wait "$app_pid" || {
            cat "$base/shift-disabled-quick.err" "$base/daemon.err" >&2
            exit 1
        }
        app_pid=
        cat "$base/shift-disabled-quick.out"
    fi
    echo 'disabled Shift tap left Qt conversion source active'
    exit 0
fi
if [ "${FCITX_TEST_ENGINE_VARIANTS:-0}" = 1 ]; then
    for case in 'aosp-pinyin:shi:是' 'wubi:wq:你'; do
        IFS=: read -r engine code expected <<<"$case"
        [ "$("$daemon_bin" engine "$engine")" = "$engine" ]
        FCITX_EXPECT_QT_TEXT="$expected" FCITX_EXPECT_QT_POPUP=1 \
            "$base/qt-entry" >"$base/$engine-widgets.out" \
            2>"$base/$engine-widgets.err" &
        app_pid=$!
        sleep 0.8
        "$wtype" -k Escape
        sleep 0.3
        "$wtype" -d 30 "$code" -k space \
            >"$base/$engine-widgets-wtype.out" \
            2>"$base/$engine-widgets-wtype.err"
        wait "$app_pid" || {
            cat "$base/$engine-widgets.err" "$base/daemon.err" \
                "$base/$engine-widgets-wtype.err" >&2
            exit 1
        }
        app_pid=
        cat "$base/$engine-widgets.out"
        if [ "$quick" = 1 ]; then
            FCITX_EXPECT_QT_TEXT="$expected" QT_QUICK_BACKEND=software \
                "$base/qt-quick-entry" "$PWD/tests/qt6-quick-entry.qml" \
                >"$base/$engine-quick.out" 2>"$base/$engine-quick.err" &
            app_pid=$!
            sleep 0.8
            "$wtype" -k Escape
            sleep 0.3
            "$wtype" -d 30 "$code" -k space \
                >"$base/$engine-quick-wtype.out" \
                2>"$base/$engine-quick-wtype.err"
            wait "$app_pid" || {
                cat "$base/$engine-quick.err" "$base/daemon.err" \
                    "$base/$engine-quick-wtype.err" >&2
                exit 1
            }
            app_pid=
            cat "$base/$engine-quick.out"
        fi
    done
    echo 'AOSP Pinyin and Wubi 86 committed through Qt Widgets and available Qt Quick'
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
    mkdir -p "$base/pointer"
    wayland-scanner client-header \
        tests/protocols/wlr-virtual-pointer-unstable-v1.xml \
        "$base/pointer/wlr-virtual-pointer-unstable-v1-client-protocol.h"
    wayland-scanner private-code \
        tests/protocols/wlr-virtual-pointer-unstable-v1.xml \
        "$base/pointer/wlr-virtual-pointer-unstable-v1-protocol.c"
    cc -std=c11 -Wall -Wextra -Werror -I"$base/pointer" \
        tests/virtual-pointer-click.c \
        "$base/pointer/wlr-virtual-pointer-unstable-v1-protocol.c" \
        $(pkg-config --cflags --libs wayland-client) -o "$base/pointer/click"
    mouse_entry=("$base/qt-entry")
    mouse_toolkit='Qt 6 Widgets'
    mouse_default_x=550
    mouse_default_y=434
    if [ "${FCITX_TEST_MOUSE_QUICK:-0}" = 1 ]; then
        [ "$quick" = 1 ] || { echo 'Qt Quick development package missing' >&2; exit 2; }
        mouse_entry=("$base/qt-quick-entry" "$PWD/tests/qt6-quick-entry.qml")
        mouse_toolkit='Qt 6 Quick'
        mouse_default_x=580
        mouse_default_y=438
        export QT_QUICK_BACKEND=software
    fi
    if [ "${FCITX_OUTPUT_SCALE:-}" = 2 ]; then
        mouse_default_x=455
        mouse_default_y=506
    fi
    FCITX_EXPECT_QT_TEXT="$mouse_expected" FCITX_EXPECT_QT_POPUP=1 \
        FCITX_MANUAL_TEST=1 "${mouse_entry[@]}" \
        >"$base/mouse.out" 2>"$base/mouse.err" &
    app_pid=$!
    sleep 0.8
    "$wtype" -k Escape
    sleep 0.3
    "$wtype" -d 30 shi -s 6000 -k "$mouse_finish_key" \
        >"$base/mouse-wtype.out" 2>"$base/mouse-wtype.err" &
    wtype_pid=$!
    sleep 0.7
    if [ -n "${GRIM_BIN:-}" ]; then "$GRIM_BIN" "$base/mouse-before.png"; fi
    "$base/pointer/click" "${FCITX_MOUSE_X:-$mouse_default_x}" \
        "${FCITX_MOUSE_Y:-$mouse_default_y}" \
        "${FCITX_MOUSE_WIDTH:-1280}" "${FCITX_MOUSE_HEIGHT:-720}" \
        "${pointer_action[@]}"
    if [ -n "${GRIM_BIN:-}" ]; then "$GRIM_BIN" -c "$base/mouse-after.png"; fi
    wait "$wtype_pid" || { cat "$base/mouse-wtype.err" >&2; exit 1; }
    wtype_pid=
    wait "$app_pid" || {
        cat "$base/mouse.err" "$base/daemon.err" >&2
        exit 1
    }
    app_pid=
    cat "$base/mouse.out"
    echo "$mouse_toolkit pointer candidate interaction passed: $base"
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
    FCITX_EXPECT_QT_TEXT="$nav_expected" "$base/qt-entry" \
        >"$base/candidate-nav.out" 2>"$base/candidate-nav.err" &
    app_pid=$!
    sleep 0.8
    "$wtype" -k Escape
    sleep 0.3
    "$wtype" -d 30 shi -k "$nav_key" -k space \
        >"$base/candidate-nav-wtype.out" 2>"$base/candidate-nav-wtype.err"
    wait "$app_pid" || {
        cat "$base/candidate-nav.err" "$base/daemon.err" \
            "$base/candidate-nav-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$base/candidate-nav.out"
    if [ "$quick" = 1 ]; then
        kill "$daemon_pid"
        wait "$daemon_pid" 2>/dev/null || true
        daemon_pid=
        rm -f "$base/learned.toml"
        WAYLAND_DISPLAY=fcitx-no-compositor "$daemon_bin" run \
            >"$base/daemon-quick.out" 2>"$base/daemon-quick.err" &
        daemon_pid=$!
        for _ in {1..50}; do
            [ ! -f "$base/runtime/fcitx-rs/socket" ] || break
            sleep 0.1
        done
        [ -f "$base/runtime/fcitx-rs/socket" ] || {
            cat "$base/daemon-quick.err" >&2
            exit 1
        }
        FCITX_EXPECT_QT_TEXT="$nav_expected" QT_QUICK_BACKEND=software \
            "$base/qt-quick-entry" "$PWD/tests/qt6-quick-entry.qml" \
            >"$base/quick-candidate-nav.out" \
            2>"$base/quick-candidate-nav.err" &
        app_pid=$!
        sleep 0.8
        "$wtype" -k Escape
        sleep 0.3
        "$wtype" -d 30 shi -k "$nav_key" -k space \
            >"$base/quick-candidate-nav-wtype.out" \
            2>"$base/quick-candidate-nav-wtype.err"
        wait "$app_pid" || {
            cat "$base/quick-candidate-nav.err" "$base/daemon-quick.err" \
                "$base/quick-candidate-nav-wtype.err" >&2
            exit 1
        }
        app_pid=
        cat "$base/quick-candidate-nav.out"
    fi
    echo "Qt 6 Widgets and available Quick input contexts selected the highlight with $nav_key"
    exit 0
fi
if [ "${FCITX_TEST_PINYIN_SEPARATOR:-0}" = 1 ] ||
    [ "${FCITX_TEST_PINYIN_MIXED:-0}" = 1 ]; then
    pinyin_case=separator pinyin_code="xi'an" pinyin_expected='西安'
    if [ "${FCITX_TEST_PINYIN_MIXED:-0}" = 1 ]; then
        pinyin_case=mixed pinyin_code=beijingdx pinyin_expected='北京大学'
    fi
    FCITX_EXPECT_QT_TEXT="$pinyin_expected" "$base/qt-entry" \
        >"$base/pinyin-$pinyin_case.out" 2>"$base/pinyin-$pinyin_case.err" &
    app_pid=$!
    sleep 0.8
    "$wtype" -k Escape
    sleep 0.3
    "$wtype" -d 30 "$pinyin_code" -k space \
        >"$base/pinyin-$pinyin_case-wtype.out" \
        2>"$base/pinyin-$pinyin_case-wtype.err"
    wait "$app_pid" || {
        cat "$base/pinyin-$pinyin_case.err" "$base/daemon.err" \
            "$base/pinyin-$pinyin_case-wtype.err" >&2
        exit 1
    }
    app_pid=
    cat "$base/pinyin-$pinyin_case.out"
    if [ "$quick" = 1 ]; then
        FCITX_EXPECT_QT_TEXT="$pinyin_expected" QT_QUICK_BACKEND=software \
            "$base/qt-quick-entry" "$PWD/tests/qt6-quick-entry.qml" \
            >"$base/quick-pinyin-$pinyin_case.out" \
            2>"$base/quick-pinyin-$pinyin_case.err" &
        app_pid=$!
        sleep 0.8
        "$wtype" -k Escape
        sleep 0.3
        "$wtype" -d 30 "$pinyin_code" -k space \
            >"$base/quick-pinyin-$pinyin_case-wtype.out" \
            2>"$base/quick-pinyin-$pinyin_case-wtype.err"
        wait "$app_pid" || {
            cat "$base/quick-pinyin-$pinyin_case.err" "$base/daemon.err" \
                "$base/quick-pinyin-$pinyin_case-wtype.err" >&2
            exit 1
        }
        app_pid=
        cat "$base/quick-pinyin-$pinyin_case.out"
    fi
    echo "Qt 6 input contexts selected the dictionary phrase for $pinyin_case Pinyin"
    exit 0
fi
FCITX_EXPECT_QT_POPUP=1 "$base/qt-entry" >"$base/app.out" 2>"$base/app.err" &
app_pid=$!
sleep 0.8
"$wtype" -k Escape >"$base/focus.out" 2>"$base/focus.err"
sleep 0.3
"$wtype" -k Shift_L >"$base/shift.out" 2>"$base/shift.err"
sleep 0.2
test "$("$daemon_bin" engine)" = direct
if [ "${FCITX_TEST_SOURCE_NOTICE:-0}" = 1 ] && [ -n "${GRIM_BIN:-}" ]; then
    "$GRIM_BIN" "$base/source-notice.png"
fi
"$wtype" -k Shift_L >>"$base/shift.out" 2>>"$base/shift.err"
sleep 0.2
test "$("$daemon_bin" engine)" = pinyin
"$wtype" -d 30 shi >"$base/wtype.out" 2>"$base/wtype.err"
sleep 0.3
if [ -n "${GRIM_BIN:-}" ]; then
    "$GRIM_BIN" "$base/candidates.png"
fi
"$wtype" -d 30 ',' >>"$base/wtype.out" 2>>"$base/wtype.err"
wait "$app_pid" || { cat "$base/app.err" "$base/daemon.err" >&2; exit 1; }
app_pid=
grep -Fq 'Qt Wayland Entry: committed 是，' "$base/app.out"
"$base/qt-focus-entry" >"$base/focus-app.out" 2>"$base/focus-app.err" &
app_pid=$!
sleep 0.8
"$wtype" -k Escape >"$base/focus-key.out" 2>"$base/focus-key.err"
sleep 0.3
"$wtype" -d 30 shi -k Tab -d 30 'shi,' \
    >"$base/focus-wtype.out" 2>"$base/focus-wtype.err"
wait "$app_pid" || { cat "$base/focus-app.err" "$base/daemon.err" >&2; exit 1; }
app_pid=
grep -Fq 'Qt Wayland focus: separate fields committed 是 / 是，' "$base/focus-app.out"
"$base/qt-restart-entry" >"$base/restart-app.out" 2>"$base/restart-app.err" &
app_pid=$!
sleep 0.8
"$wtype" -k Escape >"$base/restart-focus.out" 2>"$base/restart-focus.err"
sleep 0.3
"$wtype" -d 30 shi >"$base/restart-wtype.out" 2>"$base/restart-wtype.err"
kill "$daemon_pid"
wait "$daemon_pid" 2>/dev/null || true
daemon_pid=
WAYLAND_DISPLAY=fcitx-no-compositor "$daemon_bin" run \
    >"$base/daemon-restart.out" 2>"$base/daemon-restart.err" &
daemon_pid=$!
for _ in {1..50}; do
    [ ! -f "$base/runtime/fcitx-rs/socket" ] || break
    sleep 0.1
done
[ -f "$base/runtime/fcitx-rs/socket" ] || { cat "$base/daemon-restart.err" >&2; exit 1; }
"$wtype" -d 30 'shi,' >>"$base/restart-wtype.out" 2>>"$base/restart-wtype.err"
wait "$app_pid" || { cat "$base/restart-app.err" "$base/daemon-restart.err" >&2; exit 1; }
app_pid=
grep -Fq 'Qt Wayland restart: stale preedit cleared; committed 是，' "$base/restart-app.out"
if [ "$quick" = 1 ]; then
    QT_QUICK_BACKEND=software "$base/qt-quick-entry" "$PWD/tests/qt6-quick-entry.qml" \
        >"$base/quick-app.out" 2>"$base/quick-app.err" &
    app_pid=$!
    sleep 0.8
    "$wtype" -k Escape >"$base/quick-focus.out" 2>"$base/quick-focus.err"
    sleep 0.3
    "$wtype" -d 30 shi >"$base/quick-wtype.out" 2>"$base/quick-wtype.err"
    sleep 0.3
    if [ -n "${GRIM_BIN:-}" ]; then
        "$GRIM_BIN" "$base/quick-candidates.png"
    fi
    "$wtype" -d 30 ',' >>"$base/quick-wtype.out" 2>>"$base/quick-wtype.err"
    wait "$app_pid" || { cat "$base/quick-app.err" "$base/daemon-restart.err" >&2; exit 1; }
    app_pid=
    grep -Fq 'Qt Quick TextInput: preedit, popup, committed 是，' "$base/quick-app.out"
    QT_QUICK_BACKEND=software "$base/qt-quick-focus" "$PWD/tests/qt6-quick-focus.qml" \
        >"$base/quick-focus-app.out" 2>"$base/quick-focus-app.err" &
    app_pid=$!
    sleep 0.8
    "$wtype" -k Escape >"$base/quick-focus-key.out" 2>"$base/quick-focus-key.err"
    sleep 0.3
    "$wtype" -d 30 shi -k Tab -d 30 'shi,' \
        >"$base/quick-focus-wtype.out" 2>"$base/quick-focus-wtype.err"
    wait "$app_pid" || { cat "$base/quick-focus-app.err" "$base/daemon-restart.err" >&2; exit 1; }
    app_pid=
    grep -Fq 'Qt Quick focus: separate fields committed 是 / 是，' "$base/quick-focus-app.out"
    FCITX_QUICK_EXPECT_RESTART=1 QT_QUICK_BACKEND=software \
        "$base/qt-quick-entry" "$PWD/tests/qt6-quick-entry.qml" \
        >"$base/quick-restart-app.out" 2>"$base/quick-restart-app.err" &
    app_pid=$!
    sleep 0.8
    "$wtype" -k Escape >"$base/quick-restart-focus.out" 2>"$base/quick-restart-focus.err"
    sleep 0.3
    "$wtype" -d 30 shi >"$base/quick-restart-wtype.out" 2>"$base/quick-restart-wtype.err"
    kill "$daemon_pid"
    wait "$daemon_pid" 2>/dev/null || true
    daemon_pid=
    WAYLAND_DISPLAY=fcitx-no-compositor "$daemon_bin" run \
        >"$base/daemon-quick-restart.out" 2>"$base/daemon-quick-restart.err" &
    daemon_pid=$!
    for _ in {1..50}; do
        [ ! -f "$base/runtime/fcitx-rs/socket" ] || break
        sleep 0.1
    done
    [ -f "$base/runtime/fcitx-rs/socket" ] || {
        cat "$base/daemon-quick-restart.err" >&2
        exit 1
    }
    "$wtype" -d 30 'shi,' >>"$base/quick-restart-wtype.out" 2>>"$base/quick-restart-wtype.err"
    wait "$app_pid" || { cat "$base/quick-restart-app.err" "$base/daemon-quick-restart.err" >&2; exit 1; }
    app_pid=
    grep -Fq 'Qt Quick restart: stale preedit cleared; committed 是，' "$base/quick-restart-app.out"
    FCITX_QUICK_PASSWORD=1 QT_QUICK_BACKEND=software \
        "$base/qt-quick-entry" "$PWD/tests/qt6-quick-password.qml" \
        >"$base/quick-password-app.out" 2>"$base/quick-password-app.err" &
    app_pid=$!
    sleep 0.8
    "$wtype" -k Escape >"$base/quick-password-focus.out" 2>"$base/quick-password-focus.err"
    sleep 0.3
    "$wtype" -d 30 safe9 >"$base/quick-password-wtype.out" 2>"$base/quick-password-wtype.err"
    wait "$app_pid" || { cat "$base/quick-password-app.err" "$base/daemon-quick-restart.err" >&2; exit 1; }
    app_pid=
    grep -Fq 'Qt Quick password: typed safe9 without composition' "$base/quick-password-app.out"
fi
kill "$daemon_pid"
wait "$daemon_pid" 2>/dev/null || true
daemon_pid=
FCITX_QT_DIRECT_TEST=1 FCITX_EXPECT_QT_TEXT='safe9' \
    "$base/qt-entry" >"$base/no-daemon-app.out" 2>"$base/no-daemon-app.err" &
app_pid=$!
sleep 0.8
"$wtype" -k Escape >"$base/no-daemon-focus.out" 2>"$base/no-daemon-focus.err"
sleep 0.3
"$wtype" -d 30 safe9 >"$base/no-daemon-wtype.out" 2>"$base/no-daemon-wtype.err"
wait "$app_pid" || { cat "$base/no-daemon-app.err" >&2; exit 1; }
app_pid=
grep -Fq 'Qt Wayland Entry: committed safe9' "$base/no-daemon-app.out"
if [ "$quick" = 1 ]; then
    FCITX_QUICK_DIRECT_TEST=1 QT_QUICK_BACKEND=software \
        "$base/qt-quick-entry" "$PWD/tests/qt6-quick-entry.qml" \
        >"$base/quick-no-daemon-app.out" 2>"$base/quick-no-daemon-app.err" &
    app_pid=$!
    sleep 0.8
    "$wtype" -k Escape >"$base/quick-no-daemon-focus.out" 2>"$base/quick-no-daemon-focus.err"
    sleep 0.3
    "$wtype" -d 30 safe9 >"$base/quick-no-daemon-wtype.out" 2>"$base/quick-no-daemon-wtype.err"
    wait "$app_pid" || { cat "$base/quick-no-daemon-app.err" >&2; exit 1; }
    app_pid=
    grep -Fq 'Qt Quick daemon outage: typed safe9 without composition' \
        "$base/quick-no-daemon-app.out"
fi
printf 'Qt 6 Wayland plugin typed, displayed candidates, transferred focus, recovered daemon, and passed through text during an outage; Qt Quick=%s: %s\n' "$quick" "$base"
