# Agent notes

fcitx-rs is a standalone Rust input method. The first release targets GNOME
Wayland on one display. Read `README.md` and `DESIGN.md` for product scope, and
`docs/RELEASE-READINESS.md` before claiming a release gate is complete.

- Keep engines, composition, settings, and candidate rendering owned by this
  project. GTK and Qt modules are client bridges; do not add another input
  method daemon or use IBus as a backend.
- Preserve zero-config defaults. Users should not edit environment variables
  or configuration files to begin typing. Ordinary choices belong in Settings.
- Treat macOS Simplified Chinese input as the interaction reference. Keep the
  requested Shift-tap ABC/Chinese toggle. GNOME is the current delivery path;
  KWin/Plasma and extended desktops require separate acceptance.
- Preserve unrelated working-tree changes and user data. Keep generated files
  in ignored `target/`. Inspect the relevant code before changing it.
- Run the focused test for changed behavior. GitHub Actions in
  `.github/workflows/ci.yml` is the required Rust, Wayland, and package gate.
  Use an installed GNOME session for login, physical-key, tray, and panel
  claims. Record the revision or package version with each result.

The current package still needs a one-time Enable action; do not describe it
as zero-config installation. Keep README support claims aligned with the
release checklist.
