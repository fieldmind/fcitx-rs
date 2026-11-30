# Changelog

All notable changes to fcitx-rs are documented here. The current
`0.2.0-dev` work is unreleased, and this checkout has no release tag.

## Unreleased

- The first GNOME release now explicitly supports a single display.
  Extended-desktop candidate placement and monitor hotplug are deferred.
- The upgraded installation passed a new GNOME Wayland login with GTK3/4,
  Qt Widgets/Quick, tray registration, candidate windows, and source notices.
  Physical GTK3/4 typing, Shift switching, Tab focus transfer, and keyboard
  candidate selection committed exact expected text after that login. Qt
  Widgets/Quick physical `shi,` typing also committed exact `是，`.
- GTK4 now waits for window deactivation to settle before delivering an
  outgoing composition, so switching between GTK3 and GTK4 applications
  preserves the old field's text. The GNOME fixture keeps both windows open,
  verifies focus on return, and checks exact `是，` in both directions.
- The current GNOME Qt 6 gate now checks that open Widgets and Quick fields
  recover after the fcitx-rs daemon restarts during preedit.
- GTK3 X11 input contexts can now show the candidate popup when their
  client GdkWindow has no GtkWidget owner, as in Chromium-style clients.
  The popup follows the caret using X11 transient placement; the new
  foreign-window fixture passes on Xvfb and GNOME XWayland at scale 2.
- Qt 6 candidate and source-notice windows now request an alpha buffer and
  clear their backing store before drawing the Rust image. Current GNOME
  Widgets and Quick captures no longer show the opaque black rectangle around
  their rounded panels.
- Defined zero-configuration typing as the installation UX requirement. The
  isolated user-install gate now verifies that a fresh profile has no config
  file and that the installed daemon converts `shi,` to `是，` with defaults.
  Documentation distinguishes reconnecting an application that already
  loaded the module from discovering a newly installed module in an existing
  process.
- IPC schema 11 sends key-driven input-source changes to GTK3, GTK4, and Qt 6
  clients. Each shows a brief, non-interactive source label beside the caret,
  painted with the bundled font and project theme. Isolated Wayland input and
  screenshot gates passed for all three client families; native Wayland and
  real GNOME placement remain separate release checks.
- The GNOME indicator and Rust tray distinguish the built-in and AOSP Pinyin
  sources. Settings groups source options, appearance, shortcuts, and user
  words, shows an illustrative candidate preview and unsaved status, and
  defaults to five candidates per horizontal page.
- GTK4 fields marked PRIVATE now retain conversion and candidate selection
  without adding their text to personalized learning history. The policy is
  scoped to each input context and follows daemon reconnection or a change
  in the field's input hints.
- Refined the Iced Settings window with a blue accent, neutral controls, compact text, and grouped source and option panels; retained the bundled font and application-owned theme.
- Settings now has a confirmed clear action for learned candidate order.
  The daemon removes selection ranking, preserves custom words, updates open
  candidates, and persists the reset; `fcitxd learning clear` exposes the
  same control to scripts.
- The source installer and uninstaller now accept ordinary spaces in the
  user's home path. Desktop launch commands quote that path, and the full
  isolated install, Qt/GTK typing, upgrade, and rollback gate runs from a
  spaced private directory. Paths with characters that cannot be represented
  safely by the current launchers or input-module path lists are rejected.
- IPC schema 10 lets GTK3, GTK4, and Qt 6 client modules report the focused
  output's logical height. The core limits vertical candidate rows per
  context so the footer remains visible at GNOME scales 1, 1.5, and 2 while
  preserving the selected candidate during layout changes. Client modules
  refresh that height before a key after a monitor move or daemon reconnect.
- The Iced Settings window keeps Save and apply, Restore defaults, and
  save status visible below the scrolling source controls. The fixed
  footer uses an opaque background and gives Restore defaults a secondary
  visual treatment.
- IPC schema 9 adds a refresh request for open client candidate windows.
  Installed GNOME GTK3/4 and Qt 6 Widgets/Quick windows now repaint a
  changed theme and layout before another key is pressed.
- The local binary package builder can include a Qt 6 plugin compiled with
  the target distribution's matching private headers. It records the exact
  Qt private ABI and shared-library dependencies; a clean Ubuntu 26.10
  container installed, verified, exercised, and purged the Qt-enabled package.
- The shared Rust candidate painter now reports hit regions, and the IPC
  service checks the displayed composition, page, and text before accepting
  a pointer selection. GTK3/4 and Qt 6 Widgets/Quick candidate double-clicks
  and wheel paging pass isolated real Wayland pointer tests. The native
  input-method-v2 popup also accepts double-clicks and wheel paging through
  its seat pointer. Pointer selection was introduced in protocol version 8.
- Added `-`/`=` and `[`/`]` candidate page shortcuts to the shared
  input core, following the macOS candidate-window keys with a documented
  page-based panel difference. Core, IPC, GTK3/4, Qt Widgets/Quick, and
  native input-method-v2 Wayland typing gates pass.
- AOSP Pinyin and Wubi 86 now pass real GTK3/4, Qt Widgets/Quick, and
  native Wayland typing tests with composition and candidate popups.
- The daemon now advertises its IPC socket after startup completes, so
  control clients do not time out while optional dictionaries load.
- Configuration reload prepares optional engines on a bounded background
  worker and applies the most recent request without blocking input.
- Punctuation can now be set for each Chinese conversion source in Settings;
  the existing global value remains the default for older configurations.
- Candidate arrows now move a highlighted selection in horizontal or
  vertical layout; Space and Enter commit that selection. The core,
  IPC, and shared Rust panel carry one selection state. Both layouts
  passed isolated Wayland typing in GTK3/4, native input-method-v2,
  and Qt 6 Widgets/Quick.
- Repeated focus reports for the already focused context preserve its
  composition and candidate selection while resending the current UI
  snapshot. A regression test covers this behavior.
- Added a per-source horizontal or vertical candidate window choice in
  Settings, carried through the daemon to native Wayland, GTK, and Qt panels.
- Added independent AOSP Pinyin and Wubi 86 table engines with pinned
  source data, reproducible conversion, and end-to-end daemon control
  checks. Direct input is displayed as Keyboard (ABC), a passthrough
  source rather than a conversion IME.
- Replaced the settings order picker with a source list, add/remove and
  reorder controls, and options for the selected source. The tray and
  GNOME fallback list enabled sources.
- Added a local Debian binary builder, per-user opt-in activation, and
  a Debian source packaging and ITP draft. Debian archive upload is
  pending dependency, licensing, maintainer, and live acceptance work.
- The current installer targets GNOME and native input-method-v2
  compositors. It no longer packages or registers the experimental KWin
  adapter; its source and isolated tests remain for a later Plasma release.
  Upgrades refuse to remove a legacy adapter while KWin selects it.
- Marked the active source as `0.2.0-dev`; `fcitxd --version` now reports
  that build version and unknown commands fail with usage guidance.
- The daemon now publishes its IPC socket pointer with an atomic rename,
  so a client reading during restart cannot observe a partly written path.
- Installation reports when Qt support is omitted and refuses an upgrade
  that would silently remove an existing Qt client module because its
  matching private development headers are unavailable.
- Simplified the README to show supported desktop paths, source
  installation, and the remaining release gates first. Moved private
  compositor commands and developer-only environment knobs to
  `docs/DEVELOPMENT.md` so they are not mistaken for user setup.
- Built a standalone Rust input method daemon with its own versioned local
  IPC, direct input and Pinyin engines, configuration reload, and a vendored
  dictionary with provenance checks.
- Added a native Wayland input-method-v2 frontend. On the tested labwc and
  Sway versions it handles typing, preedit, candidate popups, focus changes,
  and compositor restart; the Sway gate also covers two independent seats.
- Added GTK4 and GTK3 client input modules for compositors without a native
  input-method endpoint. Both pass real-key Wayland typing, preedit, candidate,
  focus, and daemon-restart gates on private labwc.
- GTK3 and GTK4 now render candidates with the same Rust panel painter as
  native Wayland, KWin, and Qt. Their toolkit popovers retain caret placement;
  both passed private Wayland and installed GNOME typing. Scale-2 captures
  show the complete panel on both GTK paths.
- GTK3 and GTK4 now commit ordinary printable text directly while the daemon
  is unavailable, and clear stale preedit and candidates. The real Wayland
  gate verifies normal and password fields still type with the daemon stopped.
- Verified both modules on stock GNOME Wayland with Mutter-injected keys and
  fixed cross-application focus routing so an outgoing commit stays with its
  own field until that field receives its next key.
- Added a user-local installer, autostart registration, uninstall rollback,
  application support matrix, and isolated release-artifact checks.
- Source installation now builds from the checked-in Cargo lockfile while
  allowing Cargo to fetch missing crates on a fresh machine.
- Source installation and the optional Qt plugin build now copy artifacts
  from Cargo's configured target directory when `CARGO_TARGET_DIR` is set.
- Added a Rust/Iced settings window using the daemon's shared configuration
  schema. It saves atomically, reloads the resident daemon, appears in the
  desktop application menu and status tray, and runs as a Wayland window.
  The same window maps and saves configuration through Ctrl+S on isolated
  real KWin Wayland as well as on the tested GNOME session.
- Pinyin now continues composing at dictionary phrase boundaries instead
  of forwarding the first letter of the next phrase. Installed GNOME GTK3
  and GTK4 fields and KWin's native Wayland adapter all commit
  `你好世界` from `nihaoshijie` plus Space.
- Added a GNOME Shell 51 top-bar indicator for sessions without a
  StatusNotifierItem host. It reads and switches the Rust daemon's engine;
  input state remains in Rust. The user installer enables it and restores
  the prior extension selection if activation fails. A fresh nested Shell
  loads it. The fallback now hides only when the status host has registered
  the fcitx-rs tray item, while real fresh-login acceptance remains pending.
  Install and uninstall now retain whether its UUID was previously enabled;
  failed activation restores only that UUID instead of overwriting the
  complete GNOME extension list.
- The live GNOME acceptance check now accepts the installed Shell indicator
  when no status-item host displays the Rust tray, and verifies that a tray
  host has actually registered before treating its item as visible.
- Added an IPC request to discard composition when a compositor detaches the
  text target, with an end-to-end check for delayed commits; the wire schema
  is now v7. An experimental KWin v1 adapter now binds the private socket,
  forwards keys to the resident daemon, and renders an input-panel-v1 popup;
  a private-protocol wire check also verifies fallback keys and daemon
  restart recovery. Isolated real KWin 6.7.5 now delivers fake-input keys
  through its keyboard grab to the adapter and commits Chinese text into
  text-input-v3 and Qt 6 QLineEdit fields. The isolated KWin gate also
  checks Qt focus transfer and same-field daemon restart, plus native Wayland
  preedit, commits, and panel buffers for GTK3/GTK4 fields. Plasma physical-key
  and panel-placement acceptance remain pending.
- Stock GNOME Wayland physical-key typing and fresh-login activation are still
  pending. See `DESIGN.md` before making
  a release claim.
- Measured IPC Pinyin key-request latency and daemon memory in
  `scripts/perf-baseline.sh`. The baseline does not cover physical-key delivery or
  candidate rendering.
