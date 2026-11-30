#!/usr/bin/env bash
# Install, type, and roll back under a private home directory.
set -euo pipefail
cd "$(dirname "$0")/.."
for tool in LABWC_BIN WTYPE_BIN; do
    case "$tool" in
        LABWC_BIN) binary=${LABWC_BIN:-labwc} ;;
        WTYPE_BIN) binary=${WTYPE_BIN:-wtype} ;;
    esac
    command -v "$binary" >/dev/null || {
        echo "check-user-install: $binary missing; install it or set $tool to its executable path" >&2
        exit 2
    }
done
mkdir -p target/tmp
root=$(mktemp -d "$PWD/target/tmp/user install.XXXXXX")
unset FCITX_RS_CONFIG
prefix="$root/.local/share/fcitx-rs"
cleanup() {
    FCITX_USER_ROOT="$root" XDG_RUNTIME_DIR="$root/runtime" \
        scripts/uninstall-user.sh >/dev/null 2>&1 || true
}
trap cleanup EXIT
FCITX_USER_ROOT="$root" scripts/install-user.sh
mkdir -p "$root/runtime"
chmod 700 "$root/runtime"
FCITX_USER_ROOT="$root" XDG_RUNTIME_DIR="$root/runtime" \
    XDG_CONFIG_HOME="$root/.config" scripts/activate-user.sh
socket=$(cat "$root/runtime/fcitx-rs/socket")
[ -S "$socket" ] || { echo 'installed daemon did not activate immediately' >&2; exit 1; }
test ! -e "$root/.config/fcitx-rs/config.toml" || {
    echo 'fresh installation unexpectedly requires a user configuration file' >&2
    exit 1
}
python3 - "$socket" <<'PY'
import json
import socket
import sys

with socket.socket(socket.AF_UNIX) as connection:
    connection.connect(sys.argv[1])
    reader = connection.makefile('r', encoding='utf-8')
    assert json.loads(reader.readline())['version'] == 11

    def request(frame):
        connection.sendall((json.dumps(frame) + '\n').encode())
        replies = []
        while True:
            reply = json.loads(reader.readline())
            if reply['effect'] == 'done':
                return replies
            replies.append(reply)

    request({'op': 'focus'})
    for character in 'shi,':
        replies = request({'op': 'key', 'keysym': ord(character),
                           'modifiers': 0, 'utf8': character})
    assert ''.join(reply['text'] for reply in replies
                   if reply.get('effect') == 'commit') == '是，', replies
PY
FCITX_USER_ROOT="$root" XDG_RUNTIME_DIR="$root/runtime" \
    XDG_CONFIG_HOME="$root/.config" scripts/activate-user.sh | grep -q '^already active:'
old_socket=$socket
FCITX_USER_ROOT="$root" FCITX_ACTIVATE_NOW=1 \
    XDG_RUNTIME_DIR="$root/runtime" XDG_CONFIG_HOME="$root/.config" \
    scripts/install-user.sh
socket=$(cat "$root/runtime/fcitx-rs/socket")
[ "$socket" != "$old_socket" ] && [ -S "$socket" ] || {
    echo 'successful reinstall did not activate the installed daemon' >&2
    exit 1
}
test -x "$prefix/bin/fcitxd"
test ! -e "$prefix/bin/fcitx-kwin"
test -x "$prefix/bin/fcitx-tray"
test -x "$prefix/bin/fcitx-settings"
test -x "$prefix/scripts/activate-user.sh"
gnome_extension="$root/.local/share/gnome-shell/extensions/indicator@fcitx-rs.local"
test -f "$gnome_extension/extension.js"
grep -Fqx 'fcitx-rs user installation v1' "$gnome_extension/.install-marker"
test ! -e "$prefix/gtk-im-module.previous"
test -s "$prefix/gtk3/3.0.0/immodules.cache"
if [ -n "${QT6_ROOT:-}" ] || pkg-config --exists Qt6Gui 2>/dev/null; then
    if [ -n "${QT6_ROOT:-}" ]; then
        qt_version=$(PKG_CONFIG_PATH="$QT6_ROOT/usr/lib/x86_64-linux-gnu/pkgconfig" \
            PKG_CONFIG_SYSROOT_DIR="$QT6_ROOT" pkg-config --modversion Qt6Gui)
        qt_expected=1
    else
        qt_include=$(pkg-config --variable=includedir Qt6Gui)
        qt_version=$(pkg-config --modversion Qt6Gui)
        qt_expected=0
        [ ! -f "$qt_include/QtGui/$qt_version/QtGui/qpa/qplatforminputcontext.h" ] || qt_expected=1
    fi
    if [ "$qt_expected" = 1 ]; then
        test -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so"
        test -f "$prefix/qt6/platforminputcontexts/libfcitx_qt6.so"
        grep -Fqx "$qt_version" "$prefix/qt6/qt-version"
        grep -Fqx "QT_PLUGIN_PATH=$prefix/qt6" \
            "$root/.config/environment.d/60-fcitx-rs.conf"
        grep -Fqx 'QT_IM_MODULES=fcitx-rs;wayland' \
            "$root/.config/environment.d/60-fcitx-rs.conf"
        FCITX_QT_PLUGIN_DIR="$prefix/qt6" FCITX_DAEMON_BIN="$prefix/bin/fcitxd" \
            QT6_TEST_ROOT="${QT6_ROOT:-}" \
            scripts/check-qt6-wayland.sh
    fi
fi
grep -Fq "$prefix/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" \
    "$prefix/gtk3/3.0.0/immodules.cache"
grep -Fqx "GTK_PATH=$prefix/gtk4:$prefix/gtk3" \
    "$root/.config/environment.d/60-fcitx-rs.conf"
! grep -q '^GTK_IM_MODULE=' "$root/.config/environment.d/60-fcitx-rs.conf"
environment_generator=/usr/lib/systemd/user-environment-generators/30-systemd-environment-d-generator
if [ -x "$environment_generator" ]; then
    generated=$(env -i HOME="$root" XDG_CONFIG_HOME="$root/.config" \
        "$environment_generator")
    grep -Fqx "GTK_PATH=\"$prefix/gtk4:$prefix/gtk3\"" <<<"$generated"
    grep -Fqx "GTK_IM_MODULE_FILE=\"$prefix/gtk3/3.0.0/immodules.cache\"" \
        <<<"$generated"
    if [ -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ]; then
        grep -Fqx "QT_PLUGIN_PATH=\"$prefix/qt6\"" <<<"$generated"
        grep -Fqx 'QT_IM_MODULES="fcitx-rs;wayland"' <<<"$generated"
        grep -Fqx 'QT_IM_MODULE=fcitx-rs' <<<"$generated"
    fi
fi
desktop-file-validate "$root/.config/autostart/fcitx-rs.desktop"
grep -Fqx "Exec=\"$prefix/scripts/activate-user.sh\"" \
    "$root/.config/autostart/fcitx-rs.desktop"
autostart_generator=/usr/lib/systemd/user-generators/systemd-xdg-autostart-generator
if [ -x "$autostart_generator" ]; then
    mkdir -p "$root/systemd-generator" "$root/systemd-generator.early" \
        "$root/systemd-generator.late"
    env -i HOME="$root" XDG_CONFIG_HOME="$root/.config" \
        XDG_DATA_HOME="$root/.local/share" XDG_CONFIG_DIRS=/nonexistent \
        XDG_DATA_DIRS=/nonexistent "$autostart_generator" \
        "$root/systemd-generator" "$root/systemd-generator.early" \
        "$root/systemd-generator.late"
    generated_unit="$root/systemd-generator.late/app-fcitx\\x2drs@autostart.service"
    test -f "$generated_unit"
    grep -Fqx "SourcePath=$root/.config/autostart/fcitx-rs.desktop" \
        "$generated_unit"
    grep -Fqx "ExecStart=:\"$prefix/scripts/activate-user.sh\"" \
        "$generated_unit"
fi
desktop-file-validate "$root/.config/autostart/fcitx-rs-tray.desktop"
desktop-file-validate "$root/.local/share/applications/org.fcitx.FcitxSettings.desktop"
grep -Fqx "Exec=\"$prefix/bin/fcitx-settings\"" \
    "$root/.local/share/applications/org.fcitx.FcitxSettings.desktop"
test ! -e "$root/.local/share/applications/org.fcitx.FcitxKWin.desktop"
test ! -e "$root/.config/kwinrc"
cat >"$root/.local/share/applications/org.fcitx.FcitxKWin.desktop" <<EOF
# fcitx-rs user installation v1
[Desktop Entry]
Type=Application
Name=legacy fcitx-rs KWin adapter
Exec=$prefix/bin/fcitx-kwin
EOF
printf 'legacy\n' >"$prefix/bin/fcitx-kwin"
mkdir -p "$root/.config"
printf '[Wayland]\nInputMethod=%s\n' \
    "$root/.local/share/applications/org.fcitx.FcitxKWin.desktop" \
    >"$root/.config/kwinrc"
if FCITX_USER_ROOT="$root" scripts/install-user.sh \
    >"$root/selected-upgrade.out" 2>"$root/selected-upgrade.err"; then
    echo 'upgrade unexpectedly removed the selected legacy KWin adapter' >&2
    exit 1
fi
grep -Fq 'deselect the previous experimental KWin input method' \
    "$root/selected-upgrade.err"
test -e "$prefix/bin/fcitx-kwin"
test -e "$root/.local/share/applications/org.fcitx.FcitxKWin.desktop"
rm -- "$root/.config/kwinrc"
FCITX_USER_ROOT="$root" scripts/install-user.sh
test ! -e "$prefix/bin/fcitx-kwin"
test ! -e "$root/.local/share/applications/org.fcitx.FcitxKWin.desktop"
cmp -s "$prefix/bin/fcitxd" target/release/fcitxd
cmp -s "$prefix/bin/fcitx-tray" target/release/fcitx-tray
cmp -s "$prefix/bin/fcitx-settings" target/release/fcitx-settings
before=$(sha256sum "$prefix/bin/fcitxd" \
    "$prefix/bin/fcitx-tray" \
    "$prefix/bin/fcitx-settings" \
    "$prefix/gtk3/3.0.0/immodules.cache" \
    "$root/.config/environment.d/60-fcitx-rs.conf" \
    "$root/.config/autostart/fcitx-rs.desktop" \
    "$root/.config/autostart/fcitx-rs-tray.desktop" \
    "$root/.local/share/applications/org.fcitx.FcitxSettings.desktop" \
    "$gnome_extension/extension.js" "$gnome_extension/metadata.json" | sha256sum)
if [ -f "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" ]; then
    mkdir -p "$root/bin"
    cat >"$root/bin/pkg-config" <<'EOF'
#!/bin/sh
if [ "$1" = --exists ] && [ "$2" = Qt6Gui ]; then exit 1; fi
exec /usr/bin/pkg-config "$@"
EOF
    chmod +x "$root/bin/pkg-config"
    before_qt=$(sha256sum "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so")
    if env -u QT6_ROOT PATH="$root/bin:$PATH" FCITX_USER_ROOT="$root" \
        scripts/install-user.sh >"$root/qt-upgrade.out" 2>"$root/qt-upgrade.err"; then
        echo 'reinstall unexpectedly removed the previous Qt module' >&2
        exit 1
    fi
    grep -Fq 'refusing to remove the installed Qt module' "$root/qt-upgrade.err"
    [ "$(sha256sum "$prefix/qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so")" = "$before_qt" ]
    [ "$(sha256sum "$prefix/bin/fcitxd" \
        "$prefix/bin/fcitx-tray" \
        "$prefix/bin/fcitx-settings" \
        "$prefix/gtk3/3.0.0/immodules.cache" \
        "$root/.config/environment.d/60-fcitx-rs.conf" \
        "$root/.config/autostart/fcitx-rs.desktop" \
        "$root/.config/autostart/fcitx-rs-tray.desktop" \
        "$root/.local/share/applications/org.fcitx.FcitxSettings.desktop" \
        "$gnome_extension/extension.js" "$gnome_extension/metadata.json" | sha256sum)" = "$before" ]
fi
cat >"$root/failing-query" <<'EOF'
#!/bin/sh
exit 27
EOF
chmod +x "$root/failing-query"
if FCITX_USER_ROOT="$root" FCITX_GTK3_QUERY="$root/failing-query" \
    scripts/install-user.sh >"$root/reinstall.out" 2>"$root/reinstall.err"; then
    echo 'reinstall unexpectedly succeeded with a failing GTK3 query' >&2
    exit 1
fi
after=$(sha256sum "$prefix/bin/fcitxd" \
    "$prefix/bin/fcitx-tray" \
    "$prefix/bin/fcitx-settings" \
    "$prefix/gtk3/3.0.0/immodules.cache" \
    "$root/.config/environment.d/60-fcitx-rs.conf" \
    "$root/.config/autostart/fcitx-rs.desktop" \
    "$root/.config/autostart/fcitx-rs-tray.desktop" \
    "$root/.local/share/applications/org.fcitx.FcitxSettings.desktop" \
    "$gnome_extension/extension.js" "$gnome_extension/metadata.json" | sha256sum)
[ "$before" = "$after" ] || { echo 'failed reinstall modified the old installation' >&2; exit 1; }
touch "$prefix/keep-on-failed-reinstall"
chmod 400 "$root/.config/autostart/fcitx-rs.desktop"
if FCITX_USER_ROOT="$root" scripts/install-user.sh \
    >"$root/late-reinstall.out" 2>"$root/late-reinstall.err"; then
    echo 'reinstall unexpectedly succeeded with an unwritable autostart file' >&2
    exit 1
fi
test -f "$prefix/keep-on-failed-reinstall"
after=$(sha256sum "$prefix/bin/fcitxd" \
    "$prefix/bin/fcitx-tray" \
    "$prefix/bin/fcitx-settings" \
    "$prefix/gtk3/3.0.0/immodules.cache" \
    "$root/.config/environment.d/60-fcitx-rs.conf" \
    "$root/.config/autostart/fcitx-rs.desktop" \
    "$root/.config/autostart/fcitx-rs-tray.desktop" \
    "$root/.local/share/applications/org.fcitx.FcitxSettings.desktop" \
    "$gnome_extension/extension.js" "$gnome_extension/metadata.json" | sha256sum)
[ "$before" = "$after" ] || { echo 'late failed reinstall modified the old installation' >&2; exit 1; }
chmod 644 "$root/.config/autostart/fcitx-rs.desktop"
FCITX_SKIP_BUILD=1 \
FCITX_DAEMON_BIN="$prefix/bin/fcitxd" \
FCITX_GTK4_LIB="$prefix/gtk4/4.0.0/linux/immodules/libfcitx_gtk4.so" \
FCITX_GTK3_LIB="$prefix/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" \
FCITX_TEST_MODULE_FOCUS=1 FCITX_TEST_MODULE_RESTART=1 \
FCITX_TEST_GTK3=1 FCITX_TEST_GTK3_FOCUS=1 FCITX_TEST_GTK3_RESTART=1 FCITX_TEST_PASSWORD=1 \
FCITX_TEST_NO_CONFIG=1 \
scripts/check-wayland-client-module.sh
FCITX_USER_ROOT="$root" XDG_RUNTIME_DIR="$root/runtime" scripts/uninstall-user.sh
test ! -e "$prefix"
test ! -e "$root/.config/environment.d/60-fcitx-rs.conf"
test ! -e "$root/.config/autostart/fcitx-rs.desktop"
test ! -e "$root/.config/autostart/fcitx-rs-tray.desktop"
test ! -e "$root/.local/share/applications/org.fcitx.FcitxSettings.desktop"
test ! -e "$root/.local/share/applications/org.fcitx.FcitxKWin.desktop"
test ! -e "$gnome_extension"
trap - EXIT
echo "user install, typing, and rollback passed: $root"
