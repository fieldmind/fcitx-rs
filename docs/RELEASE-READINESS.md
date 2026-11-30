# 0.2.0 release checks and limits

Version 0.2.0 targets one GNOME Wayland display. Its own Rust daemon handles
Pinyin, AOSP Pinyin, Wubi 86, keyboard input, composition, and candidates.

## Verified

- The tagged GitHub Actions run must pass Rust tests, GTK3/4 and Qt 6 typing,
  native Wayland integration, and Debian Docker build plus LXC install and
  purge before the release job publishes assets.
- Arch Linux and Fedora 45 release jobs build packages and check installation,
  the daemon version command, and removal in their respective containers.
- Earlier development packages passed an installed GNOME Wayland login with
  physical keyboard typing in GTK3/4 and Qt Widgets/Quick, candidate panels,
  Shift switching, and the top-bar indicator. This does not establish that
  the exact 0.2.0 artifacts passed those desktop checks.

## Known limits

- Each user must run **Enable fcitx-rs Input Method** once after installing
  the system package. No manual environment variables or logout are needed
  for newly opened supported applications.
- Arch Linux and Fedora package checks do not include a real GNOME login or
  desktop typing. Test those artifacts in real sessions before recommending
  them for general use.
- The Qt 6 plugin uses a private ABI and must match the Qt version installed
  by the distribution. Extended desktops and Plasma are outside 0.2.0.
- Debian archive upload is separate from the GitHub `.deb` release asset.
  The Rust dependency inventory records declared licenses; it is not a legal
  review of every binary linkage on every distribution.
