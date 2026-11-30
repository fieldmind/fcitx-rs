# Development and verification

Run commands from the repository root. Test scripts use private runtimes and
write generated files under ignored `target/`. Their environment variables
select test fixtures; users do not set them to use fcitx-rs.

## Build requirements

The Rust workspace needs a Rust toolchain, C/C++ compiler, `pkg-config`, GTK3
and GTK4 development files, Wayland and xkbcommon development files, and
Python 3. GNOME session tests also need GObject Introspection and Mutter's
RemoteDesktop interface. Qt integration needs matching QtCore, QtGui, `moc`,
and QtGui private headers. See the [CI dependency list](../.github/workflows/ci.yml)
for an Ubuntu example. Cargo uses the checked-in `Cargo.lock`.

## Source checks

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
sha256sum -c dict/checksums.txt
scripts/check-dictionary.sh
python3 scripts/generate-third-party-rust.py --check
```

The required GitHub Actions workflow runs these checks on pushes and pull
requests. Run a frontend gate when changing its path:

```sh
scripts/check-wayland-client-module.sh   # GTK3/4 on isolated Wayland
scripts/check-qt6-wayland.sh              # Qt Widgets and Quick
scripts/check-native-wayland.sh           # native input-method-v2
scripts/check-native-multiseat.sh         # independent native seats
scripts/check-settings-wayland.sh         # Settings UI
```

These gates require their matching compositor and toolkit test dependencies.
`scripts/check-user-install.sh` tests the source installer and rollback in an
isolated home. `scripts/check-kwin-native.sh` exercises the next-release KWin
adapter; it is not evidence of Plasma session support.

## Local package

```sh
scripts/build-deb-docker.sh
scripts/check-lxc-package.sh target/dist/fcitx-rs_VERSION_ARCH.deb
```

The builder compiles the Rust binaries and matching Qt plugin in Ubuntu
26.10 Docker. The package gate uses LXC inside a privileged Docker container
to check installation, upgrade when an older package is supplied, daemon IPC,
activation, disable, file verification, and purge. The package is for a
matching local environment; the Debian archive source package is not ready
for upload.

## Installed GNOME session

After enabling the package in a GNOME Wayland session, run:

```sh
scripts/check-live-session.sh --current
scripts/check-gnome-live-installed.py
scripts/check-gnome-qt6-installed.py
```

After a new login, run `scripts/check-live-session.sh --fresh-login` before
manual activation. Use `scripts/check-gnome-wayland-manual.sh --live` and
`scripts/check-gnome-qt6-installed.py --physical` for physical keyboard and
visible panel acceptance. Record the package version, session, commands, and
results in [release readiness](RELEASE-READINESS.md). Compositor-injected keys
and isolated windows do not establish physical-key acceptance.

## Headless service

`cargo build -p fcitx-daemon --no-default-features` builds the IPC service and
engines without a desktop adapter. `python3 scripts/check-learning.py --headless`
checks conversion and persistent selection history in a private runtime.
