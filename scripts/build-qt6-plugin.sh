#!/usr/bin/env bash
# Build the Qt 6 QPA shim against the exact private Qt headers selected here.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo_target_dir=$(realpath -m "${CARGO_TARGET_DIR:-target}")
root="${QT6_ROOT:-}"
if [ -n "$root" ]; then
    root=$(realpath "$root")
    export PKG_CONFIG_PATH="$root/usr/lib/x86_64-linux-gnu/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
    export PKG_CONFIG_SYSROOT_DIR="$root"
    export LD_LIBRARY_PATH="$root/usr/lib/x86_64-linux-gnu:$root/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    moc="$root/usr/lib/qt6/libexec/moc"
    qt_base_include="$root/usr/include/x86_64-linux-gnu/qt6"
else
    moc=
    for candidate in "$(command -v moc6 || true)" \
        /usr/lib/qt6/libexec/moc /usr/lib/qt6/moc \
        /usr/lib64/qt6/libexec/moc /usr/lib64/qt6/moc; do
        if [ -n "$candidate" ] && [ -x "$candidate" ]; then
            moc=$candidate
            break
        fi
    done
    [ -n "$moc" ] || { echo 'build-qt6-plugin: Qt 6 moc is missing' >&2; exit 1; }
    qt_base_include="$(pkg-config --variable=includedir Qt6Gui)"
fi
qt_version=$(pkg-config --modversion Qt6Gui)
core_version=$(pkg-config --modversion Qt6Core)
[ "$core_version" = "$qt_version" ] || {
    echo "build-qt6-plugin: QtCore $core_version and QtGui $qt_version differ" >&2
    exit 1
}
moc_version=$("$moc" -v 2>&1)
[ "$moc_version" = "moc $qt_version" ] || {
    echo "build-qt6-plugin: $moc_version does not match QtGui $qt_version" >&2
    exit 1
}
private_include="$qt_base_include/QtGui/$qt_version"
core_private_include="$qt_base_include/QtCore/$qt_version"
[ -f "$private_include/QtGui/qpa/qplatforminputcontext.h" ] || {
    echo "build-qt6-plugin: qt6-base-private-dev $qt_version is required" >&2
    exit 1
}
output="${QT6_PLUGIN_OUT:-$PWD/target/qt6-plugin}"
mkdir -p "$output/platforminputcontexts"
cargo build --locked -p fcitx-qt6 --release
cp "$cargo_target_dir/release/libfcitx_qt6.so" "$output/platforminputcontexts/"
src="$PWD/crates/fcitx-qt6/qt"
"$moc" "$src/plugin.cpp" -o "$output/plugin.moc"
read -ra flags <<< "$(pkg-config --cflags --libs Qt6Gui)"
read -ra cpp_flags <<< "${CPPFLAGS:-}"
read -ra cxx_flags <<< "${CXXFLAGS:-}"
read -ra ld_flags <<< "${LDFLAGS:-}"
link_flags=()
if [ -n "$root" ]; then
    link_flags+=("-Wl,-rpath-link,$root/usr/lib/x86_64-linux-gnu")
fi
"${CXX:-c++}" -std=c++17 -fPIC -shared -Wall -Wextra -Werror \
    "${cpp_flags[@]}" "${cxx_flags[@]}" \
    -I"$private_include" -I"$private_include/QtGui" \
    -I"$core_private_include" -I"$core_private_include/QtCore" -I"$output" \
    "$src/plugin.cpp" "${flags[@]}" "${link_flags[@]}" "${ld_flags[@]}" \
    -L"$output/platforminputcontexts" -lfcitx_qt6 \
    '-Wl,-rpath,$ORIGIN' \
    -o "$output/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so"
printf '%s\n' "$qt_version" >"$output/qt-version"
scripts/qt6-source-sha256.sh >"$output/source-sha256"
printf 'Qt 6 plugin built for %s: %s\n' "$qt_version" "$output/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so"
