# fcitx-rs

fcitx-rs is a standalone Chinese input method for Linux. Its daemon, Pinyin
and Wubi engines, composition state, settings, and candidate panel are
implemented in Rust. Small GTK and Qt client modules connect applications to
the daemon. It does not use an IBus daemon or an existing input method to
process text.

**Status:** development build, not a public release. The first release targets
GNOME Wayland on one display. A local Debian package has passed installation,
upgrade, and removal checks in LXC and typing checks in a GNOME session. The
remaining release work is tracked in [Release readiness](docs/RELEASE-READINESS.md).

## Use it on GNOME Wayland

Build a local package in an Ubuntu 26.10 Docker image:

```sh
scripts/build-deb-docker.sh
```

The package is written to `target/dist/fcitx-rs_VERSION_ARCH.deb`. On a
matching Ubuntu 26.10 system, install the newest generated package:

```sh
deb=$(find target/dist -maxdepth 1 -type f -name 'fcitx-rs_*.deb' | sort -V | tail -n 1)
test -n "$deb" && sudo apt install "./$deb"
```

Then open **Enable fcitx-rs
Input Method** from the application menu. This one-time step activates the
daemon in the current session and enables it for later logins. No manual
environment variables or logout are needed to start using it in newly opened
supported applications. An application that was running before installation
may need to be reopened to discover its GTK or Qt module.

Open **fcitx-rs Settings** to manage sources and appearance. Pinyin and
Keyboard (ABC) are enabled by default; AOSP Pinyin and Wubi 86 can be added
there. No configuration file is needed for the defaults.

- Type `shi` and press Space to choose the first Pinyin candidate.
- Press Ctrl+Space to cycle enabled sources.
- Tap Shift to switch between Keyboard (ABC) and the last Chinese source.
  Shift held with a letter still produces an uppercase letter.
- Set horizontal or vertical candidate layout, theme, and text size in
  Settings.

Use **Disable fcitx-rs Input Method** from the application menu before
removing the system package. It restores this user's previous GNOME input
method selection. The package currently requires the one-time Enable action;
removing that step is a release goal.

GNOME's **Input Sources** page lists XKB layouts and IBus engines, not
fcitx-rs sources. Use fcitx-rs Settings or its top-bar indicator to switch and
configure fcitx-rs sources.

## Supported paths and limits

| Environment | Input path | Current evidence |
|---|---|---|
| GNOME Wayland, one display | fcitx-rs GTK3, GTK4, and Qt 6 modules | Installed modules passed fresh-login and physical-key typing checks. GTK3/4 also passed Shift switching, focus transfer, and keyboard candidate selection. |
| labwc and Sway Wayland | Native input-method-v2 adapter | Isolated real-compositor typing and candidate-panel checks passed on recorded versions. |

The [development guide](docs/DEVELOPMENT.md) lists the toolkit and compositor
gates. Extended-desktop placement,
monitor hotplug on GNOME, and Plasma session integration are outside the first
release. The KWin adapter is research code and is not included in the current
package. Applications that only support XIM have no fcitx-rs frontend.

Qt's input-context plugin uses a private Qt ABI. A package built against one
Qt version may not work with a different runtime; build and install a matching
plugin for the Qt version you use. The local package build uses the Qt
development headers in its Docker image.

## Source development

The Rust workspace separates the engine and composition core
(`fcitx-core`), the desktop-independent service (`fcitx-service`), frontend
contracts and adapters, the panel painter, and the settings application.
[DESIGN.md](DESIGN.md) explains the architecture and intended behavior.

GitHub Actions runs the required Rust and Wayland jobs on pushes and pull
requests. Run the same Rust checks locally with `cargo fmt --all -- --check`,
`cargo clippy --locked --workspace --all-targets -- -D warnings`,
and `cargo test --locked --workspace`. To exercise a built package
without changing the host input method, run:

```sh
scripts/check-lxc-package.sh target/dist/fcitx-rs_VERSION_ARCH.deb
```

This test runs LXC inside Docker and requires permission to start privileged
Docker containers. The [development guide](docs/DEVELOPMENT.md) lists build
dependencies and compositor tests. A separate source installer is available
through `scripts/install-user.sh`; it builds with local development headers
and installs under `~/.local/share/fcitx-rs`. Do not enable the system package
while that user installation is present.

## Releases

GitHub Actions builds and tests the local Debian package on pushes. A stable
`vX.Y.Z` tag triggers the same gates, then builds a Debian `.deb`, an Arch
`.pkg.tar.zst`, and a Fedora 45 `.rpm` in their respective environments. The
workflow publishes a GitHub Release only when all package jobs pass. Before
tagging, set the workspace version in `Cargo.toml` to `X.Y.Z` and the latest
Debian changelog version to `X.Y.Z-1`. Package smoke tests do not replace a
desktop acceptance check on each distribution.

## Project information

- [Configuration and shortcuts](docs/CONFIG.md)
- [Troubleshooting](docs/TROUBLESHOOTING.md)
- [Contributing](CONTRIBUTING.md)
- [Release readiness](docs/RELEASE-READINESS.md)
- [License and dependency review](docs/LICENSING.md)

fcitx-rs is licensed under [LGPL-2.1-or-later](LICENSE). Bundled dictionaries
retain their upstream attribution under `dict/`. The macOS Simplified Chinese
input experience is the user interaction reference; this is an independent
Linux implementation, not a port of the C++ fcitx architecture.
