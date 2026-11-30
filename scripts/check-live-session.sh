#!/usr/bin/env bash
# Check the active GNOME Wayland session after scripts/install-user.sh.
# --fresh-login requires a new local Wayland login after autostart registration.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
    '') check_shell_qt_env=1; check_fresh_login=0 ;;
    --current) check_shell_qt_env=0; check_fresh_login=0 ;;
    --fresh-login) check_shell_qt_env=1; check_fresh_login=1 ;;
    *) echo 'usage: check-live-session.sh [--current|--fresh-login]' >&2; exit 2 ;;
esac
if [ -f "$HOME/.local/share/fcitx-rs/.install-marker" ]; then
    prefix="$HOME/.local/share/fcitx-rs"
    install_mode=user
    settings_launcher="$HOME/.local/share/applications/org.fcitx.FcitxSettings.desktop"
    autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/fcitx-rs.desktop"
    indicator_marker="$HOME/.local/share/gnome-shell/extensions/indicator@fcitx-rs.local/.install-marker"
else
    prefix=/usr/lib/fcitx-rs
    install_mode=system
    settings_launcher=/usr/share/applications/org.fcitx.FcitxSettings.desktop
    autostart=/etc/xdg/autostart/fcitx-rs.desktop
    indicator_marker="$prefix/.install-marker"
fi
expected_path="$prefix/gtk4:$prefix/gtk3"
expected_cache="$prefix/gtk3/3.0.0/immodules.cache"
fail() { echo "check-live-session: $*" >&2; exit 1; }
case ":${XDG_CURRENT_DESKTOP:-}:" in
    *:GNOME:*) ;;
    *) fail 'GNOME desktop required' ;;
esac
[ "${XDG_SESSION_TYPE:-}" = wayland ] || fail 'Wayland login required'
if [ "$check_fresh_login" = 1 ]; then
    [ -f "$autostart" ] || fail 'daemon login autostart entry is missing'
    registered_at=$(stat -c %Y "$autostart")
    fresh_session=
    while read -r session_id _; do
        [ -n "$session_id" ] || continue
        properties=$(loginctl show-session "$session_id" \
            -p User -p Active -p Remote -p Seat -p Type -p Timestamp 2>/dev/null) || continue
        grep -Fqx "User=$(id -u)" <<<"$properties" || continue
        grep -Fqx 'Active=yes' <<<"$properties" || continue
        grep -Fqx 'Remote=no' <<<"$properties" || continue
        grep -Eq '^Seat=seat[0-9]+$' <<<"$properties" || continue
        grep -Fqx 'Type=wayland' <<<"$properties" || continue
        login_timestamp=$(sed -n 's/^Timestamp=//p' <<<"$properties")
        login_at=$(date -d "$login_timestamp" +%s 2>/dev/null) || continue
        if [ "$login_at" -gt "$registered_at" ]; then
            fresh_session=$session_id
            break
        fi
    done < <(loginctl list-sessions --no-legend)
    [ -n "$fresh_session" ] || \
        fail 'no active local Wayland login began after fcitx-rs autostart was installed'
fi
expected_marker="fcitx-rs $install_mode installation v1"
[ "$(cat "$prefix/.install-marker" 2>/dev/null)" = "$expected_marker" ] || \
    fail 'release is not installed'
[ "$install_mode" = user ] || \
    [ -f "${XDG_CONFIG_HOME:-$HOME/.config}/fcitx-rs/system-package/enabled" ] || \
    fail 'system package is not enabled for this user'
[ -x "$prefix/bin/fcitxd" ] || fail 'installed daemon is missing'
[ -x "$prefix/bin/fcitx-settings" ] || fail 'installed settings window is missing'
[ -f "$settings_launcher" ] || \
    fail 'settings desktop launcher is missing'
[ -s "$expected_cache" ] || fail 'installed GTK3 module cache is missing'
[ -f "$prefix/gtk4/4.0.0/linux/immodules/libfcitx_gtk4.so" ] || fail 'GTK4 module is missing'
[ -f "$prefix/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" ] || fail 'GTK3 module is missing'
[ "$(gsettings get org.gnome.desktop.interface gtk-im-module)" = "'fcitx-rs'" ] || \
    fail 'GNOME gtk-im-module does not select fcitx-rs'
manager_env=$(systemctl --user show-environment) || fail 'systemd user manager is unavailable'
grep -Fqx "GTK_PATH=$expected_path" <<<"$manager_env" || fail 'user manager has stale GTK_PATH'
grep -Fqx "GTK_IM_MODULE_FILE=$expected_cache" <<<"$manager_env" || \
    fail 'user manager has stale GTK_IM_MODULE_FILE'
manager_gtk_module=$(sed -n 's/^GTK_IM_MODULE=//p' <<<"$manager_env" | head -n 1)
[ -z "$manager_gtk_module" ] || [ "$manager_gtk_module" = fcitx-rs ] || \
    fail "user manager selects another GTK input module: $manager_gtk_module"
if [ -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ]; then
    [ -f "$prefix/qt6/platforminputcontexts/libfcitx_qt6.so" ] || \
        fail 'installed Qt Rust bridge is missing'
    busctl --user --json=short get-property org.freedesktop.systemd1 \
        /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager Environment | \
        python3 -c 'import json, sys
environment = dict(item.split("=", 1) for item in json.load(sys.stdin)["data"])
prefix = sys.argv[1]
assert environment.get("QT_IM_MODULES") == "fcitx-rs;wayland"
assert prefix in environment.get("QT_PLUGIN_PATH", "").split(":")' \
        "$prefix/qt6" || fail 'user manager did not register installed Qt plugin'
fi
shell_pid=$(busctl --user list | awk '$1 == "org.gnome.Shell" {print $2}')
[[ $shell_pid =~ ^[0-9]+$ ]] || fail 'GNOME Shell process not found on the user bus'
shell_env=$(tr '\0' '\n' <"/proc/$shell_pid/environ")
if [ "$install_mode" = user ] || [ "$check_fresh_login" = 1 ]; then
    grep -Fqx "GTK_PATH=$expected_path" <<<"$shell_env" || fail 'GNOME Shell has stale GTK_PATH'
    grep -Fqx "GTK_IM_MODULE_FILE=$expected_cache" <<<"$shell_env" || \
        fail 'GNOME Shell has stale GTK_IM_MODULE_FILE'
fi
if [ "$check_shell_qt_env" = 1 ] && \
   [ -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ]; then
    shell_qt_path=$(sed -n 's/^QT_PLUGIN_PATH=//p' <<<"$shell_env" | head -n 1)
    case ":$shell_qt_path:" in
        *":$prefix/qt6:"*) ;;
        *) fail 'GNOME Shell has stale QT_PLUGIN_PATH' ;;
    esac
    grep -Fqx 'QT_IM_MODULES=fcitx-rs;wayland' <<<"$shell_env" || \
        fail 'GNOME Shell has stale QT_IM_MODULES'
    grep -Fqx 'QT_IM_MODULE=fcitx-rs' <<<"$shell_env" || \
        fail 'GNOME Shell has stale QT_IM_MODULE'
fi
pointer="${XDG_RUNTIME_DIR:?}/fcitx-rs/socket"
[ -f "$pointer" ] || fail 'daemon autostart did not publish a socket'
socket=$(cat "$pointer")
[ -S "$socket" ] || fail 'published daemon socket is absent'
daemon_pid=${socket##*_}
[[ $daemon_pid =~ ^[0-9]+$ ]] || fail 'published daemon PID is invalid'
[ "$(readlink -f "/proc/$daemon_pid/exe" 2>/dev/null)" = "$prefix/bin/fcitxd" ] || \
    fail 'live daemon is not the installed release binary'
python3 - "$socket" <<'PY' || fail 'installed daemon speaks the wrong IPC schema'
import json
import socket
import sys
connection = socket.socket(socket.AF_UNIX)
connection.settimeout(2)
connection.connect(sys.argv[1])
with connection.makefile('r', encoding='utf-8') as reader:
    assert json.loads(reader.readline())['version'] == 11
PY
indicator=
for attempt in {1..50}; do
    tray_pid=$(systemctl --user show -p MainPID --value fcitx-rs-tray.service)
    if [[ $tray_pid =~ ^[1-9][0-9]*$ ]] &&
       [ "$(readlink -f "/proc/$tray_pid/exe" 2>/dev/null)" = "$prefix/bin/fcitx-tray" ]; then
        host=$(busctl --user get-property org.kde.StatusNotifierWatcher \
            /StatusNotifierWatcher org.kde.StatusNotifierWatcher \
            IsStatusNotifierHostRegistered 2>/dev/null || true)
        items=$(busctl --user get-property org.kde.StatusNotifierWatcher \
            /StatusNotifierWatcher org.kde.StatusNotifierWatcher \
            RegisteredStatusNotifierItems 2>/dev/null || true)
        if [ "$host" = 'b true' ] &&
           grep -Fq "org.kde.StatusNotifierItem-$tray_pid-" <<<"$items"; then
            indicator=tray
            break
        fi
    fi
    sleep 0.1
done
if [ -z "$indicator" ] &&
   [ "$(cat "$indicator_marker" 2>/dev/null)" = "$expected_marker" ] &&
   gnome-extensions info indicator@fcitx-rs.local 2>/dev/null | grep -Fq 'State: ACTIVE'; then
    indicator=gnome-shell
fi
[ -n "$indicator" ] || fail 'neither a hosted Rust tray item nor an active GNOME Shell indicator was found'
if [ "$check_fresh_login" = 1 ] && [ "$indicator" != tray ]; then
    host=$(busctl --user get-property org.kde.StatusNotifierWatcher \
        /StatusNotifierWatcher org.kde.StatusNotifierWatcher \
        IsStatusNotifierHostRegistered 2>/dev/null || true)
    [ "$host" != 'b true' ] || \
        fail 'tray did not register with the available status notifier host after login'
fi
mkdir -p target/tmp/live-session
cc tests/gtk4-abi-smoke.c -o target/tmp/live-session/gtk4-abi \
    $(pkg-config --cflags --libs gtk4)
cc tests/gtk3-abi-smoke.c -o target/tmp/live-session/gtk3-abi \
    $(pkg-config --cflags --libs gtk+-3.0)
env -u GTK_IM_MODULE GTK_PATH="$expected_path" GTK_IM_MODULE_FILE="$expected_cache" \
    GDK_BACKEND=wayland target/tmp/live-session/gtk4-abi
env -u GTK_IM_MODULE GTK_PATH="$expected_path" GTK_IM_MODULE_FILE="$expected_cache" \
    GDK_BACKEND=wayland target/tmp/live-session/gtk3-abi
echo "live GNOME Wayland session uses installed fcitx-rs modules and daemon; indicator=$indicator; shell-qt-env-check=$check_shell_qt_env"
