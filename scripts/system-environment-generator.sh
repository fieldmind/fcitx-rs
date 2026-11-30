#!/usr/bin/env bash
# systemd user environment generator: emit paths only after user opt-in.
set -euo pipefail
prefix=${FCITX_SYSTEM_PREFIX:-/usr/lib/fcitx-rs}
config_home=${XDG_CONFIG_HOME:-$HOME/.config}
[ -f "$config_home/fcitx-rs/system-package/enabled" ] || exit 0
[ -x "$prefix/bin/fcitxd" ] || exit 0
printf 'GTK_PATH=%s/gtk4:%s/gtk3\n' "$prefix" "$prefix"
printf 'GTK_IM_MODULE_FILE=%s/gtk3/3.0.0/immodules.cache\n' "$prefix"
printf 'GTK_IM_MODULE=fcitx-rs\n'
if [ -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ]; then
    printf 'QT_PLUGIN_PATH=%s/qt6\n' "$prefix"
    printf 'QT_IM_MODULE=fcitx-rs\n'
    printf 'QT_IM_MODULES="fcitx-rs;wayland"\n'
fi
