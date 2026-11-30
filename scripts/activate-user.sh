#!/usr/bin/env bash
# Activate the user installation in the current session without a relogin.
set -euo pipefail
user_root=$(realpath -m "${FCITX_USER_ROOT:-$HOME}")
prefix="$user_root/.local/share/fcitx-rs"
marker='fcitx-rs user installation v1'
if [ -n "${FCITX_INSTALL_PREFIX:-}" ]; then
    prefix=$(realpath -m "$FCITX_INSTALL_PREFIX")
    marker='fcitx-rs system installation v1'
fi
manager_env_previous=${FCITX_MANAGER_ENV_PREVIOUS:-$prefix/manager-env.previous}
[ "$(cat "$prefix/.install-marker" 2>/dev/null)" = "$marker" ] || {
    echo 'activate-user: user installation is missing' >&2
    exit 1
}
[ -x "$prefix/bin/fcitxd" ] || {
    echo 'activate-user: installed daemon is missing' >&2
    exit 1
}
runtime="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
[ -d "$runtime" ] || { echo "activate-user: runtime directory missing: $runtime" >&2; exit 1; }
user_systemd=0
if [ -z "${FCITX_USER_ROOT:-}" ] && command -v systemctl >/dev/null &&
   command -v systemd-run >/dev/null &&
   systemctl --user show-environment >/dev/null 2>&1; then
    user_systemd=1
fi
start_tray() {
    [ -z "${FCITX_USER_ROOT:-}" ] || return 0
    [ -x "$prefix/bin/fcitx-tray" ] || return 0
    if [ "$user_systemd" = 1 ]; then
        local unit_pid unit_executable
        unit_pid=$(systemctl --user show -p MainPID --value fcitx-rs-tray.service 2>/dev/null || true)
        if [[ $unit_pid =~ ^[1-9][0-9]*$ ]]; then
            unit_executable=$(readlink "/proc/$unit_pid/exe" 2>/dev/null || true)
            if [ "$unit_executable" = "$prefix/bin/fcitx-tray" ] &&
               cmp -s "/proc/$unit_pid/exe" "$prefix/bin/fcitx-tray" &&
               busctl --user list --no-pager 2>/dev/null | \
                   grep -F "org.kde.StatusNotifierItem-$unit_pid-" >/dev/null; then
                return 0
            fi
        fi
        systemctl --user stop fcitx-rs-tray.service >/dev/null 2>&1 || true
        # A desktop autostart from an earlier login can own the tray lock
        # outside the transient systemd unit after an in-place upgrade.
        for proc_dir in /proc/[0-9]*; do
            [ -r "$proc_dir/cmdline" ] || continue
            IFS= read -r -d '' tray_command <"$proc_dir/cmdline" || true
            [ "$tray_command" = "$prefix/bin/fcitx-tray" ] || continue
            tray_executable=$(readlink "$proc_dir/exe" 2>/dev/null || true)
            case "$tray_executable" in
                "$prefix/bin/fcitx-tray"|"$prefix/bin/fcitx-tray (deleted)"|\
                "$user_root"/.local/share/.fcitx-rs.backup.*/prefix/bin/fcitx-tray|\
                "$user_root"/.local/share/.fcitx-rs.backup.*/prefix/bin/fcitx-tray\ \(deleted\))
                    tray_pid=${proc_dir##*/}
                    kill -TERM "$tray_pid" 2>/dev/null || true
                    for attempt in {1..20}; do
                        kill -0 "$tray_pid" 2>/dev/null || break
                        sleep 0.05
                    done ;;
            esac
        done
        systemd-run --user --unit=fcitx-rs-tray --collect \
            "$prefix/bin/fcitx-tray" >/dev/null
        return 0
    fi
    [ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ] || return 0
    local pid executable
    if [ -f "$runtime/fcitx-rs/tray.pid" ]; then
        pid=$(cat "$runtime/fcitx-rs/tray.pid")
        if [[ $pid =~ ^[0-9]+$ ]] && kill -0 "$pid" 2>/dev/null; then
            executable=$(readlink "/proc/$pid/exe" 2>/dev/null || true)
            executable=${executable% (deleted)}
            if [ "$executable" = "$prefix/bin/fcitx-tray" ] &&
               cmp -s "/proc/$pid/exe" "$prefix/bin/fcitx-tray"; then
                return 0
            fi
            case "$executable" in
                "$prefix/bin/fcitx-tray"|"$user_root"/.local/share/.fcitx-rs.backup.*/prefix/bin/fcitx-tray)
                    kill -TERM "$pid" 2>/dev/null || true ;;
            esac
        fi
    fi
    nohup "$prefix/bin/fcitx-tray" >"$state_home/fcitx-rs/tray.log" 2>&1 </dev/null &
    echo "$!" >"$runtime/fcitx-rs/tray.pid"
}
if [ "$user_systemd" = 1 ]; then
    systemctl --user set-environment \
        "GTK_PATH=$prefix/gtk4:$prefix/gtk3" \
        "GTK_IM_MODULE_FILE=$prefix/gtk3/3.0.0/immodules.cache"
    if [[ ":${XDG_CURRENT_DESKTOP:-}:" == *:GNOME:* ]]; then
        systemctl --user set-environment 'GTK_IM_MODULE=fcitx-rs'
    elif systemctl --user show-environment | grep -Fqx 'GTK_IM_MODULE=fcitx-rs'; then
        systemctl --user unset-environment GTK_IM_MODULE
    fi
    if [ -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ]; then
        previous_qt_plugin_path=$(sed -n 's/^QT_PLUGIN_PATH=//p' "$manager_env_previous" 2>/dev/null | head -n 1 || true)
        qt_plugin_path="$prefix/qt6${previous_qt_plugin_path:+:$previous_qt_plugin_path}"
        systemctl --user set-environment \
            "QT_PLUGIN_PATH=$qt_plugin_path" \
            'QT_IM_MODULES=fcitx-rs;wayland' \
            'QT_IM_MODULE=fcitx-rs'
    elif systemctl --user show-environment | grep -Eq "^QT_PLUGIN_PATH=$prefix/qt6(:|$)"; then
        systemctl --user unset-environment QT_PLUGIN_PATH QT_IM_MODULE QT_IM_MODULES
        while IFS= read -r assignment; do
            case "$assignment" in
                QT_PLUGIN_PATH=*|QT_IM_MODULE=*|QT_IM_MODULES=*)
                    systemctl --user set-environment "$assignment" ;;
            esac
        done <"$manager_env_previous"
    fi
fi
pointer="$runtime/fcitx-rs/socket"
if [ -f "$pointer" ]; then
    socket=$(cat "$pointer")
    case "$socket" in
        "$runtime"/fcitx-rs/socket_*) ;;
        *) echo 'activate-user: refusing unexpected daemon socket path' >&2; exit 1 ;;
    esac
    old_pid=${socket##*_}
    [[ $old_pid =~ ^[0-9]+$ ]] || { echo 'activate-user: invalid daemon PID' >&2; exit 1; }
    if kill -0 "$old_pid" 2>/dev/null; then
        executable_link=$(readlink "/proc/$old_pid/exe" 2>/dev/null || true)
        executable=${executable_link% (deleted)}
        case "$executable" in
            "$prefix/bin/fcitxd"|"$user_root"/.local/share/.fcitx-rs.backup.*/prefix/bin/fcitxd) ;;
            *) echo "activate-user: another daemon owns the socket: $executable" >&2; exit 1 ;;
        esac
        if [ "$executable_link" = "$prefix/bin/fcitxd" ] &&
           cmp -s "/proc/$old_pid/exe" "$prefix/bin/fcitxd"; then
            state_home="${XDG_STATE_HOME:-$user_root/.local/state}"
            mkdir -p "$state_home/fcitx-rs"
            start_tray
            echo "already active: $prefix/bin/fcitxd (PID $old_pid)"
            exit 0
        fi
        kill -TERM "$old_pid"
        for attempt in {1..50}; do
            [ ! -f "$pointer" ] && break
            sleep 0.1
        done
        [ ! -f "$pointer" ] || { echo 'activate-user: old daemon did not stop' >&2; exit 1; }
    fi
fi
state_home="${XDG_STATE_HOME:-$user_root/.local/state}"
mkdir -p "$state_home/fcitx-rs"
if [ "$user_systemd" = 1 ]; then
    systemctl --user stop fcitx-rs-daemon.service >/dev/null 2>&1 || true
    systemd-run --user --unit=fcitx-rs-daemon --collect \
        --property=Restart=on-failure --property=RestartSec=1s \
        "$prefix/bin/fcitxd" run >/dev/null
    start_pid=0
else
    nohup "$prefix/bin/fcitxd" run >"$state_home/fcitx-rs/daemon.log" 2>&1 </dev/null &
    start_pid=$!
fi
for attempt in {1..50}; do
    if [ "$start_pid" = 0 ]; then
        start_pid=$(systemctl --user show -p MainPID --value fcitx-rs-daemon.service 2>/dev/null || true)
        [ -n "$start_pid" ] || start_pid=0
    fi
    if [ -f "$pointer" ]; then
        socket=$(cat "$pointer")
        if [ -S "$socket" ] && [ "${socket##*_}" = "$start_pid" ]; then
            start_tray
            echo "active: $prefix/bin/fcitxd (PID $start_pid)"
            exit 0
        fi
    fi
    if [ "$start_pid" != 0 ]; then kill -0 "$start_pid" 2>/dev/null || break; fi
    sleep 0.1
done
if [ "$user_systemd" = 1 ] && command -v journalctl >/dev/null; then
    journalctl --user -u fcitx-rs-daemon.service -n 20 --no-pager >&2 || true
else
    cat "$state_home/fcitx-rs/daemon.log" >&2
fi
echo 'activate-user: daemon did not publish its socket' >&2
exit 1
