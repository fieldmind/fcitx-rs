#!/usr/bin/env bash
# Stage a system-wide GNOME package without changing any user's home.
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
[ "$#" -eq 1 ] || { echo 'usage: stage-system-package.sh STAGE_ROOT' >&2; exit 2; }
stage=$(realpath -m "$1")
release=$(realpath -m "${CARGO_TARGET_DIR:-target}")/release
prefix="$stage/usr/lib/fcitx-rs"
shared="$stage/usr/share/fcitx-rs/dict"
installed=/usr/lib/fcitx-rs
mkdir -p "$prefix/bin" "$prefix/gtk3/3.0.0/linux/immodules" \
    "$prefix/gtk4/4.0.0/linux/immodules" "$prefix/scripts" "$shared" \
    "$stage/etc/xdg/autostart" "$stage/usr/share/applications" \
    "$stage/usr/share/doc/fcitx-rs" \
    "$stage/usr/share/gnome-shell/extensions" \
    "$stage/usr/lib/systemd/user-environment-generators"
install -m 755 "$release/fcitxd" "$release/fcitx-tray" \
    "$release/fcitx-settings" "$prefix/bin/"
install -m 644 "$release/libfcitx_gtk3.so" \
    "$prefix/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so"
install -m 644 "$release/libfcitx_gtk4.so" \
    "$prefix/gtk4/4.0.0/linux/immodules/libfcitx_gtk4.so"
install -m 644 LICENSE "$stage/usr/share/doc/fcitx-rs/LICENSE"
install -m 644 debian/copyright "$stage/usr/share/doc/fcitx-rs/copyright"
install -m 644 assets/fonts/COPYRIGHT.debian "$stage/usr/share/doc/fcitx-rs/font-copyright"
gzip -n -9 -c debian/changelog >"$stage/usr/share/doc/fcitx-rs/changelog.Debian.gz"
install -m 644 dict/PROVENANCE.md dict/EXTRA-PROVENANCE.md \
    dict/AOSP-PinyinIME-NOTICE dict/checksums.txt \
    "$stage/usr/share/doc/fcitx-rs/"
install -m 644 crates/fcitx-core/src/dictionary-aosp.txt \
    crates/fcitx-core/src/dictionary-wubi.txt "$shared/"
ln -s ../../share/fcitx-rs/dict "$prefix/dict"
install -m 644 docs/LICENSING.md "$stage/usr/share/doc/fcitx-rs/LICENSING.md"
install -m 644 docs/THIRD-PARTY-RUST.md "$stage/usr/share/doc/fcitx-rs/THIRD-PARTY-RUST.md"
install -m 644 README.md "$stage/usr/share/doc/fcitx-rs/"
install -m 755 scripts/activate-user.sh scripts/activate-system.sh \
    scripts/deactivate-system.sh scripts/gnome-indicator-setting.py \
    scripts/system-session-bridge.py \
    "$prefix/scripts/"
install -m 755 scripts/system-environment-generator.sh \
    "$stage/usr/lib/systemd/user-environment-generators/60-fcitx-rs"
cp -a gnome-shell/indicator@fcitx-rs.local \
    "$stage/usr/share/gnome-shell/extensions/"
chmod -R u=rwX,go=rX \
    "$stage/usr/share/gnome-shell/extensions/indicator@fcitx-rs.local"
printf 'fcitx-rs system installation v1\n' >"$prefix/.install-marker"
query=${FCITX_GTK3_QUERY:-$(command -v gtk-query-immodules-3.0 || true)}
if [ -z "$query" ]; then
    query=$(command -v gtk-query-immodules-3.0-64 || true)
fi
if [ -z "$query" ]; then
    query=$(find /usr/lib -type f -name gtk-query-immodules-3.0 -print -quit 2>/dev/null)
fi
[ -n "$query" ] || { echo 'GTK3 module query is required' >&2; exit 1; }
"$query" "$prefix/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" | \
    sed "s|$prefix|$installed|g" >"$prefix/gtk3/3.0.0/immodules.cache"
grep -Fq "$installed/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" \
    "$prefix/gtk3/3.0.0/immodules.cache"
if [ "${FCITX_DEB_SKIP_QT:-0}" = 1 ]; then
    :
elif [ -n "${FCITX_QT6_PREBUILT:-}" ]; then
    prebuilt=$(realpath -m "$FCITX_QT6_PREBUILT")
    test -f "$prebuilt/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so"
    test -f "$prebuilt/platforminputcontexts/libfcitx_qt6.so"
    scripts/check-qt6-prebuilt.sh "$prebuilt"
    install -d -m 755 "$prefix/qt6/platforminputcontexts"
    install -m 644 "$prebuilt/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so" \
        "$prebuilt/platforminputcontexts/libfcitx_qt6.so" \
        "$prefix/qt6/platforminputcontexts/"
    install -m 644 "$prebuilt/qt-version" "$prefix/qt6/qt-version"
    install -m 644 "$prebuilt/source-sha256" "$prefix/qt6/source-sha256"
elif [ -n "${QT6_ROOT:-}" ]; then
    QT6_PLUGIN_OUT="$prefix/qt6" scripts/build-qt6-plugin.sh
elif pkg-config --exists Qt6Gui 2>/dev/null; then
    include=$(pkg-config --variable=includedir Qt6Gui)
    version=$(pkg-config --modversion Qt6Gui)
    if [ -f "$include/QtGui/$version/QtGui/qpa/qplatforminputcontext.h" ]; then
        QT6_PLUGIN_OUT="$prefix/qt6" scripts/build-qt6-plugin.sh
    fi
fi
cat >"$stage/etc/xdg/autostart/fcitx-rs.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=fcitx-rs
Exec=$installed/scripts/activate-system.sh --autostart
TryExec=$installed/bin/fcitxd
OnlyShowIn=GNOME;
NoDisplay=true
EOF
cat >"$stage/usr/share/applications/org.fcitx.FcitxEnable.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Enable fcitx-rs Input Method
Comment=Select fcitx-rs for this user and start it now
Exec=$installed/scripts/activate-system.sh
TryExec=$installed/bin/fcitxd
Icon=input-keyboard-symbolic
Terminal=false
Categories=Settings;
EOF
cat >"$stage/usr/share/applications/org.fcitx.FcitxDisable.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Disable fcitx-rs Input Method
Comment=Restore this user's previous input method selection
Exec=$installed/scripts/deactivate-system.sh
TryExec=$installed/bin/fcitxd
Icon=input-keyboard-symbolic
Terminal=false
Categories=Settings;
EOF
cat >"$stage/usr/share/applications/org.fcitx.FcitxSettings.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=fcitx-rs Settings
Exec=$installed/bin/fcitx-settings
TryExec=$installed/bin/fcitx-settings
Icon=input-keyboard-symbolic
Terminal=false
Categories=Settings;
EOF
echo "staged system package: $stage"
