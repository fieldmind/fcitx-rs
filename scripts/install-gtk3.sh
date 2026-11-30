#!/usr/bin/env bash
# Installs the GTK3 client module. The layout mirrors the measured
# GTK 4.24 scan pattern with the 3.0.0 library version: the loader
# appends the version directory and the architecture directory to
# each GTK_PATH root and probes the result. The distribution's
# GTK3 build here is compiled without G_ENABLE_DEBUG, so its scan
# list cannot be printed; the structure follows the observed
# structure of GTK 4.24. Only versioned directories are installed:
# unversioned GTK_PATH directories are also scanned by GTK4's GIO
# loader, which rejects a GTK3 module as a non-GIO library.
#
# The script wipes the tree before installing so no stale module
# from an older build can masquerade as the current one.
set -euo pipefail
export TMPDIR="${TMPDIR:-$PWD/target/tmp}"
ROOT="${1:-$PWD/target/modules/gtk3}"

rm -rf "$ROOT" 2>/dev/null || true
mkdir -p "$ROOT" || { echo "install-gtk3: cannot write $ROOT" >&2; exit 1; }
cargo build --release -p fcitx-gtk3 >/dev/null \
    || { echo "install-gtk3: build failed" >&2; exit 1; }

MODULE_DIR="$ROOT/3.0.0/linux/immodules"
mkdir -p "$MODULE_DIR"
cp -f target/release/libfcitx_gtk3.so "$MODULE_DIR/libfcitx_gtk3.so"
echo "installed $MODULE_DIR/libfcitx_gtk3.so"

QUERY=$(command -v gtk-query-immodules-3.0 || true)
if [ -z "$QUERY" ]; then
    QUERY=$(find /usr/lib -type f -name gtk-query-immodules-3.0 -print -quit 2>/dev/null)
fi
if [ -z "$QUERY" ]; then
    echo "install-gtk3: gtk-query-immodules-3.0 is required" >&2
    exit 1
fi
"$QUERY" "$MODULE_DIR/libfcitx_gtk3.so" > "$ROOT/3.0.0/immodules.cache"
echo "installed $ROOT/3.0.0/immodules.cache"
