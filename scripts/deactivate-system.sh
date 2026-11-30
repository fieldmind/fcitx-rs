#!/usr/bin/env bash
# Undo this user's opt-in without touching another input method choice.
set -euo pipefail
prefix=$(realpath -m "$(dirname "$0")/..")
config_home=${XDG_CONFIG_HOME:-$HOME/.config}
state="$config_home/fcitx-rs/system-package"
[ -f "$state/enabled" ] || exit 0
if [ -f "$state/gtk-im-module.previous" ] && \
   [ "$(gsettings get org.gnome.desktop.interface gtk-im-module)" = "'fcitx-rs'" ]; then
    previous=$(cat "$state/gtk-im-module.previous")
    if [ -n "$previous" ]; then
        dconf write /org/gnome/desktop/interface/gtk-im-module "$previous"
    else
        dconf reset /org/gnome/desktop/interface/gtk-im-module
    fi
fi
if [ -f "$state/indicator.previous-enabled" ] && \
   [ "$(cat "$state/indicator.previous-enabled")" = 0 ]; then
    /usr/bin/python3 "$prefix/scripts/gnome-indicator-setting.py" disable
fi
if command -v systemctl >/dev/null && systemctl --user show-environment >/dev/null 2>&1; then
    for unit in fcitx-rs-tray fcitx-rs-daemon; do
        case "$unit" in
            fcitx-rs-tray) binary=fcitx-tray ;;
            fcitx-rs-daemon) binary=fcitxd ;;
        esac
        pid=$(systemctl --user show -p MainPID --value "$unit.service" 2>/dev/null || true)
        if [[ $pid =~ ^[1-9][0-9]*$ ]] && \
           [ "$(readlink -f "/proc/$pid/exe" 2>/dev/null || true)" = "$prefix/bin/$binary" ]; then
            systemctl --user stop "$unit.service" || true
        fi
    done
    systemctl --user unset-environment GTK_PATH GTK_IM_MODULE GTK_IM_MODULE_FILE \
        QT_PLUGIN_PATH QT_IM_MODULE QT_IM_MODULES
    if [ -f "$state/manager-env.previous" ]; then
        while IFS= read -r assignment; do
            [ -z "$assignment" ] || systemctl --user set-environment "$assignment"
        done <"$state/manager-env.previous"
    fi
fi
runtime=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
if [ -f "$runtime/fcitx-rs/socket" ]; then
    socket=$(cat "$runtime/fcitx-rs/socket")
    case "$socket" in
        "$runtime"/fcitx-rs/socket_*)
            pid=${socket##*_}
            if [[ $pid =~ ^[1-9][0-9]*$ ]] && \
               [ "$(readlink -f "/proc/$pid/exe" 2>/dev/null || true)" = "$prefix/bin/fcitxd" ]; then
                kill -TERM "$pid" 2>/dev/null || true
            fi ;;
    esac
fi
/usr/bin/python3 "$prefix/scripts/system-session-bridge.py" cleanup
rm -f -- "$state/enabled" "$state/manager-env.previous" \
    "$state/gtk-im-module.previous" "$state/indicator.previous-enabled"
echo 'fcitx-rs system package disabled for this user'
