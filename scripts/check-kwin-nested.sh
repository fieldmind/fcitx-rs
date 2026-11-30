#!/usr/bin/env bash
# GNOME compositor keys -> nested KWin Wayland backend -> Rust KWin adapter.
set -euo pipefail
cd "$(dirname "$0")/.."
[ "${XDG_SESSION_TYPE:-}" = wayland ] || { echo 'Wayland session required' >&2; exit 2; }
case ":${XDG_CURRENT_DESKTOP:-}:" in *GNOME*) ;; *) echo 'GNOME session required' >&2; exit 2 ;; esac
root="${KWIN_ROOT:-}"
[ -x "$root/usr/bin/kwin_wayland" ] || { echo 'set KWIN_ROOT to extracted KWin packages' >&2; exit 2; }
host_socket="${WAYLAND_DISPLAY:-wayland-0}"
case "$host_socket" in /*) ;; *) host_socket="${XDG_RUNTIME_DIR:?}/$host_socket" ;; esac
host_bus="${DBUS_SESSION_BUS_ADDRESS:?}"
cargo build --offline -p fcitx-daemon -p fcitx-kwin -p fcitx-wayland --examples
mkdir -p target/tmp
base=$(mktemp -d "$PWD/target/tmp/kwin-nested.XXXXXX")
mkdir -p "$base/runtime" "$base/config" "$base/data/applications"
cc -std=c11 -Wall -Wextra -Werror tests/native-wayland-entry.c \
    $(pkg-config --cflags --libs gtk4) -o "$base/gtk4-entry"
cc -std=c11 -Wall -Wextra -Werror tests/gtk3-wayland-entry.c \
    $(pkg-config --cflags --libs gtk+-3.0) -o "$base/gtk3-entry"
export PKG_CONFIG_PATH="$root/usr/lib/x86_64-linux-gnu/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
export PKG_CONFIG_SYSROOT_DIR="$root"
read -ra qt_flags <<< "$(pkg-config --cflags --libs Qt6Widgets)"
c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/kwin-qt-entry.cpp \
    "${qt_flags[@]}" -Wl,-rpath-link,"$root/usr/lib/x86_64-linux-gnu" \
    -o "$base/qt-entry"
chmod 700 "$base/runtime"
printf 'version = 1\n' >"$base/config.toml"
desktop="$base/data/applications/org.fcitx.FcitxKWin.desktop"
cat >"$desktop" <<EOF
[Desktop Entry]
Type=Application
Name=fcitx-rs
Exec=$PWD/target/debug/fcitx-kwin
NoDisplay=true
X-KDE-Wayland-VirtualKeyboard=true
EOF
printf '[Wayland]\nInputMethod=%s\n' "$desktop" >"$base/config/kwinrc"
export XDG_RUNTIME_DIR="$base/runtime" XDG_CONFIG_HOME="$base/config"
export XDG_DATA_HOME="$base/data" FCITX_RS_CONFIG="$base/config.toml"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$base/runtime/bus"
export LD_LIBRARY_PATH="$root/usr/lib/x86_64-linux-gnu:$root/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export QT_PLUGIN_PATH="$root/usr/lib/x86_64-linux-gnu/qt6/plugins${QT_PLUGIN_PATH:+:$QT_PLUGIN_PATH}"
export XDG_DATA_DIRS="$root/usr/share:/usr/share"
export QT_QPA_PLATFORM=wayland
export KWIN_IM_WAYLAND_DEBUG=1
"$root/usr/bin/dbus-daemon" --session --nofork --address="$DBUS_SESSION_BUS_ADDRESS" \
    >"$base/dbus.out" 2>"$base/dbus.err" &
bus_pid=$!
WAYLAND_DISPLAY=fcitx-no-compositor target/debug/fcitxd run \
    >"$base/daemon.out" 2>"$base/daemon.err" &
daemon_pid=$!
kwin_pid= client_pid=
cleanup() {
    local status=$?
    for pid in "$client_pid" "$kwin_pid" "$daemon_pid" "$bus_pid"; do
        [ -z "$pid" ] || kill "$pid" 2>/dev/null || true
    done
    for pid in "$client_pid" "$kwin_pid" "$daemon_pid" "$bus_pid"; do
        [ -z "$pid" ] || wait "$pid" 2>/dev/null || true
    done
    if [ "$status" -ne 0 ]; then
        echo "nested KWin failed; logs: $base" >&2
    fi
}
trap cleanup EXIT
KWIN_DEVICE_SKIPS_INPUT_METHOD=_none_ WAYLAND_DEBUG=client \
    "$root/usr/bin/kwin_wayland" --wayland-display "$host_socket" \
    --socket fcitx-kwin-nested --width 800 --height 600 --fullscreen true \
    --no-lockscreen --no-global-shortcuts >"$base/kwin.out" 2>"$base/kwin.err" &
kwin_pid=$!
for _ in {1..100}; do
    [ -S "$base/runtime/fcitx-kwin-nested" ] && break
    kill -0 "$kwin_pid" 2>/dev/null || break
    sleep 0.1
done
[ -S "$base/runtime/fcitx-kwin-nested" ] || { tail -30 "$base/kwin.err" >&2; exit 1; }
sleep 1
kill -0 "$kwin_pid" || { tail -30 "$base/kwin.err" >&2; exit 1; }
WAYLAND_DISPLAY=fcitx-kwin-nested timeout 15s \
    target/debug/examples/seat-text-client 0 '是，' \
    >"$base/client.out" 2>"$base/client.err" &
client_pid=$!
sleep 1
inject_keys() {
DBUS_SESSION_BUS_ADDRESS="$host_bus" KWIN_TRACE_PATH="$base/kwin.err" \
    /usr/bin/python3 - <<'PY'
from gi.repository import Gio, GLib
import os
import re
import time

bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
remote = 'org.gnome.Mutter.RemoteDesktop'
path = '/org/gnome/Mutter/RemoteDesktop'
session = bus.call_sync(remote, path, remote, 'CreateSession', None,
                        GLib.VariantType('(o)'), Gio.DBusCallFlags.NONE,
                        3000, None).unpack()[0]

def call(method, argument=None):
    return bus.call_sync(remote, session,
                         'org.gnome.Mutter.RemoteDesktop.Session', method,
                         argument, None, Gio.DBusCallFlags.NONE, 3000, None)

try:
    call('Start')
    def focused():
        trace = open(os.environ['KWIN_TRACE_PATH'], encoding='utf-8', errors='replace').read()
        events = re.findall(r'wl_keyboard#\d+\.(enter|leave)\(', trace)
        return bool(events) and events[-1] == 'enter'

    if not focused():
        size = bus.call_sync('org.gnome.Shell', '/org/gnome/Shell/Introspect',
                             'org.freedesktop.DBus.Properties', 'Get',
                             GLib.Variant('(ss)', ('org.gnome.Shell.Introspect', 'ScreenSize')),
                             None, Gio.DBusCallFlags.NONE, 3000, None).unpack()[0]
        call('NotifyPointerMotionRelative', GLib.Variant('(dd)', (-10000.0, -10000.0)))
        call('NotifyPointerMotionRelative', GLib.Variant('(dd)', (size[0] / 2, size[1] / 2)))
        call('NotifyPointerButton', GLib.Variant('(ib)', (272, True)))
        call('NotifyPointerButton', GLib.Variant('(ib)', (272, False)))
        time.sleep(.25)
    for attempt in range(8):
        if focused():
            break
        call('NotifyKeyboardKeysym', GLib.Variant('(ub)', (0xFFE9, True)))
        call('NotifyKeyboardKeysym', GLib.Variant('(ub)', (0xFF09, True)))
        call('NotifyKeyboardKeysym', GLib.Variant('(ub)', (0xFF09, False)))
        call('NotifyKeyboardKeysym', GLib.Variant('(ub)', (0xFFE9, False)))
        time.sleep(.25)
    if not focused():
        raise RuntimeError('nested KWin never received host keyboard focus')
    for keysym in (0xFF1B, ord('s'), ord('h'), ord('i'), ord(',')):
        call('NotifyKeyboardKeysym', GLib.Variant('(ub)', (keysym, True)))
        call('NotifyKeyboardKeysym', GLib.Variant('(ub)', (keysym, False)))
        time.sleep(.09)
finally:
    call('Stop')
PY
}
inject_after_new_grab() {
    local before=$1 family=$2 now=0
    for _ in {1..80}; do
        now=$(rg -c '<- wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
        [ "${now:-0}" -gt "${before:-0}" ] && break
        sleep 0.1
    done
    [ "${now:-0}" -gt "${before:-0}" ] || {
        echo "$family did not activate a KWin keyboard grab" >&2
        return 1
    }
    inject_keys
}
inject_keys
if wait "$client_pid"; then
    client_pid=
    cat "$base/client.out"
    rg -Fq "committed='是，' expected='是，'" "$base/client.out"
    rg -q 'wl_keyboard#[0-9]+\.key\([^)]*, 31, 1\)' "$base/kwin.err"
    rg -q '<- wl_keyboard@[0-9]+\.key, \([^)]*, 31, 1\)' "$base/kwin.err"
    echo "nested KWin Mutter-key typing passed: $base"
else
    client_pid=
    tail -n 30 -- "$base/client.err" "$base/kwin.err" >&2
    echo "nested KWin failed: $base" >&2
    exit 1
fi
grab_before=$(rg -c '<- wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
panel_before=$(rg -c 'wl_surface@[0-9]+\.attach\(wl_buffer@' "$base/kwin.err" || true)
WAYLAND_DISPLAY=fcitx-kwin-nested GTK_PATH= GTK_IM_MODULE=wayland \
    GDK_BACKEND=wayland FCITX_EXPECT_CONTEXT=wayland \
    FCITX_MANUAL_TEST=1 FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是，' \
    timeout 15s "$base/gtk4-entry" >"$base/gtk4.out" 2>"$base/gtk4.err" &
client_pid=$!
inject_after_new_grab "$grab_before" GTK4
if wait "$client_pid"; then
    client_pid=
    cat "$base/gtk4.out"
    rg -Fq 'GTK4 Wayland Entry: committed 是，' "$base/gtk4.out"
    panel_after=$(rg -c 'wl_surface@[0-9]+\.attach\(wl_buffer@' "$base/kwin.err" || true)
    [ "${panel_after:-0}" -gt "${panel_before:-0}" ]
    echo "nested KWin GTK4 Mutter-key typing and panel buffer passed: $base"
else
    client_pid=
    cat "$base/gtk4.out" "$base/gtk4.err" >&2
    exit 1
fi
grab_before=$(rg -c '<- wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
panel_before=$(rg -c 'wl_surface@[0-9]+\.attach\(wl_buffer@' "$base/kwin.err" || true)
env -u QT_IM_MODULE WAYLAND_DISPLAY=fcitx-kwin-nested QT_IM_MODULES=wayland \
    QT_QPA_PLATFORM=wayland timeout 15s "$base/qt-entry" \
    >"$base/qt.out" 2>"$base/qt.err" &
client_pid=$!
inject_after_new_grab "$grab_before" 'Qt Widgets'
if wait "$client_pid"; then
    client_pid=
    cat "$base/qt.out"
    rg -Fq 'Qt Wayland Entry: committed 是，' "$base/qt.out"
    panel_after=$(rg -c 'wl_surface@[0-9]+\.attach\(wl_buffer@' "$base/kwin.err" || true)
    [ "${panel_after:-0}" -gt "${panel_before:-0}" ]
    echo "nested KWin Qt Widgets Mutter-key typing and panel buffer passed: $base"
else
    client_pid=
    cat "$base/qt.out" "$base/qt.err" >&2
    exit 1
fi
grab_before=$(rg -c '<- wl_keyboard@[0-9]+\.keymap' "$base/kwin.err" || true)
panel_before=$(rg -c 'wl_surface@[0-9]+\.attach\(wl_buffer@' "$base/kwin.err" || true)
WAYLAND_DISPLAY=fcitx-kwin-nested GTK_PATH= GTK_IM_MODULE=wayland \
    GDK_BACKEND=wayland FCITX_EXPECT_CONTEXT=wayland \
    FCITX_MANUAL_TEST=1 FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是，' \
    timeout 15s "$base/gtk3-entry" >"$base/gtk3.out" 2>"$base/gtk3.err" &
client_pid=$!
inject_after_new_grab "$grab_before" GTK3
if wait "$client_pid"; then
    client_pid=
    cat "$base/gtk3.out"
    rg -Fq 'GTK3 Wayland Entry: committed 是，' "$base/gtk3.out"
    panel_after=$(rg -c 'wl_surface@[0-9]+\.attach\(wl_buffer@' "$base/kwin.err" || true)
    [ "${panel_after:-0}" -gt "${panel_before:-0}" ]
    echo "nested KWin GTK3 Mutter-key typing and panel buffer passed: $base"
else
    client_pid=
    cat "$base/gtk3.out" "$base/gtk3.err" >&2
    exit 1
fi
