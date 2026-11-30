#!/usr/bin/env bash
# Install release artifacts and session registration under one user's home.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo_target_dir=$(realpath -m "${CARGO_TARGET_DIR:-target}")
cargo_release_dir="$cargo_target_dir/release"
user_root=$(realpath -m "${FCITX_USER_ROOT:-$HOME}")
case "$user_root" in
    /|*:*|*'='*|*'$'*|*'`'*|*'%'*|*'"'*|*'\'*|*[[:cntrl:]]*)
        echo "install-user: unsupported home path: $user_root" >&2; exit 1 ;;
esac
prefix="$user_root/.local/share/fcitx-rs"
config_home="$user_root/.config"
if [ -z "${FCITX_USER_ROOT:-}" ] && [ -n "${XDG_CONFIG_HOME:-}" ]; then
    config_home="$XDG_CONFIG_HOME"
fi
case "$config_home" in
    /*) ;;
    *) echo "install-user: XDG_CONFIG_HOME must be absolute" >&2; exit 1 ;;
esac
dropin="$config_home/environment.d/60-fcitx-rs.conf"
autostart="$config_home/autostart/fcitx-rs.desktop"
tray_autostart="$config_home/autostart/fcitx-rs-tray.desktop"
settings_launcher="$user_root/.local/share/applications/org.fcitx.FcitxSettings.desktop"
kwin_launcher="$user_root/.local/share/applications/org.fcitx.FcitxKWin.desktop"
gnome_extension="$user_root/.local/share/gnome-shell/extensions/indicator@fcitx-rs.local"
marker='fcitx-rs user installation v1'
gtk_setting_path='/org/gnome/desktop/interface/gtk-im-module'
manager_snapshot() {
    busctl --user --json=short get-property org.freedesktop.systemd1 \
        /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager Environment | \
        python3 -c 'import json, sys
names = set(sys.argv[1:])
for assignment in json.load(sys.stdin)["data"]:
    name, _, _ = assignment.partition("=")
    if name in names and "\n" not in assignment:
        print(assignment)' "$@"
}
manage_gtk_setting=0
manage_gnome_extension=0
user_systemd=0
if [ -z "${FCITX_USER_ROOT:-}" ] && command -v systemctl >/dev/null &&
   command -v systemd-run >/dev/null &&
   systemctl --user show-environment >/dev/null 2>&1; then
    user_systemd=1
fi
on_gnome_desktop=0
case ":${XDG_CURRENT_DESKTOP:-}:" in
    *:GNOME:*) on_gnome_desktop=1 ;;
esac
if [ "$on_gnome_desktop" = 1 ] && [ -z "${FCITX_USER_ROOT:-}" ] && \
   command -v gsettings >/dev/null && \
   command -v dconf >/dev/null && \
   gsettings list-keys org.gnome.desktop.interface 2>/dev/null | grep -qx gtk-im-module && \
   [ "$(gsettings writable org.gnome.desktop.interface gtk-im-module)" = true ]; then
    manage_gtk_setting=1
fi
if [ "$on_gnome_desktop" = 1 ] && [ -z "${FCITX_USER_ROOT:-}" ] && \
   command -v gsettings >/dev/null && \
   gsettings list-keys org.gnome.shell 2>/dev/null | grep -qx enabled-extensions && \
   [ "$(gsettings writable org.gnome.shell enabled-extensions)" = true ]; then
    manage_gnome_extension=1
fi
for file in "$dropin" "$autostart" "$tray_autostart" "$settings_launcher" "$kwin_launcher"; do
    if [ -L "$file" ]; then
        echo "install-user: refusing symlink $file" >&2
        exit 1
    fi
    if [ -e "$file" ] && ! head -n 1 "$file" | grep -Fqx "# $marker"; then
        echo "install-user: refusing to replace unrelated $file" >&2
        exit 1
    fi
done
if [ -f "$kwin_launcher" ] && \
   /usr/bin/python3 scripts/clear-kwin-selection.py --selected \
    "$config_home/kwinrc" "$kwin_launcher" "$user_root"; then
    echo 'install-user: deselect the previous experimental KWin input method before upgrading' >&2
    exit 1
fi
if [ -L "$prefix" ]; then
    echo "install-user: refusing symlink $prefix" >&2
    exit 1
fi
if [ -e "$prefix" ] && [ "$(cat "$prefix/.install-marker" 2>/dev/null)" != "$marker" ]; then
    echo "install-user: refusing to replace unrelated $prefix" >&2
    exit 1
fi
if [ -L "$gnome_extension" ]; then
    echo "install-user: refusing symlink $gnome_extension" >&2
    exit 1
fi
if [ -e "$gnome_extension" ] && \
   [ "$(cat "$gnome_extension/.install-marker" 2>/dev/null)" != "$marker" ]; then
    echo "install-user: refusing unrelated $gnome_extension" >&2
    exit 1
fi
query="${FCITX_GTK3_QUERY:-$(command -v gtk-query-immodules-3.0 || true)}"
if [ -z "$query" ]; then
    query=$(find /usr/lib -type f -name gtk-query-immodules-3.0 -print -quit 2>/dev/null)
fi
[ -n "$query" ] || { echo 'install-user: gtk-query-immodules-3.0 is required' >&2; exit 1; }
cargo build --release --locked -p fcitx-daemon -p fcitx-tray -p fcitx-settings -p fcitx-gtk3 -p fcitx-gtk4
mkdir -p "$user_root/.local/share" "$(dirname "$dropin")" \
    "$(dirname "$autostart")" "$(dirname "$settings_launcher")" \
    "$(dirname "$gnome_extension")"
stage=$(mktemp -d "$user_root/.local/share/.fcitx-rs.stage.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
backup=$(mktemp -d "$user_root/.local/share/.fcitx-rs.backup.XXXXXX")
swap_started=0
gnome_enabled_before=
if [ "$manage_gnome_extension" = 1 ]; then
    gnome_enabled_before=$(/usr/bin/python3 scripts/gnome-indicator-setting.py is-enabled)
fi
rollback_install() {
    status=$?
    trap - EXIT
    if [ "$status" -ne 0 ] && [ "$swap_started" = 1 ]; then
        if [ "$manage_gnome_extension" = 1 ]; then
            if [ "$gnome_enabled_before" = 1 ]; then
                /usr/bin/python3 scripts/gnome-indicator-setting.py enable || true
            else
                /usr/bin/python3 scripts/gnome-indicator-setting.py disable || true
            fi
        fi
        if [ "$user_systemd" = 1 ]; then
            systemctl --user stop fcitx-rs-tray.service fcitx-rs-daemon.service \
                >/dev/null 2>&1 || true
        fi
        if [ "$manage_gtk_setting" = 1 ] && [ ! -d "$backup/prefix" ] && \
           [ "$(gsettings get org.gnome.desktop.interface gtk-im-module)" = "'fcitx-rs'" ]; then
            previous=$(cat "$prefix/gtk-im-module.previous")
            if [ -n "$previous" ]; then
                dconf write "$gtk_setting_path" "$previous" || true
            else
                dconf reset "$gtk_setting_path" || true
            fi
        fi
        if [ "$user_systemd" = 1 ] && [ ! -d "$backup/prefix" ]; then
            systemctl --user unset-environment GTK_PATH GTK_IM_MODULE GTK_IM_MODULE_FILE QT_PLUGIN_PATH QT_IM_MODULE QT_IM_MODULES || true
            while IFS= read -r assignment; do
                [ -z "$assignment" ] || systemctl --user set-environment "$assignment" || true
            done <"$prefix/manager-env.previous"
        fi
        rm -rf -- "$prefix"
        [ ! -d "$backup/prefix" ] || mv -- "$backup/prefix" "$prefix"
        if [ -d "$gnome_extension" ]; then
            rm -r -- "$gnome_extension"
        fi
        [ ! -d "$backup/gnome_extension" ] || \
            mv -- "$backup/gnome_extension" "$gnome_extension"
        for name in dropin autostart tray_autostart settings_launcher kwin_launcher; do
            case "$name" in
                dropin) file=$dropin ;;
                autostart) file=$autostart ;;
                tray_autostart) file=$tray_autostart ;;
                settings_launcher) file=$settings_launcher ;;
                kwin_launcher) file=$kwin_launcher ;;
            esac
            if [ -f "$backup/$name" ]; then
                rm -f -- "$file"
                cp -p -- "$backup/$name" "$file"
            else
                rm -f -- "$file"
            fi
        done
        if [ -d "$prefix" ] && [ -z "${FCITX_USER_ROOT:-}" ]; then
            scripts/activate-user.sh >/dev/null 2>&1 || true
        fi
    fi
    rm -rf -- "$stage" "$backup"
    exit "$status"
}
trap rollback_install EXIT
mkdir -p "$stage/bin" "$stage/gtk3/3.0.0/linux/immodules" \
    "$stage/gtk4/4.0.0/linux/immodules" "$stage/dict" "$stage/docs" \
    "$stage/scripts" "$stage/crates/fcitx-core/src"
install -m 644 LICENSE "$stage/LICENSE"
install -m 644 assets/fonts/COPYRIGHT.debian "$stage/docs/font-copyright"
install -m 644 dict/PROVENANCE.md dict/EXTRA-PROVENANCE.md \
    dict/AOSP-PinyinIME-NOTICE dict/checksums.txt dict/pinyin_table.txt \
    dict/phrase.txt dict/pinyin_table.txt.bz2 dict/phrase.txt.bz2 \
    dict/aosp-pinyin-raw.txt.bz2 dict/wubi-large-raw.txt.bz2 "$stage/dict/"
install -m 644 docs/LICENSING.md "$stage/docs/LICENSING.md"
install -m 644 docs/THIRD-PARTY-RUST.md "$stage/docs/THIRD-PARTY-RUST.md"
install -m 644 crates/fcitx-core/src/dictionary.txt \
    crates/fcitx-core/src/dictionary-aosp.txt \
    crates/fcitx-core/src/dictionary-wubi.txt "$stage/crates/fcitx-core/src/"
ln -s ../crates/fcitx-core/src/dictionary-aosp.txt \
    "$stage/dict/dictionary-aosp.txt"
ln -s ../crates/fcitx-core/src/dictionary-wubi.txt \
    "$stage/dict/dictionary-wubi.txt"
install -m 755 scripts/activate-user.sh scripts/build-dictionary.sh \
    scripts/build-extra-dictionaries.py scripts/check-dictionary.sh "$stage/scripts/"
cp -a gnome-shell/indicator@fcitx-rs.local "$stage/gnome-extension"
printf '%s\n' "$marker" >"$stage/gnome-extension/.install-marker"
qt_built=0
qt_omission='Qt6Gui development files are unavailable'
if [ -n "${FCITX_QT6_PREBUILT:-}" ]; then
    qt_prebuilt=$(realpath -e "$FCITX_QT6_PREBUILT")
    test -f "$qt_prebuilt/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so"
    test -f "$qt_prebuilt/platforminputcontexts/libfcitx_qt6.so"
    test -f "$qt_prebuilt/qt-version"
    scripts/check-qt6-prebuilt.sh "$qt_prebuilt"
    if [ -f "$prefix/qt6/qt-version" ]; then
        [ "$(cat "$qt_prebuilt/qt-version")" = "$(cat "$prefix/qt6/qt-version")" ] || {
            echo 'install-user: prebuilt Qt module version differs from the installed module' >&2
            exit 1
        }
    fi
    mkdir -p "$stage/qt6"
    cp -a "$qt_prebuilt/platforminputcontexts" "$stage/qt6/"
    install -m 644 "$qt_prebuilt/qt-version" "$stage/qt6/qt-version"
    install -m 644 "$qt_prebuilt/source-sha256" "$stage/qt6/source-sha256"
    qt_built=1
elif [ -n "${QT6_ROOT:-}" ]; then
    QT6_PLUGIN_OUT="$stage/qt6" scripts/build-qt6-plugin.sh
    qt_built=1
elif pkg-config --exists Qt6Gui 2>/dev/null; then
    qt_include=$(pkg-config --variable=includedir Qt6Gui)
    qt_version=$(pkg-config --modversion Qt6Gui)
    if [ -f "$qt_include/QtGui/$qt_version/QtGui/qpa/qplatforminputcontext.h" ]; then
        QT6_PLUGIN_OUT="$stage/qt6" scripts/build-qt6-plugin.sh
        qt_built=1
    else
        qt_omission="matching Qt 6 private headers for $qt_version are unavailable"
    fi
fi
if [ "$qt_built" = 0 ] && \
   [ -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ]; then
    echo "install-user: refusing to remove the installed Qt module: $qt_omission" >&2
    echo 'install-user: provide matching Qt development files before upgrading' >&2
    exit 1
fi
install -m 755 "$cargo_release_dir/fcitxd" "$stage/bin/fcitxd"
install -m 755 "$cargo_release_dir/fcitx-tray" "$stage/bin/fcitx-tray"
install -m 755 "$cargo_release_dir/fcitx-settings" "$stage/bin/fcitx-settings"
install -m 644 "$cargo_release_dir/libfcitx_gtk3.so" \
    "$stage/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so"
install -m 644 "$cargo_release_dir/libfcitx_gtk4.so" \
    "$stage/gtk4/4.0.0/linux/immodules/libfcitx_gtk4.so"
printf '%s\n' "$marker" >"$stage/.install-marker"
if [ -f "$prefix/gnome-indicator.previous-enabled" ]; then
    cp "$prefix/gnome-indicator.previous-enabled" \
        "$stage/gnome-indicator.previous-enabled"
elif [ -e "$prefix" ]; then
    # Older installations enabled the extension without recording its state.
    printf '0\n' >"$stage/gnome-indicator.previous-enabled"
else
    printf '%s\n' "${gnome_enabled_before:-unmanaged}" \
        >"$stage/gnome-indicator.previous-enabled"
fi
if [ "$manage_gnome_extension" = 1 ] && \
   [ "$(cat "$stage/gnome-indicator.previous-enabled")" = unmanaged ]; then
    printf '%s\n' "$gnome_enabled_before" \
        >"$stage/gnome-indicator.previous-enabled"
fi
if [ "$manage_gtk_setting" = 1 ]; then
    if [ -f "$prefix/gtk-im-module.previous" ]; then
        cp "$prefix/gtk-im-module.previous" "$stage/gtk-im-module.previous"
    else
        dconf read "$gtk_setting_path" >"$stage/gtk-im-module.previous"
    fi
fi
if [ "$user_systemd" = 1 ]; then
    if [ -f "$prefix/manager-env.previous" ]; then
        cp "$prefix/manager-env.previous" "$stage/manager-env.previous"
        if [ ! -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ] && \
           ! grep -Eq '^QT_(PLUGIN_PATH|IM_MODULE|IM_MODULES)=' "$stage/manager-env.previous"; then
            manager_snapshot QT_PLUGIN_PATH QT_IM_MODULE QT_IM_MODULES \
                >>"$stage/manager-env.previous"
        fi
    elif [ -e "$prefix" ]; then
        # Older installs did not save manager state. Their current GTK
        # values came from this install's environment.d file.
        manager_snapshot QT_PLUGIN_PATH QT_IM_MODULE QT_IM_MODULES \
            >"$stage/manager-env.previous"
    else
        manager_snapshot GTK_PATH GTK_IM_MODULE GTK_IM_MODULE_FILE \
            QT_PLUGIN_PATH QT_IM_MODULE QT_IM_MODULES \
            >"$stage/manager-env.previous"
    fi
fi
"$query" "$stage/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" \
    >"$stage/gtk3/3.0.0/immodules.cache.stage"
python3 - "$stage" "$prefix" <<'PY'
from pathlib import Path
import sys
stage, prefix = sys.argv[1:]
cache = Path(stage) / "gtk3/3.0.0/immodules.cache.stage"
output = Path(stage) / "gtk3/3.0.0/immodules.cache"
output.write_text(cache.read_text().replace(stage, prefix))
cache.unlink()
PY
grep -Fq "$prefix/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" \
    "$stage/gtk3/3.0.0/immodules.cache" || {
        echo 'install-user: GTK3 module cache does not name the installed module' >&2
        exit 1
    }
for name in dropin autostart tray_autostart settings_launcher kwin_launcher; do
    case "$name" in
        dropin) file=$dropin ;;
        autostart) file=$autostart ;;
        tray_autostart) file=$tray_autostart ;;
        settings_launcher) file=$settings_launcher ;;
        kwin_launcher) file=$kwin_launcher ;;
    esac
    [ ! -e "$file" ] || cp -p -- "$file" "$backup/$name"
done
# Keep the old release until the registration files and GNOME selection
# have been written successfully. The EXIT trap restores it on failure.
swap_started=1
if [ -e "$prefix" ]; then mv -- "$prefix" "$backup/prefix"; fi
if [ -e "$gnome_extension" ]; then
    mv -- "$gnome_extension" "$backup/gnome_extension"
fi
mv -- "$stage" "$prefix"
mv -- "$prefix/gnome-extension" "$gnome_extension"
cat >"$dropin" <<EOF
# $marker
GTK_PATH=$prefix/gtk4:$prefix/gtk3
GTK_IM_MODULE_FILE=$prefix/gtk3/3.0.0/immodules.cache
EOF
if [ "$qt_built" = 1 ]; then
    previous_qt_plugin_path=$(sed -n 's/^QT_PLUGIN_PATH=//p' "$prefix/manager-env.previous" 2>/dev/null | head -n 1 || true)
    qt_plugin_path="$prefix/qt6${previous_qt_plugin_path:+:$previous_qt_plugin_path}"
    cat >>"$dropin" <<EOF
QT_PLUGIN_PATH=$qt_plugin_path
QT_IM_MODULES=fcitx-rs;wayland
QT_IM_MODULE=fcitx-rs
EOF
fi
cat >"$autostart" <<EOF
# $marker
[Desktop Entry]
Type=Application
Name=fcitx-rs
Exec="$prefix/scripts/activate-user.sh"
TryExec=$prefix/bin/fcitxd
NoDisplay=true
EOF
cat >"$tray_autostart" <<EOF
# $marker
[Desktop Entry]
Type=Application
Name=fcitx-rs tray
Exec="$prefix/bin/fcitx-tray"
TryExec=$prefix/bin/fcitx-tray
NoDisplay=true
EOF
cat >"$settings_launcher" <<EOF
# $marker
[Desktop Entry]
Type=Application
Name=fcitx-rs Settings
Comment=Configure the fcitx-rs input method
Exec="$prefix/bin/fcitx-settings"
TryExec=$prefix/bin/fcitx-settings
Icon=input-keyboard-symbolic
Terminal=false
Categories=Settings;
EOF
rm -f -- "$kwin_launcher"
if [ "$manage_gtk_setting" = 1 ]; then
    gsettings set org.gnome.desktop.interface gtk-im-module 'fcitx-rs'
fi
if [ "$manage_gnome_extension" = 1 ]; then
    /usr/bin/python3 scripts/gnome-indicator-setting.py enable
fi
if [ "$user_systemd" = 1 ]; then
    systemctl --user daemon-reload >/dev/null 2>&1 || true
fi
echo "installed: $prefix"
if [ "$qt_built" = 0 ]; then
    echo "Qt 6 client module omitted: $qt_omission"
fi
if [ -z "${FCITX_USER_ROOT:-}" ] || [ "${FCITX_ACTIVATE_NOW:-0}" = 1 ]; then
    scripts/activate-user.sh
    echo 'The installed daemon is active in this session.'
else
    echo 'Isolated installation staged; call activate-user.sh with a private runtime to start it.'
fi
swap_started=0
