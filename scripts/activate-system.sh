#!/usr/bin/env bash
# Enable a system package for this user and start it in the current session.
set -euo pipefail
prefix=$(realpath -m "$(dirname "$0")/..")
config_home=${XDG_CONFIG_HOME:-$HOME/.config}
state="$config_home/fcitx-rs/system-package"
enabled="$state/enabled"
if [ "${1:-}" = --autostart ]; then
    [ -f "$enabled" ] || exit 0
elif [ "$#" -ne 0 ]; then
    echo 'usage: activate-system.sh [--autostart]' >&2
    exit 2
fi
[ -x "$prefix/bin/fcitxd" ] || { echo 'fcitx-rs system package is incomplete' >&2; exit 1; }
if [ -f "$HOME/.local/share/fcitx-rs/.install-marker" ]; then
    echo 'A user-local fcitx-rs installation already exists; remove it before enabling the system package.' >&2
    exit 1
fi
mkdir -p "$state"
chmod 700 "$state"
new_enable=0
if [ ! -f "$enabled" ]; then
    new_enable=1
    if command -v systemctl >/dev/null && systemctl --user show-environment >/dev/null 2>&1; then
        systemctl --user show-environment | \
            grep -E '^(GTK_PATH|GTK_IM_MODULE|GTK_IM_MODULE_FILE|QT_PLUGIN_PATH|QT_IM_MODULE|QT_IM_MODULES)=' \
            >"$state/manager-env.previous" || true
        chmod 600 "$state/manager-env.previous"
    fi
    if [[ ":${XDG_CURRENT_DESKTOP:-}:" == *:GNOME:* ]] && \
       command -v dconf >/dev/null && command -v gsettings >/dev/null; then
        dconf read /org/gnome/desktop/interface/gtk-im-module \
            >"$state/gtk-im-module.previous"
        /usr/bin/python3 "$prefix/scripts/gnome-indicator-setting.py" is-enabled \
            >"$state/indicator.previous-enabled"
    fi
    touch "$enabled"
fi
if [[ ":${XDG_CURRENT_DESKTOP:-}:" == *:GNOME:* ]] && \
   [ -f "$state/gtk-im-module.previous" ]; then
    gsettings set org.gnome.desktop.interface gtk-im-module 'fcitx-rs'
    /usr/bin/python3 "$prefix/scripts/gnome-indicator-setting.py" enable
fi
if ! /usr/bin/python3 "$prefix/scripts/system-session-bridge.py" reconcile; then
    if [ "$new_enable" = 1 ]; then
        "$prefix/scripts/deactivate-system.sh" || true
    fi
    exit 1
fi
if ! FCITX_INSTALL_PREFIX="$prefix" \
     FCITX_MANAGER_ENV_PREVIOUS="$state/manager-env.previous" \
     "$prefix/scripts/activate-user.sh"; then
    if [ "$new_enable" = 1 ]; then
        "$prefix/scripts/deactivate-system.sh" || true
    fi
    exit 1
fi
