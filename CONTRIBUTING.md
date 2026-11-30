# Contributing

fcitx-rs is an unreleased Rust input method. The current release target is
GNOME Wayland, with native input-method-v2 support on tested compositors.
KWin/Plasma code is next-release work and is not included by the user
installer. See [DESIGN.md](DESIGN.md) for the architecture and release gates.

## Before submitting a change

1. Keep composition, engine, and candidate state in the Rust daemon. GTK,
   Qt, Wayland, tray, and Shell components only adapt protocols or display
   state. Do not add a dependency on another input-method daemon.
2. Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, and `cargo test --workspace`.
3. Run the gate that exercises the changed frontend or installer. The
   commands and test dependencies are in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).
4. Describe the actual compositor, toolkit, and version tested. Isolated
   compositor input does not establish physical keyboard behavior in a
   fresh desktop login.

Please keep unrelated formatting and generated files out of a change.
For bugs, include the session type, application/toolkit version, steps to
reproduce, expected and actual text, and relevant daemon diagnostics.

The project is licensed under LGPL-2.1-or-later. Dictionary and dependency
attribution are described in [docs/LICENSING.md](docs/LICENSING.md).
