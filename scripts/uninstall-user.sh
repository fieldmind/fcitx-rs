#!/usr/bin/env bash
# Remove only files created by install-user.sh.
set -euo pipefail
user_root=$(realpath -m "${FCITX_USER_ROOT:-$HOME}")
case "$user_root" in
    /|*:*|*'='*|*'$'*|*'`'*|*'%'*|*'"'*|*'\'*|*[[:cntrl:]]*)
        echo "uninstall-user: unsupported home path: $user_root" >&2; exit 1 ;;
esac
prefix="$user_root/.local/share/fcitx-rs"
config_home="$user_root/.config"
if [ -z "${FCITX_USER_ROOT:-}" ] && [ -n "${XDG_CONFIG_HOME:-}" ]; then
    config_home="$XDG_CONFIG_HOME"
fi
case "$config_home" in
    /*) ;;
    *) echo "uninstall-user: XDG_CONFIG_HOME must be absolute" >&2; exit 1 ;;
esac
dropin="$config_home/environment.d/60-fcitx-rs.conf"
autostart="$config_home/autostart/fcitx-rs.desktop"
tray_autostart="$config_home/autostart/fcitx-rs-tray.desktop"
settings_launcher="$user_root/.local/share/applications/org.fcitx.FcitxSettings.desktop"
kwin_launcher="$user_root/.local/share/applications/org.fcitx.FcitxKWin.desktop"
gnome_extension="$user_root/.local/share/gnome-shell/extensions/indicator@fcitx-rs.local"
marker='fcitx-rs user installation v1'
gtk_setting_path='/org/gnome/desktop/interface/gtk-im-module'
if [ -L "$prefix" ]; then
    echo "uninstall-user: refusing symlink $prefix" >&2
    exit 1
fi
if [ -e "$prefix" ] && [ "$(cat "$prefix/.install-marker" 2>/dev/null)" != "$marker" ]; then
    echo "uninstall-user: refusing unrelated $prefix" >&2
    exit 1
fi
if [ -L "$gnome_extension" ]; then
    echo "uninstall-user: refusing symlink $gnome_extension" >&2
    exit 1
fi
if [ -e "$gnome_extension" ] && \
   [ "$(cat "$gnome_extension/.install-marker" 2>/dev/null)" != "$marker" ]; then
    echo "uninstall-user: refusing unrelated $gnome_extension" >&2
    exit 1
fi
for file in "$dropin" "$autostart" "$tray_autostart" "$settings_launcher" "$kwin_launcher"; do
    if [ -L "$file" ]; then
        echo "uninstall-user: refusing symlink $file" >&2
        exit 1
    fi
    if [ -e "$file" ] && ! head -n 1 "$file" | grep -Fqx "# $marker"; then
        echo "uninstall-user: refusing unrelated $file" >&2
        exit 1
    fi
done
python3 "$(dirname "$0")/clear-kwin-selection.py" \
    "$config_home/kwinrc" "$kwin_launcher" "$user_root"
if [ -z "${FCITX_USER_ROOT:-}" ] && \
   [ "$(cat "$prefix/gnome-indicator.previous-enabled" 2>/dev/null || echo 0)" = 0 ] && \
   command -v gsettings >/dev/null && \
   gsettings list-keys org.gnome.shell 2>/dev/null | grep -qx enabled-extensions && \
   [ "$(gsettings writable org.gnome.shell enabled-extensions)" = true ]; then
    /usr/bin/python3 "$(dirname "$0")/gnome-indicator-setting.py" disable
fi
if [ -z "${FCITX_USER_ROOT:-}" ] && [ -f "$prefix/gtk-im-module.previous" ] && \
   command -v gsettings >/dev/null && command -v dconf >/dev/null && \
   [ "$(gsettings get org.gnome.desktop.interface gtk-im-module)" = "'fcitx-rs'" ]; then
    previous=$(cat "$prefix/gtk-im-module.previous")
    if [ -n "$previous" ]; then
        dconf write "$gtk_setting_path" "$previous"
    else
        dconf reset "$gtk_setting_path"
    fi
fi
runtime="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/fcitx-rs"
if [ -z "${FCITX_USER_ROOT:-}" ] &&
   [ "$(cat "$prefix/.install-marker" 2>/dev/null)" = "$marker" ] &&
   command -v systemctl >/dev/null; then
    systemctl --user stop fcitx-rs-tray.service fcitx-rs-daemon.service >/dev/null 2>&1 || true
fi
if [ -f "$runtime/tray.pid" ]; then
    tray_pid=$(cat "$runtime/tray.pid")
    if [[ $tray_pid =~ ^[0-9]+$ ]] &&
       [ "$(readlink -f "/proc/$tray_pid/exe" 2>/dev/null || true)" = "$prefix/bin/fcitx-tray" ]; then
        kill -TERM "$tray_pid" 2>/dev/null || true
    fi
    rm -f -- "$runtime/tray.pid"
fi
if [ -f "$runtime/socket" ]; then
    socket=$(cat "$runtime/socket")
    case "$socket" in
        "$runtime"/socket_*)
            pid=${socket##*_}
            if [[ $pid =~ ^[0-9]+$ ]] &&
               [ "$(readlink -f "/proc/$pid/exe" 2>/dev/null || true)" = "$prefix/bin/fcitxd" ]; then
                kill -TERM "$pid" 2>/dev/null || true
                for attempt in {1..50}; do
                    [ ! -f "$runtime/socket" ] && break
                    sleep 0.1
                done
                [ ! -f "$runtime/socket" ] || {
                    echo 'uninstall-user: daemon did not remove its socket' >&2
                    exit 1
                }
            fi ;;
    esac
fi
for file in "$dropin" "$autostart" "$tray_autostart" "$settings_launcher" "$kwin_launcher"; do
    [ ! -e "$file" ] || rm -- "$file"
done
[ ! -d "$gnome_extension" ] || rm -r -- "$gnome_extension"
if [ -z "${FCITX_USER_ROOT:-}" ] &&
   [ "$(cat "$prefix/.install-marker" 2>/dev/null)" = "$marker" ] &&
   command -v systemctl >/dev/null; then
    manager_env=$(systemctl --user show-environment 2>/dev/null || true)
    previous_qt_path=$(sed -n 's/^QT_PLUGIN_PATH=//p' "$prefix/manager-env.previous" 2>/dev/null | head -n 1 || true)
    installed_qt_path="$prefix/qt6${previous_qt_path:+:$previous_qt_path}"
    for name in GTK_PATH GTK_IM_MODULE_FILE GTK_IM_MODULE QT_PLUGIN_PATH QT_IM_MODULE QT_IM_MODULES; do
        case "$name" in
            QT_*) [ -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ] || continue ;;
        esac
        current=$(sed -n "s/^$name=//p" <<<"$manager_env" | head -n 1)
        case "$name" in
            GTK_PATH) installed="$prefix/gtk4:$prefix/gtk3" ;;
            GTK_IM_MODULE_FILE) installed="$prefix/gtk3/3.0.0/immodules.cache" ;;
            GTK_IM_MODULE|QT_IM_MODULE) installed=fcitx-rs ;;
            QT_PLUGIN_PATH) installed=$installed_qt_path ;;
            QT_IM_MODULES) installed='fcitx-rs;wayland' ;;
        esac
        # systemctl renders semicolons with Bash's $'...' quoting; compare
        # the known installed value without evaluating shell text.
        if [ "$name" = QT_IM_MODULES ] && [ "$current" = "\$'$installed'" ]; then
            current=$installed
        fi
        # An application or the user may have changed one value since
        # installation. Leave that value alone while removing ours.
        [ "$current" = "$installed" ] || continue
        systemctl --user unset-environment "$name" || true
        if [ -f "$prefix/manager-env.previous" ]; then
            while IFS= read -r assignment; do
                case "$assignment" in
                    "$name"=*) systemctl --user set-environment "$assignment" || true ;;
                esac
            done <"$prefix/manager-env.previous"
        fi
    done
fi
[ ! -e "$prefix" ] || rm -rf -- "$prefix"
if [ -z "${FCITX_USER_ROOT:-}" ] && command -v systemctl >/dev/null; then
    systemctl --user daemon-reload >/dev/null 2>&1 || true
fi
echo "uninstalled: $prefix"
echo 'Restart open applications to unload their old modules; a new desktop session clears inherited module paths.'
