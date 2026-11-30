#!/usr/bin/env bash
# Build a local Debian binary package; Debian archive upload needs more work.
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(dpkg-parsechangelog -S Timestamp)}
version=$(dpkg-parsechangelog -S Version)
arch=$(dpkg --print-architecture)
output=${1:-"$PWD/target/dist/fcitx-rs_${version}_${arch}.deb"}
mkdir -p "$(dirname "$output")" target/tmp
stage=$(mktemp -d "$PWD/target/tmp/fcitx-deb.XXXXXX")
chmod 755 "$stage"
trap 'rm -rf -- "$stage"' EXIT
if [ "${FCITX_DEB_SKIP_BUILD:-0}" != 1 ]; then
    cargo build --release --locked -p fcitx-daemon -p fcitx-tray \
        -p fcitx-settings -p fcitx-gtk3 -p fcitx-gtk4
fi
qt_dep=
if [ -n "${FCITX_QT6_PREBUILT:-}" ]; then
    qt_version=$(cat "$FCITX_QT6_PREBUILT/qt-version")
    installed_qt=$(pkg-config --modversion Qt6Gui)
    [ "$qt_version" = "$installed_qt" ] || {
        echo "Qt plugin $qt_version does not match local Qt $installed_qt" >&2
        exit 1
    }
    FCITX_QT6_PREBUILT="$FCITX_QT6_PREBUILT" scripts/stage-system-package.sh "$stage"
else
    FCITX_DEB_SKIP_QT=1 scripts/stage-system-package.sh "$stage"
    echo 'Qt 6 module omitted: set FCITX_QT6_PREBUILT to a plugin built against this distro Qt.'
fi
mkdir -p "$stage/DEBIAN"
printf '%s\n' /etc/xdg/autostart/fcitx-rs.desktop >"$stage/DEBIAN/conffiles"
prefix="$stage/usr/lib/fcitx-rs"
case " ${DEB_BUILD_OPTIONS:-} " in
    *' nostrip '*) ;;
    *) strip --strip-unneeded \
        "$prefix/bin/fcitxd" "$prefix/bin/fcitx-tray" \
        "$prefix/bin/fcitx-settings" \
        "$prefix/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" \
        "$prefix/gtk4/4.0.0/linux/immodules/libfcitx_gtk4.so" ;;
esac
shlib_args=(
    -e"$prefix/bin/fcitxd" -e"$prefix/bin/fcitx-tray"
    -e"$prefix/bin/fcitx-settings"
    -e"$prefix/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so"
    -e"$prefix/gtk4/4.0.0/linux/immodules/libfcitx_gtk4.so"
)
if [ -n "${FCITX_QT6_PREBUILT:-}" ]; then
    qt_dir="$prefix/qt6/platforminputcontexts"
    case " ${DEB_BUILD_OPTIONS:-} " in
        *' nostrip '*) ;;
        *) strip --strip-unneeded "$qt_dir/libfcitxrsplatforminputcontextplugin.so" \
            "$qt_dir/libfcitx_qt6.so" ;;
    esac
    shlib_args+=(-l"$qt_dir" -e"$qt_dir/libfcitxrsplatforminputcontextplugin.so"
        -e"$qt_dir/libfcitx_qt6.so")
fi
shlibs=$(dpkg-shlibdeps -O "${shlib_args[@]}" | \
    sed -n 's/^shlibs:Depends=//p')
[ -n "$shlibs" ] || { echo 'could not determine shared-library dependencies' >&2; exit 1; }
if [ -n "${FCITX_QT6_PREBUILT:-}" ] &&
    [[ "$shlibs" != *"qt6-base-private-abi (= $qt_version)"* ]]; then
    qt_dep=", qt6-base-private-abi (= $qt_version)"
fi
maintainer=${DEB_MAINTAINER:-$(dpkg-parsechangelog -S Maintainer)}
cat >"$stage/DEBIAN/control" <<EOF
Package: fcitx-rs
Version: $version
Section: utils
Priority: optional
Architecture: $arch
Maintainer: $maintainer
Depends: $shlibs$qt_dep, python3, python3-gi, dconf-cli, libglib2.0-bin
Description: standalone Rust input method with Wayland and GTK integration
 fcitx-rs provides a resident Rust input method with Pinyin, AOSP Pinyin,
 Wubi, and keyboard passthrough sources. GTK clients communicate with its
 daemon without another input method runtime. Run Enable fcitx-rs from the
 application menu once for this user.
EOF
find "$stage" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
dpkg-deb --build --root-owner-group "$stage" "$output"
echo "local Debian package built: $output"
