# First release checklist

Target: standalone fcitx-rs on one GNOME Wayland display. Default Pinyin and
Keyboard (ABC) should work in newly opened supported GTK3/4 and Qt 6 fields
without editing configuration or exporting environment variables. Plasma,
extended desktops, and Debian archive upload are later work.

## Verified locally

- Docker-built package `0.2.0~dev20261129-2` passed LXC installation,
  upgrade, file verification, daemon IPC, disable, and purge checks.
- After host upgrade and a fresh GNOME login, the installed daemon, GTK3/4 and
  Qt Widgets/Quick modules, candidate panels, and top-bar indicator worked.
  Physical `shi,` typing committed exact `是，` in all four frontends. GTK3/4
  also passed Shift switching, Tab focus transfer, and keyboard candidate
  selection.
- Isolated labwc and Sway runs passed native input-method-v2 typing and panel
  tests. These do not establish GNOME or Plasma support by themselves.

## Before a public release

- Remove the one-time per-user **Enable fcitx-rs Input Method** requirement
  after package installation, then test a clean GNOME account with no manual
  environment setup or login cycle.
- Verify disable, package removal, and prior desktop selection after a new
  GNOME login.
- Rebuild the final source and package from one revision; rerun CI, LXC, and
  installed GNOME checks on those exact artifacts.
- Check the Arch and Fedora packages in real GNOME sessions. Their release
  jobs verify package installation and the daemon CLI, not desktop typing.
- Finish the binary dependency and data-license review, choose a final
  version, update the changelog, and publish the tested artifacts and source.

**Verdict: not ready for public release.** Keep test results tied to the
specific source revision or installed package that produced them.
