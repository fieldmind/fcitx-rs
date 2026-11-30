#!/usr/bin/env bash
# Fingerprint the source and locked dependencies compiled into the Qt bridge.
set -euo pipefail
cd "$(dirname "$0")/.."
{
    sha256sum Cargo.toml Cargo.lock
    find assets/fonts crates/fcitx-core crates/fcitx-ipc crates/fcitx-panel \
        crates/fcitx-qt6 -type f -print0 | sort -z | xargs -0 sha256sum
} | sha256sum | cut -d' ' -f1
