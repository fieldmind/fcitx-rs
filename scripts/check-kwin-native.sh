#!/usr/bin/env bash
# Real KWin virtual-backend smoke. Fake-input keys travel through KWin's
# keyboard grab to the v1 adapter. Permission bypass is test-process only.
set -euo pipefail
cd "$(dirname "$0")/.."
export TMPDIR="${TMPDIR:-$PWD/target/tmp}"
mkdir -p "$TMPDIR"

if [ -n "${KWIN_ROOT:-}" ]; then
    kwin_bin="${KWIN_BIN:-$KWIN_ROOT/usr/bin/kwin_wayland}"
    bus_bin="${DBUS_DAEMON_BIN:-$KWIN_ROOT/usr/bin/dbus-daemon}"
    export LD_LIBRARY_PATH="$KWIN_ROOT/usr/lib/x86_64-linux-gnu:$KWIN_ROOT/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    export QT_PLUGIN_PATH="$KWIN_ROOT/usr/lib/x86_64-linux-gnu/qt6/plugins${QT_PLUGIN_PATH:+:$QT_PLUGIN_PATH}"
    export XDG_DATA_DIRS="$KWIN_ROOT/usr/share:/usr/share"
else
    kwin_bin="${KWIN_BIN:-$(command -v kwin_wayland || true)}"
    bus_bin="${DBUS_DAEMON_BIN:-$(command -v dbus-daemon || true)}"
fi
[ -x "$kwin_bin" ] || { echo 'KWin binary unavailable; set KWIN_ROOT or KWIN_BIN' >&2; exit 2; }
[ -x "$bus_bin" ] || { echo 'dbus-daemon unavailable; set KWIN_ROOT or DBUS_DAEMON_BIN' >&2; exit 2; }

cargo build --offline -p fcitx-daemon -p fcitx-kwin
cargo build --offline -p fcitx-wayland --examples
if [ "${KWIN_TEST_SETTINGS:-0}" = 1 ]; then
    cargo build --offline -p fcitx-settings
fi
base=$(mktemp -d "$TMPDIR/kwin-native.XXXXXX")
mkdir -p "$base/runtime" "$base/config" "$base/data/applications"
gtk4_client= gtk3_client=
if [ "${KWIN_TEST_GTK:-0}" = 1 ]; then
    cc -std=c11 -Wall -Wextra -Werror tests/native-wayland-entry.c \
        $(pkg-config --cflags --libs gtk4) -o "$base/kwin-gtk4-entry"
    gtk4_client="$base/kwin-gtk4-entry"
    cc -std=c11 -Wall -Wextra -Werror tests/gtk3-wayland-entry.c \
        $(pkg-config --cflags --libs gtk+-3.0) -o "$base/kwin-gtk3-entry"
    gtk3_client="$base/kwin-gtk3-entry"
    gtk3_cache="$(pkg-config --variable=libdir gtk+-3.0)/gtk-3.0/3.0.0/immodules.cache"
fi
qt_client="${KWIN_QT_CLIENT_BIN:-}"
qt_focus_client=
qt_restart_client=
if [ -z "$qt_client" ] && [ "${KWIN_TEST_QT:-0}" = 1 ]; then
    if [ -n "${KWIN_ROOT:-}" ]; then
        export PKG_CONFIG_PATH="$KWIN_ROOT/usr/lib/x86_64-linux-gnu/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
        export PKG_CONFIG_SYSROOT_DIR="$KWIN_ROOT"
    fi
    read -ra qt_flags <<< "$(pkg-config --cflags --libs Qt6Widgets)"
    link_flags=()
    if [ -n "${KWIN_ROOT:-}" ]; then
        link_flags=("-Wl,-rpath-link,$KWIN_ROOT/usr/lib/x86_64-linux-gnu")
    fi
    c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/kwin-qt-entry.cpp \
        "${qt_flags[@]}" "${link_flags[@]}" -o "$base/kwin-qt-entry"
    qt_client="$base/kwin-qt-entry"
    c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/qt6-focus-entry.cpp \
        "${qt_flags[@]}" "${link_flags[@]}" -o "$base/kwin-qt-focus"
    qt_focus_client="$base/kwin-qt-focus"
    c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/qt6-restart-entry.cpp \
        "${qt_flags[@]}" "${link_flags[@]}" -o "$base/kwin-qt-restart"
    qt_restart_client="$base/kwin-qt-restart"
fi
chmod 700 "$base/runtime"
wayland-scanner client-header tests/protocols/fake-input.xml \
    "$base/fake-input-client.h"
wayland-scanner private-code tests/protocols/fake-input.xml \
    "$base/fake-input-protocol.c"
cc -std=c11 -D_DEFAULT_SOURCE -Wall -Wextra -Werror -I"$base" \
    tests/kwin-fake-inject.c "$base/fake-input-protocol.c" \
    -lwayland-client -o "$base/kwin-fake-inject"
export XDG_RUNTIME_DIR="$base/runtime"
export XDG_CONFIG_HOME="$base/config"
export XDG_DATA_HOME="$base/data"
export FCITX_RS_CONFIG="$base/config.toml"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$base/runtime/bus"
export QT_QPA_PLATFORM=offscreen
export KWIN_IM_WAYLAND_DEBUG=1
if [ "${KWIN_CHECK_CARET:-0}" = 1 ]; then
    export WAYLAND_DEBUG=1
fi
printf 'version = 1\n' > "$FCITX_RS_CONFIG"
kwin_desktop="$base/data/applications/org.fcitx.FcitxKWin.desktop"
cat >"$kwin_desktop" <<EOF
[Desktop Entry]
Type=Application
Name=fcitx-rs KWin Input Method
Exec=$PWD/target/debug/fcitx-kwin
NoDisplay=true
X-KDE-Wayland-VirtualKeyboard=true
EOF
if [ "${KWIN_TEST_ESCAPED_SELECTION:-0}" = 1 ]; then
    printf '[Wayland]\nInputMethod[$e]=%s\n' "$kwin_desktop" >"$XDG_CONFIG_HOME/kwinrc"
else
    printf '[Wayland]\nInputMethod=%s\n' "$kwin_desktop" >"$XDG_CONFIG_HOME/kwinrc"
fi
desktop-file-validate "$kwin_desktop"
unset WAYLAND_DISPLAY WAYLAND_SOCKET QT_IM_MODULE
if [ "${KWIN_TEST_GTK_DEFAULT:-0}" = 1 ]; then
    export XDG_CURRENT_DESKTOP=KDE
fi
if [ "${KWIN_TEST_QT_CLIENT_MODULE:-0}" = 1 ]; then
    [ "${KWIN_TEST_QT:-0}" = 1 ] || {
        echo 'KWIN_TEST_QT_CLIENT_MODULE requires KWIN_TEST_QT=1' >&2
        exit 2
    }
    QT6_ROOT="${KWIN_ROOT:-}" QT6_PLUGIN_OUT="$base/qt6" scripts/build-qt6-plugin.sh
    export QT_PLUGIN_PATH="$base/qt6${QT_PLUGIN_PATH:+:$QT_PLUGIN_PATH}"
    export QT_IM_MODULE=fcitx-rs
    export QT_IM_MODULES='fcitx-rs;wayland'
    export XDG_CURRENT_DESKTOP=KDE
fi

"$bus_bin" --session --nofork --address="$DBUS_SESSION_BUS_ADDRESS" \
    >"$base/dbus.out" 2>"$base/dbus.err" &
bus_pid=$!
target/debug/fcitxd run >"$base/daemon.out" 2>"$base/daemon.err" &
daemon_pid=$!
kwin_pid=
client_pid=
settings_pid=
cleanup() {
    [ -z "$client_pid" ] || kill "$client_pid" 2>/dev/null || true
    [ -z "$settings_pid" ] || kill "$settings_pid" 2>/dev/null || true
    [ -z "$kwin_pid" ] || kill "$kwin_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || kill "$daemon_pid" 2>/dev/null || true
    kill "$bus_pid" 2>/dev/null || true
    [ -z "$client_pid" ] || wait "$client_pid" 2>/dev/null || true
    [ -z "$settings_pid" ] || wait "$settings_pid" 2>/dev/null || true
    [ -z "$kwin_pid" ] || wait "$kwin_pid" 2>/dev/null || true
    [ -z "$daemon_pid" ] || wait "$daemon_pid" 2>/dev/null || true
    wait "$bus_pid" 2>/dev/null || true
}
trap cleanup EXIT
for _ in {1..50}; do
    socket=$(cat "$base/runtime/fcitx-rs/socket" 2>/dev/null || true)
    [ -n "$socket" ] && [ -S "$socket" ] && break
    sleep 0.1
done
[ -f "$base/runtime/fcitx-rs/socket" ] || { cat "$base/daemon.err" >&2; exit 1; }

KWIN_WAYLAND_NO_PERMISSION_CHECKS=1 "$kwin_bin" --virtual --width 1024 --height 768 \
    --socket fcitx-kwin-test --no-lockscreen --no-global-shortcuts \
    >"$base/kwin.out" 2>"$base/kwin.err" &
kwin_pid=$!
for _ in {1..100}; do
    [ -S "$base/runtime/fcitx-kwin-test" ] && break
    kill -0 "$kwin_pid" 2>/dev/null || { cat "$base/kwin.err" >&2; exit 1; }
    sleep 0.1
done
[ -S "$base/runtime/fcitx-kwin-test" ] || { cat "$base/kwin.err" >&2; exit 1; }
if [ "${KWIN_CHECK_PANEL_GEOMETRY:-0}" = 1 ]; then
    cat >"$base/panel-geometry.js" <<'JS'
function report(window) {
    if (!window.inputMethod) return;
    const rect = window.frameGeometry;
    print(`FCITX_PANEL_GEOMETRY ${rect.x} ${rect.y} ${rect.width} ${rect.height} hidden=${window.hidden}`);
}
function observe(window) {
    report(window);
    window.frameGeometryChanged.connect(() => report(window));
    window.hiddenChanged.connect(() => report(window));
}
for (const window of workspace.stackingOrder) observe(window);
workspace.windowAdded.connect(observe);
JS
    for _ in {1..50}; do
        gdbus introspect --session --dest org.kde.KWin --object-path /Scripting \
            >/dev/null 2>&1 && break
        sleep 0.1
    done
    script_id=$(gdbus call --session --dest org.kde.KWin --object-path /Scripting \
        --method org.kde.kwin.Scripting.loadScript \
        "$base/panel-geometry.js" fcitx-rs-geometry | sed -E 's/^\(([0-9]+),\)$/\1/')
    [[ $script_id =~ ^[0-9]+$ ]] || { echo 'KWin geometry script did not load' >&2; exit 1; }
    gdbus call --session --dest org.kde.KWin \
        --object-path "/Scripting/Script$script_id" \
        --method org.kde.kwin.Script.run >/dev/null
fi
export WAYLAND_DISPLAY=fcitx-kwin-test
inject_after_grab() {
    local expected=$1 sequence=${2:-shi,} count=0
    for _ in {1..80}; do
        count=$(rg -c 'wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
        [ "${count:-0}" -lt "$expected" ] || break
        sleep 0.1
    done
    [ "${count:-0}" -ge "$expected" ] || {
        echo "KWin did not grant keyboard grab $expected" >&2
        return 1
    }
    sleep 0.2
    "$base/kwin-fake-inject" "$sequence" >>"$base/inject.out" 2>>"$base/inject.err"
}
timeout 12s target/debug/examples/seat-text-client 0 '是，' \
    >"$base/client.out" 2>"$base/client.err" &
client_pid=$!
inject_after_grab 1 || { cat "$base/inject.err" "$base/kwin.err" >&2; exit 1; }
wait "$client_pid" || {
    cat "$base/client.out" "$base/client.err" "$base/kwin.err" >&2
    exit 1
}
client_pid=
rg -Fq "committed='是，' expected='是，'" "$base/client.out"
if [ -n "$qt_client" ]; then
    QT_QPA_PLATFORM=wayland timeout 12s "$qt_client" \
        >"$base/qt.out" 2>"$base/qt.err" &
    client_pid=$!
    inject_after_grab 2 || { cat "$base/inject.err" "$base/kwin.err" >&2; exit 1; }
    wait "$client_pid" || {
        cat "$base/qt.out" "$base/qt.err" "$base/kwin.err" >&2
        exit 1
    }
    client_pid=
    rg -Fq 'Qt Wayland Entry: committed 是，' "$base/qt.out"
fi
if [ -n "$qt_focus_client" ]; then
    grab_count=$(rg -c 'wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
    expected_grab=$(( ${grab_count:-0} + 1 ))
    FCITX_QT_PASSWORD_TEST=1 FCITX_EXPECT_QT_TEXT='shi,.' \
        QT_QPA_PLATFORM=wayland timeout 12s "$qt_client" \
        >"$base/qt-password.out" 2>"$base/qt-password.err" &
    client_pid=$!
    inject_after_grab "$expected_grab" 'shi,.'
    wait "$client_pid" || {
        cat "$base/qt-password.out" "$base/qt-password.err" "$base/kwin.err" >&2
        exit 1
    }
    client_pid=
    rg -Fq 'Qt Wayland Entry: committed shi,.' "$base/qt-password.out"
fi
if [ -n "$qt_focus_client" ]; then
    grab_count=$(rg -c 'wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
    expected_grab=$(( ${grab_count:-0} + 1 ))
    FCITX_EXPECT_CANCEL_ON_FOCUS=1 QT_QPA_PLATFORM=wayland \
        timeout 12s "$qt_focus_client" \
        >"$base/qt-focus.out" 2>"$base/qt-focus.err" &
    client_pid=$!
    inject_after_grab "$expected_grab" shi
    "$base/kwin-fake-inject" $'\t' >>"$base/inject.out" 2>>"$base/inject.err"
    sleep 0.5
    "$base/kwin-fake-inject" 'shi,' >>"$base/inject.out" 2>>"$base/inject.err"
    wait "$client_pid" || {
        cat "$base/qt-focus.out" "$base/qt-focus.err" "$base/kwin.err" >&2
        exit 1
    }
    client_pid=
    rg -Fq 'Qt Wayland focus: old composition canceled; second field committed 是，' \
        "$base/qt-focus.out"
fi
if [ -n "$qt_restart_client" ]; then
    grab_count=$(rg -c 'wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
    expected_grab=$(( ${grab_count:-0} + 1 ))
    QT_QPA_PLATFORM=wayland timeout 14s "$qt_restart_client" \
        >"$base/qt-restart.out" 2>"$base/qt-restart.err" &
    client_pid=$!
    inject_after_grab "$expected_grab" shi
    kill "$daemon_pid"
    wait "$daemon_pid" 2>/dev/null || true
    daemon_pid=
    target/debug/fcitxd run >"$base/daemon-restart.out" 2>"$base/daemon-restart.err" &
    daemon_pid=$!
    for _ in {1..50}; do
        socket=$(cat "$base/runtime/fcitx-rs/socket" 2>/dev/null || true)
        [ -n "$socket" ] && [ -S "$socket" ] && \
            [ "${socket##*_}" = "$daemon_pid" ] && break
        sleep 0.1
    done
    [ -n "$socket" ] && [ -S "$socket" ] && [ "${socket##*_}" = "$daemon_pid" ] || {
        cat "$base/daemon-restart.err" >&2
        exit 1
    }
    "$base/kwin-fake-inject" 'shi,' >>"$base/inject.out" 2>>"$base/inject.err"
    wait "$client_pid" || {
        cat "$base/qt-restart.out" "$base/qt-restart.err" "$base/kwin.err" >&2
        exit 1
    }
    client_pid=
    rg -Fq 'Qt Wayland restart: stale preedit cleared; committed 是，' \
        "$base/qt-restart.out"
fi
run_gtk_native() {
    local family=$1 executable=$2 cache=$3 grab_count expected_grab panel_before panel_after
    local -a im_env=(GTK_IM_MODULE=wayland)
    if [ "${KWIN_TEST_GTK_DEFAULT:-0}" = 1 ]; then
        im_env=(-u GTK_IM_MODULE)
    fi
    grab_count=$(rg -c 'wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
    expected_grab=$(( ${grab_count:-0} + 1 ))
    panel_before=$(rg -c 'wl_surface@[0-9]+\.attach\(wl_buffer@' "$base/kwin.err" || true)
    env "${im_env[@]}" GDK_BACKEND=wayland GTK_PATH="${KWIN_GTK_PATH:-}" \
        GTK_IM_MODULE_FILE="$cache" FCITX_EXPECT_CONTEXT=wayland \
        FCITX_MANUAL_TEST=1 FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是，' \
        timeout 12s "$executable" \
        >"$base/$family.out" 2>"$base/$family.err" &
    client_pid=$!
    inject_after_grab "$expected_grab" 'shi,'
    wait "$client_pid" || {
        cat "$base/$family.out" "$base/$family.err" "$base/kwin.err" >&2
        exit 1
    }
    client_pid=
    rg -Fq "committed 是，" "$base/$family.out"
    panel_after=$(rg -c 'wl_surface@[0-9]+\.attach\(wl_buffer@' "$base/kwin.err" || true)
    [ "${panel_after:-0}" -gt "${panel_before:-0}" ] || {
        echo "$family did not render a KWin input panel buffer" >&2
        exit 1
    }
}
run_gtk_password() {
    local family=$1 executable=$2 cache=$3 grab_count expected_grab
    local -a im_env=(GTK_IM_MODULE=wayland)
    if [ "${KWIN_TEST_GTK_DEFAULT:-0}" = 1 ]; then
        im_env=(-u GTK_IM_MODULE)
    fi
    grab_count=$(rg -c 'wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
    expected_grab=$(( ${grab_count:-0} + 1 ))
    env "${im_env[@]}" GDK_BACKEND=wayland GTK_PATH="${KWIN_GTK_PATH:-}" \
        GTK_IM_MODULE_FILE="$cache" FCITX_EXPECT_CONTEXT=wayland \
        FCITX_MANUAL_TEST=1 FCITX_PASSWORD_TEST=1 FCITX_REJECT_PREEDIT=1 \
        FCITX_EXPECT_TEXT='shi,.' timeout 12s "$executable" \
        >"$base/$family-password.out" 2>"$base/$family-password.err" &
    client_pid=$!
    inject_after_grab "$expected_grab" 'shi,.'
    wait "$client_pid" || {
        cat "$base/$family-password.out" "$base/$family-password.err" "$base/kwin.err" >&2
        exit 1
    }
    client_pid=
    rg -Fq 'committed shi,.' "$base/$family-password.out"
}
if [ -n "$gtk4_client" ]; then
    run_gtk_native gtk4 "$gtk4_client" ''
    run_gtk_native gtk3 "$gtk3_client" "$gtk3_cache"
    run_gtk_password gtk4 "$gtk4_client" ''
    run_gtk_password gtk3 "$gtk3_client" "$gtk3_cache"
fi
if [ -n "$qt_client" ]; then
    grab_count=$(rg -c 'wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
    expected_grab=$(( ${grab_count:-0} + 1 ))
    FCITX_EXPECT_QT_TEXT='a是，' QT_QPA_PLATFORM=wayland timeout 12s "$qt_client" \
        >"$base/qt-switch.out" 2>"$base/qt-switch.err" &
    client_pid=$!
    inject_after_grab "$expected_grab" '@a@shi,'
    wait "$client_pid" || {
        cat "$base/qt-switch.out" "$base/qt-switch.err" "$base/kwin.err" >&2
        exit 1
    }
    client_pid=
    rg -Fq 'Qt Wayland Entry: committed a是，' "$base/qt-switch.out"
fi
if [ "${KWIN_TEST_PHRASE_BOUNDARY:-0}" = 1 ]; then
    grab_count=$(rg -c 'wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
    expected_grab=$(( ${grab_count:-0} + 1 ))
    timeout 12s target/debug/examples/seat-text-client 0 '你好世界' \
        >"$base/phrase.out" 2>"$base/phrase.err" &
    client_pid=$!
    inject_after_grab "$expected_grab" 'nihaoshijie '
    wait "$client_pid" || {
        cat "$base/phrase.out" "$base/phrase.err" "$base/kwin.err" >&2
        exit 1
    }
    client_pid=
    rg -Fq "committed='你好世界' expected='你好世界'" "$base/phrase.out"
    rg -q 'zwp_input_method_context_v1@[0-9]+\.commit_string\([0-9]+, Some\("你好"\)\)' "$base/kwin.err"
    rg -q 'zwp_input_method_context_v1@[0-9]+\.commit_string\([0-9]+, Some\("世界"\)\)' "$base/kwin.err"
    printf 'KWin native Pinyin committed 你好 then 世界 across dictionary boundary\n'
fi
rg -q 'zwp_input_panel_surface_v1@[0-9]+\.set_overlay_panel' "$base/kwin.err"
rg -q 'wl_keyboard@[0-9]+\.key, \([^)]*, 31, 1\)' "$base/kwin.err"
rg -q 'wl_surface@[0-9]+\.attach\(wl_buffer@' "$base/kwin.err"
rg -q 'zwp_input_method_context_v1@[0-9]+\.commit_string\([0-9]+, Some\("是"\)\)' "$base/kwin.err"
rg -q 'zwp_input_method_context_v1@[0-9]+\.commit_string\([0-9]+, Some\("，"\)\)' "$base/kwin.err"
kill -0 "$daemon_pid"
kill -0 "$kwin_pid"
pgrep -P "$kwin_pid" -f '/fcitx-kwin$' >/dev/null
if [ "${KWIN_CHECK_CARET:-0}" = 1 ]; then
    python3 - "$base" "$gtk4_client" "$qt_client" <<'PY'
from pathlib import Path
import re
import sys

base = Path(sys.argv[1])
cases = []
if sys.argv[2]:
    cases.extend(("gtk4", "gtk3"))
if sys.argv[3]:
    cases.append("qt")
if not cases:
    raise SystemExit("KWIN_CHECK_CARET requires a GTK or Qt test field")
pattern = re.compile(r"zwp_text_input_v[23]#\d+\.set_cursor_rectangle\((\d+), (\d+), (\d+), (\d+)\)")
compositor = (base / "kwin.err").read_text(errors="replace")
for name in cases:
    rects = pattern.findall((base / f"{name}.err").read_text(errors="replace"))
    moving = {int(x) for x, y, _, h in rects if int(y) > 0 and int(h) > 0}
    if len(moving) < 2:
        raise SystemExit(f"{name} did not send a moving caret rectangle")
    if not any(f"set_cursor_rectangle({x}, {y}, {w}, {h})" in compositor
               for x, y, w, h in rects):
        raise SystemExit(f"KWin did not receive {name}'s caret rectangle")
    print(f"KWin received moving {name} caret rectangles: {sorted(moving)}")
PY
fi
if [ "${KWIN_TEST_SETTINGS:-0}" = 1 ]; then
    cat >"$base/settings-geometry.js" <<'JS'
function report(window) {
    if (window.caption !== "fcitx-rs Settings") return;
    const rect = window.frameGeometry;
    print(`FCITX_SETTINGS_GEOMETRY ${rect.x} ${rect.y} ${rect.width} ${rect.height} hidden=${window.hidden}`);
}
for (const window of workspace.stackingOrder) report(window);
workspace.windowAdded.connect(report);
JS
    script_id=$(gdbus call --session --dest org.kde.KWin --object-path /Scripting \
        --method org.kde.kwin.Scripting.loadScript \
        "$base/settings-geometry.js" fcitx-rs-settings | sed -E 's/^\(([0-9]+),\)$/\1/')
    [[ $script_id =~ ^[0-9]+$ ]] || { echo 'KWin settings geometry script did not load' >&2; exit 1; }
    gdbus call --session --dest org.kde.KWin \
        --object-path "/Scripting/Script$script_id" \
        --method org.kde.kwin.Script.run >/dev/null
    env -u DISPLAY WAYLAND_DEBUG=1 target/debug/fcitx-settings \
        >"$base/settings.out" 2>"$base/settings.err" &
    settings_pid=$!
    for _ in {1..80}; do
        rg -q 'FCITX_SETTINGS_GEOMETRY .* hidden=false' "$base/kwin.err" && break
        kill -0 "$settings_pid" 2>/dev/null || { cat "$base/settings.err" >&2; exit 1; }
        sleep 0.1
    done
    rg -q 'xdg_toplevel#.*set_app_id\("org.fcitx.FcitxSettings"\)' "$base/settings.err"
    rg -q 'xdg_toplevel#.*set_title\("fcitx-rs Settings"\)' "$base/settings.err"
    python3 - "$base/kwin.err" <<'PY'
from pathlib import Path
import re
import sys

trace = Path(sys.argv[1]).read_text(errors="replace")
matches = re.findall(r"FCITX_SETTINGS_GEOMETRY (-?\d+) (-?\d+) (\d+) (\d+) hidden=false", trace)
if not any(int(width) > 0 and int(height) > 0 and
           int(x) >= 0 and int(y) >= 0 and
           int(x) + int(width) <= 1024 and int(y) + int(height) <= 768
           for x, y, width, height in matches):
    raise SystemExit("KWin did not map Iced settings within the virtual output")
print("KWin mapped the Rust/Iced settings window as a visible Wayland toplevel")
PY
    "$base/kwin-fake-inject" '^' >"$base/settings-inject.out" \
        2>"$base/settings-inject.err"
    for _ in {1..50}; do
        rg -q '^engines = ' "$FCITX_RS_CONFIG" && break
        kill -0 "$settings_pid" 2>/dev/null || break
        sleep 0.1
    done
    rg -q '^engines = ' "$FCITX_RS_CONFIG" || {
        cat "$base/settings.err" "$base/settings-inject.err" >&2
        echo 'KWin settings did not save with compositor-delivered Ctrl+S' >&2
        exit 1
    }
    printf 'KWin delivered Ctrl+S to Iced settings; Rust config was saved\n'
    kill "$settings_pid"
    wait "$settings_pid" 2>/dev/null || true
    settings_pid=
fi
printf 'KWin virtual backend: text-input-v3 committed 是， through fcitx-kwin; panel role and buffer observed\n'
[ -z "$qt_client" ] || printf 'KWin virtual backend: Qt Wayland Entry committed 是，\n'
[ -z "$qt_focus_client" ] || printf 'KWin virtual backend: Qt password field received literal shi,. without preedit\n'
[ -z "$qt_client" ] || printf 'KWin virtual backend: Ctrl+Space switched engines and direct key forwarded before Pinyin resumed\n'
[ -z "$qt_focus_client" ] || printf 'KWin virtual backend: Qt focus canceled detached preedit and kept fields separate\n'
[ -z "$qt_restart_client" ] || printf 'KWin virtual backend: Qt field recovered after daemon restart\n'
[ -z "$gtk4_client" ] || printf 'KWin virtual backend: GTK4 and GTK3 Wayland fields committed 是，\n'
[ -z "$gtk4_client" ] || printf 'KWin virtual backend: GTK4 and GTK3 password fields received literal shi,. without preedit\n'
printf 'evidence: %s\n' "$base"
if [ "${KWIN_CHECK_PANEL_GEOMETRY:-0}" = 1 ]; then
    python3 - "$base/kwin.err" <<'PY'
from pathlib import Path
import re
import sys

trace = Path(sys.argv[1]).read_text(errors="replace")
pattern = re.compile(r"FCITX_PANEL_GEOMETRY (\d+) (\d+) (\d+) (\d+) hidden=(true|false)")
visible = [(int(x), int(y), int(width), int(height))
           for x, y, width, height, hidden in pattern.findall(trace)
           if hidden == "false"]
if not visible:
    raise SystemExit("KWin never mapped a visible input-method panel")
if any(width <= 0 or height <= 0 or x < 0 or y < 0 or
       x + width > 1024 or y + height > 768
       for x, y, width, height in visible):
    raise SystemExit(f"KWin panel geometry outside virtual output: {visible}")
if len({x for x, _, _, _ in visible}) < 2:
    raise SystemExit(f"KWin panel did not move between caret positions: {visible}")
print(f"KWin mapped {len(visible)} visible panel positions, x={sorted({x for x, _, _, _ in visible})}")
PY
fi
