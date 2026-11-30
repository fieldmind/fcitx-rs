#!/usr/bin/env bash
# Build all release binaries, the Qt plugin, and the local .deb in Ubuntu.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/dist "$HOME/.cargo"
docker build -q -t fcitx-rs-deb-builder:26.10 \
    -f tests/package-build.Dockerfile tests >/dev/null
docker run --rm --user "$(id -u):$(id -g)" \
    --mount "type=bind,src=$PWD,dst=/src" \
    --mount "type=bind,src=$HOME/.cargo,dst=/cargo" \
    --workdir /src --env CARGO_HOME=/cargo \
    --env CARGO_TARGET_DIR=/src/target/docker-package \
    fcitx-rs-deb-builder:26.10 bash -lc '
        QT6_PLUGIN_OUT=/src/target/docker-package/qt6-plugin \
            scripts/build-qt6-plugin.sh
        FCITX_QT6_PREBUILT=/src/target/docker-package/qt6-plugin \
            scripts/build-deb.sh
    '
