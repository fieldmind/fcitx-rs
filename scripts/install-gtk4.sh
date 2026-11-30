#!/usr/bin/env bash
# Installs the GTK4 client module where the GTK 4.24 loader on this
# machine actually looks. The scan list was measured, not assumed.
#
# A GTK_PATH root yields four immodules directories, probed in this
# order by a GTK 4.24 loader:
#
#   1. <root>/4.0.0/linux/immodules   (library version + arch)
#   2. <root>/4.0.0/immodules        (library version)
#   3. <root>/linux/immodules        (arch)
#   4. <root>/immodules              (bare root)
#
# Install only beneath the GTK4 version directory. GTK4 also scans
# unversioned paths and would try to load a GTK3 module placed there
# as a GIO module; versioned paths keep the families separate.
#
# The script wipes the tree before installing: a stale module left
# by an older build reports a different library dependency than
# the one just built, and a gate that silently measures that
# stale artifact is worse than no gate at all.
#
# The release build is what gets installed. Debug artifacts are
# larger and change more often; the release tree is the one the
# matrix measures.
set -euo pipefail
export TMPDIR="${TMPDIR:-$PWD/target/tmp}"
BASE="${1:-$PWD/target/modules}"
GTK4_BASE="$BASE/gtk4"

rm -rf "$GTK4_BASE" 2>/dev/null || true
mkdir -p "$GTK4_BASE" || { echo "install-gtk4: cannot write $BASE" >&2; exit 1; }

# Release build first: the matrix measures the release artifacts.
cargo build --release -p fcitx-gtk4 >/dev/null \
    || { echo "install-gtk4: gtk4 release build failed" >&2; exit 1; }

d="$GTK4_BASE/4.0.0/linux/immodules"
mkdir -p "$d"
cp -f target/release/libfcitx_gtk4.so "$d/libfcitx_gtk4.so"
echo "installed $d/libfcitx_gtk4.so"
