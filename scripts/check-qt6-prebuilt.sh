#!/usr/bin/env bash
# Reject a Qt plugin built from a different checkout revision.
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$#" -eq 1 ] || { echo 'usage: check-qt6-prebuilt.sh PLUGIN_DIR' >&2; exit 2; }
prebuilt=$(realpath -e "$1")
expected=$(scripts/qt6-source-sha256.sh)
actual=$(cat "$prebuilt/source-sha256" 2>/dev/null || true)
[ "$actual" = "$expected" ] || {
    echo "Qt plugin source differs from this checkout; rebuild with scripts/build-qt6-plugin.sh" >&2
    exit 1
}
test -f "$prebuilt/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so"
test -f "$prebuilt/platforminputcontexts/libfcitx_qt6.so"
test -f "$prebuilt/qt-version"
