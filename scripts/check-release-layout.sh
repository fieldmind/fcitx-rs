#!/usr/bin/env bash
# Verify installed release artifacts in a private Wayland session.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_NET_OFFLINE=true
base="$PWD/target/package-smoke"
mkdir -p "$base/bin"
cargo build --release --offline -p fcitx-daemon
scripts/install-gtk4.sh "$base"
scripts/install-gtk3.sh "$base/gtk3"
cp target/release/fcitxd "$base/bin/fcitxd"
FCITX_SKIP_BUILD=1 \
FCITX_DAEMON_BIN="$base/bin/fcitxd" \
FCITX_GTK4_LIB="$base/gtk4/4.0.0/linux/immodules/libfcitx_gtk4.so" \
FCITX_GTK3_LIB="$base/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" \
FCITX_TEST_MODULE_FOCUS=1 FCITX_TEST_MODULE_RESTART=1 \
FCITX_TEST_GTK3=1 FCITX_TEST_GTK3_FOCUS=1 FCITX_TEST_GTK3_RESTART=1 FCITX_TEST_PASSWORD=1 \
scripts/check-wayland-client-module.sh
