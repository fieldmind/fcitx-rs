# fcitx-rs: standalone native input-method design

## Goal and scope

fcitx-rs is an independent Rust input-method daemon with its own core, native engines, configuration, and candidate UI. The native Wayland input-method protocol is a first-class frontend. The initial useful sources are keyboard passthrough and Pinyin; optional AOSP Pinyin and Wubi 86 use the same engine contract. No existing input-method daemon may be required for processing keys, maintaining state, or committing text.

The default installation must be usable without editing a configuration file.
Users choose sources and change ordinary preferences in the graphical Settings
window; a missing config uses complete defaults. The versioned TOML format is
for persistence, diagnostics, and automation, not a prerequisite for normal
use. Evaluate new engine features by their behavior in real typing before
adding a user control. Do not require users to assemble schemes or patches to
obtain the expected Pinyin, keyboard, and candidate behavior.
The install command must start the daemon and make a newly launched supported
GTK or Qt text field usable with the default Pinyin source immediately. Test
that exact path with no user config file or manual environment exports. A
running process that already loaded the client module must reconnect after a
daemon restart without closing the application. A process that started before
the module was installed may need to reopen for toolkit plugin discovery;
installation must report that case accurately rather than call it a daemon
restart requirement.

macOS Simplified Chinese input is the interaction baseline: source switching, composition, syllable separation, candidate browsing and selection, punctuation, per-source settings, and panel appearance should be assessed against the corresponding Apple user-visible behavior. The implementation remains an independent Rust service with Linux protocol adapters. Where an Apple behavior depends on macOS APIs, specify an equivalent user outcome for GNOME before implementing it. Keep the previously requested Shift-tap Chinese/English switch as an explicit project shortcut. Do not add features merely to match another Linux input-method framework.

For each user-facing change, record the corresponding Apple behavior, the intended fcitx-rs behavior, any deliberate Linux or project-specific difference, and an observable acceptance test. Apple documentation defines the comparison; recorded behavior in supported GNOME applications decides whether the implementation works. Internal engine design, desktop protocols, package layout, and daemon lifecycle are chosen for Linux correctness and service independence. The Shift-tap shortcut is a deliberate project difference: Apple documents configurable Caps Lock or a dedicated language key for Latin/non-Latin switching, while this project keeps the user's requested Shift tap.

The name `fcitx-rs` identifies this project. Use macOS Simplified Chinese input as the reference for the complete user journey: enabling sources, switching languages, composing and correcting text, choosing candidates, changing settings, and recovering after restart. Do not use C++ fcitx as a feature checklist, UI reference, shortcut specification, ranking target, architecture template, or release gate. Choose Linux implementation details from the protocols actually available to the session. Existing Fcitx-related dictionary source provenance is a licensing fact, not a design dependency. AOSP Pinyin and Wubi 86 are separately requested Linux sources; assess their shared interaction against the same user journey while documenting their engine-specific behavior.

### macOS interaction contract for the GNOME release

| User outcome | Required behavior and acceptance |
|---|---|
| Sources and switching | Settings lists enabled sources and their order; the status menu identifies the active source and changes it immediately. Keyboard switching works in a focused field, and a configured Latin/Chinese toggle preserves the last conversion source. The project default for that toggle is the previously requested Shift tap. Verify physical Shift tap, Shift+letter pass-through, mouse selection, application focus changes, and daemon restart in a fresh GNOME login. Apple documents menu, Control-Space, and configurable Latin/non-Latin switching; the exact Linux key binding may differ when required to avoid compositor shortcuts. |
| Composition and conversion | Pinyin appears as preedit in the target field while a separate candidate panel shows the current conversion choices. Full spelling, apostrophe syllable boundaries, abbreviated spelling, and mixed full/abbreviated spelling yield deterministic phrases. Fixed fixtures include `xi'an` → `西安`, `zg` → `中国`, and `beijingdx` → `北京大学`. Backspace, Escape, focus transfer, and reset have defined effects and must not commit to a stale context. |
| Candidate interaction | The panel follows the caret without taking focus. Arrow keys move the highlight; number keys and Space select candidates; keyboard paging and both horizontal and vertical layout are available. Candidate order changes after an explicit selection and survives restart. Test GTK3, GTK4, Qt Widgets/Quick, and native input-method-v2 where supported, with scale 1 and 2 screenshots and keyboard traces. Pointer selection and wheel paging remain supported, optional interaction paths. |
| Settings and appearance | One application exposes per-source controls, candidate orientation and font size, punctuation width, user words, and learning controls. The Rust painter and bundled font produce the candidate pixels independent of GTK/Qt themes. A changed setting updates the active panel without restarting the daemon and persists across login. |
| Everyday text | Chinese/ASCII punctuation and half/full-width output are consistent across frontends. User words can be added, removed, and selected from the candidate list. Password fields never show composition or leak surrounding text to the service. |

Apple also documents structural Pinyin, stroke entry, predictive completion, fuzzy spelling, and dialect options. These are potential later features, not silent release requirements. Record each as an explicit product decision and measured gap before implementation. A visual resemblance alone does not satisfy the keyboard, focus, selection, or persistence requirements above.

The whole fundamental service, not just its conversion library, must remain desktop and distribution agnostic. It must start headlessly with no display server, GTK, Qt, GNOME Shell, KDE service, systemd user manager, or distribution package installed. It owns input contexts, conversion, selection history, configuration, and the authoritative panel model. A frontend adapter may translate protocol events, report output geometry, and provide a popup surface, but it may not own conversion state, theme state, font selection, or source policy. The shared Rust panel renders from a bundled font and an application palette. A Wayland adapter reports physical output modes, integer buffer scales, and compositor logical output geometry when `xdg-output` is available; absence or failure of that adapter must not prevent the service from handling IPC input. Toolkit or distribution theme settings do not change candidate pixels. The iced Settings application uses the same bundled font and its own fixed theme.

Chinese versus ASCII punctuation and half-width versus full-width ASCII are service configuration. The core applies them before returning commit effects, so GTK, Qt, and native Wayland clients receive the same text for the same source and key event. Modified shortcuts remain raw key events. These policies do not belong to a desktop module.

Native Wayland support and stock GNOME coverage are distinct requirements. A compositor can accept a native input-method client only if it exposes and authorizes a matching protocol. A registry probe must establish which protocol is available, and an activation test must establish that it works. If the target GNOME session does not expose a native input-method endpoint, fcitx-rs cannot make a regular Wayland toplevel into an input method. GNOME application coverage must then come from independently implemented client-side input modules or an explicitly maintained compositor bridge. The release notes must name which applications work; they must not imply universal native Wayland coverage.

## Architecture

```
Wayland text-input client ─> compositor ─> native IM frontend ─┐
GTK/Qt client module ──────> local IPC ────────────────────────┼─> runtime ─> core ─> engine
X11/XWayland client ────────> XIM frontend (later) ────────────┘              │
                                                                            effects
```

- `fcitx-core`: deterministic context, focus, composition, hotkey, candidate, and engine-selection state. It owns no sockets, windows, or protocol objects.
- Native engines: Pinyin, AOSP Pinyin, and Wubi 86; keyboard passthrough is a non-converting source. Engines receive normalized events and return ordered effects. Dictionary provenance, license, format, and import process must be documented.
- `fcitx-wayland`: connects as a native input method when a supported compositor offers an input-method endpoint. Owns seat activation, keyboard grab, serials, surrounding text, commits, and compositor-positioned popup surfaces.
- Client-side modules: where native compositor integration is unavailable, modules inside GTK and Qt clients communicate with fcitx-rs over its own versioned local IPC. They own focus and caret information and render candidate popups in the client process. GTK and Qt modules have native ABI boundaries even if the daemon remains Rust.
- `fcitx-service`: owns the IPC event loop, engine registry, configuration, learning persistence, logging, startup, and shutdown without importing a desktop or distribution API.
- User dictionary entries and learned ranking belong to the fundamental core and versioned configuration path. Session adapters receive candidate snapshots and never maintain their own lexicon; a desktop change therefore cannot change conversion results.
- `fcitx-frontend`: desktop-independent contract for placement, frontend source changes, and configuration updates. `fcitx-daemon` chooses the headless or Wayland implementation and supplies it to the service.
- Optional XIM frontend: serves X11 and XWayland clients without changing the core contract.

The daemon must select one input path per client to avoid duplicate key handling. A direct client module and compositor path must never both commit for the same key event.

The dependency direction is `core/engines -> service and frontend contract -> adapters -> desktop integration and packages`; lower layers must never import higher layers. The `fcitx-service` crate now owns the IPC runtime and imports no Wayland, GTK, Qt, desktop, or distribution package API. The daemon binary has an optional Wayland feature: `cargo build -p fcitx-daemon --no-default-features` produces the same IPC and engine service without Wayland, Cairo, Fontconfig, or X11 linkage, and the headless learning/restart gate passes with desktop-session variables removed. The `fcitx-frontend` crate defines the service boundary: a frontend reports candidate placement and source changes, and receives source and configuration updates. The `fcitx-adapter-wayland` crate owns discovery, output snapshots, native seat binding, and event dispatch outside the IPC thread. Fake compositors that stall before discovery or after advertising a native endpoint do not prevent IPC conversion. The adapter owns its seat contexts and synchronizes engine preference and configuration with the IPC service; selection history is shared across both. A real labwc gate has passed engine control and compositor restart after this split. The daemon entry point still contains Wayland-specific diagnostic commands, which are adapter diagnostics rather than conversion policy. Debian, Ubuntu, and other packages install the same functional service and adapters without distribution branches in conversion code. GNOME toolkit and native Wayland tests must still exercise the same engine fixtures and selection history.

## Core contract

Context IDs include a monotonically increasing generation. Only a focused, live context may commit. On client-module focus transfer, the core finalizes the outgoing composition and tags its effect with the outgoing context. The daemon routes each effect to its owning connection. GTK may ignore a commit delivered during window deactivation, so GTK3 and GTK4 hold that outgoing commit in the owning input context and deliver it on the next key after the widget regains focus. The daemon also retains cross-context effects while the client remains connected. This delayed delivery is a release limitation to revisit if immediate focus-loss commits are required. Native Wayland deactivation cancels composition because the compositor has already detached the target. An explicit toolkit reset discards unfinished composition through `CancelFocus`, then restores focus so the next key starts cleanly. Client disconnect retires its context. Stale events cannot act on a replacement context.

Each native seat owns its focus, composition, and candidate context. The selected engine is a daemon-wide preference: tray or settings control changes every seat, and a native-seat hotkey updates desktop control status and the other seats. The daemon applies engine changes through each seat's own core instance so one seat cannot receive another seat's pending commit.

Normalize key symbol, hardware code, modifiers, press/release, and repeat at each frontend boundary. Core events include focus, key, surrounding-text update, cursor rectangle, reset, engine switch, candidate selection, and paging. Core returns ordered one-shot effects for commit, deletion, and key forwarding, plus UI state for preedit, auxiliary text, and candidates. Keep UTF-8 byte offsets distinct from character and grapheme positions. The native frontend forwards unhandled raw keys through its virtual keyboard. A GTK client module emits printable forwarded text through the toolkit IM commit signal and lets nontext or modified keys continue to the application.

## Native Wayland frontend

Start with `zwp_input_method_manager_v2` on a compositor that actually offers it. Bind one input-method object per supported seat; handle activate/deactivate/done, serial-sensitive commits, keyboard keymap and modifiers, keyboard grab, popup role, scale, damage, buffer release, and cleanup. Check whether other compositor families require a different supported input-method protocol before claiming compatibility. Do not infer support solely from `wl_registry` or from the presence of text-input-v3, which is the application side of the protocol.

KWin's current source creates a dedicated Wayland connection for its selected input-method process, passes its file descriptor in `WAYLAND_SOCKET`, and reserves the input-method-v1 and input-panel-v1 interfaces for it. An ordinary registry probe on the isolated KWin 6.7.5 virtual backend still lists input-method-v1, so visibility is not evidence of authorization; it varies with implementation and version. The v2 frontend cannot serve KDE native text input. The separate `fcitx-kwin` process binds v1, grabs its keyboard, forwards key requests to the existing fcitx-rs daemon over IPC, and creates an input-panel-v1 overlay. It neither starts a second engine nor owns independent composition state. The adapter tracks the popup surface's output scale and rerenders the shared Rust panel buffer when the scale changes; the private protocol mock checks a live 1-to-2 scale transition. `check-kwin-native.sh` proves real KWin 6.7.5 activation, overlay role, buffer attachment, and commits into a Wayland text-input-v3 client and Qt 6 QLineEdit through KWin keyboard-grab events generated by its isolated fake-input test protocol. The same virtual backend also checks Qt field focus transfer and daemon restart plus GTK3/GTK4 native Wayland preedit, commits, and panel buffer attachment. Add a Plasma session gate with physical keys, panel geometry, GTK fields, focus transfer, restart, and single-daemon state. The isolated compositor test does not establish behavior with a physical keyboard in a Plasma session. Do not select the adapter in the user's KWin session until these checks pass.

Use the protocol's popup surface role for candidate placement. An unrelated `xdg_toplevel` cannot be positioned at another client's caret. `xdg_dialog_v1` without a parent from the same client is not an anchoring mechanism. Remove `CandidatePanel` and `DialogAnchored` modes from production logic until their protocol behavior is implemented and verified.

## Client modules and local IPC

The daemon listens on a user-owned Unix socket with peer-credential checks and a versioned request/response schema. The module creates a context, reports focus and cursor position, forwards key events, and applies commit/preedit/deletion effects. It destroys the context on client exit. Define reconnection, timeout, ordering, and backpressure behavior. Neither module nor daemon may block indefinitely on the other.

The GTK4 module is the priority and is built and tested first; the GTK3 module follows as a secondary target. GTK4 has no separate im-module ABI — the GIO module loader resolves the `g_io_*_load` symbol on the version-suffixed scan path — while GTK3 resolves the four `im_module_*` symbols. The Qt module must account for its C++ plugin ABI and supported Qt versions. Native code is permitted at these narrow toolkit interfaces; Rust remains the core and engine implementation. Render a client-owned popup for candidates when the compositor gives no native popup role. A standalone daemon-owned Wayland toplevel is only a debug view.

## Input panel and desktop controls

The panel must show the typed composition in a distinct input area above the candidates, the active engine, selection keys, and page state. It must never steal keyboard focus from the target text field. On a compositor exposing input-method-v2, render it into that protocol's popup surface. On stock GNOME Wayland, the GTK4 module uses an application-owned popover and GTK3 uses an application-owned popup window positioned from the caret through GDK. GTK3 uses a movable subsurface at ordinary scale and a compositor-constrained popup at high DPI; when the caret moves at high DPI, the module recreates the constrained popup at its new position. An isolated Wayland fixture verifies movement, complete visibility, and pointer selection at output scale 2. GNOME client modules report their focused monitor's logical height to the core, which adjusts vertical page size per context and retains the absolute selection. Current-session GNOME captures at scales 1, 1.5, and 2 show complete GTK3/4 and Qt Widgets/Quick vertical panels and footers after a live appearance change. GNOME multiple-monitor placement and physical keyboard acceptance remain open; the fresh-login path passed, and pointer selection is optional. An unrelated daemon-owned Wayland toplevel cannot be positioned at another application's caret. Keep panel state, colors, shape, and rendering code in Rust, with the GTK3 C shim limited to its ABI boundary. Suppress toolkit chrome so distribution GTK/Qt themes cannot recolor or frame the candidate pixels.

The Qt 6 client shim uses QtGui's raster window for a client-owned, caret-adjacent tooltip in both Widgets and Quick applications. The `fcitx-panel` Rust crate paints its image, shared with the native input-method-v2, KWin v1, GTK3, and GTK4 popup paths. Qt copies those pixels into a QtGui image; GTK3 wraps them in a Cairo image surface, and GTK4 paints them in a drawing area. Each toolkit keeps only its required client-owned window role and caret placement. Input state lives in the Rust daemon.

Toolkit selection must preserve KWin's native route. The persistent environment drop-in installs GTK module search paths but does not force `GTK_IM_MODULE`; GNOME's GTK setting selects the client module after a fresh login, while GTK on KWin can select its Wayland context. For immediate activation in an already running GNOME session, `activate-user.sh` sets `GTK_IM_MODULE=fcitx-rs` only in the systemd user manager's current environment. The installer records the prior manager values and uninstall restores them. Applications that inherited the old Shell environment may still need to restart; the current-session manager override does not rewrite existing processes. Qt still needs `QT_IM_MODULES=fcitx-rs;wayland` for GNOME. On KDE Wayland, when `kwinrc` selects an existing input-method desktop file, the fcitx-rs Qt plugin declines creation so Qt selects its Wayland input context. Without a selected KWin input method, the Qt client module remains available. The isolated KWin gate must exercise the plugin-installed case, not only Qt with the plugin absent.

The standalone configuration window uses Iced with its Wayland-capable software renderer and shares the versioned Rust configuration crate with the daemon. The input-method popup has a different surface role from an ordinary desktop window, so neither Iced nor Slint's standard window runner may replace its Wayland protocol code. Keep the candidate state in Rust and use the native popup role or the application-owned GTK/Qt surface required by each frontend. The shared Rust panel painter supplies pixels to native v2, KWin v1, Qt, GTK3, and GTK4 client-owned windows. Neither toolkit supplies a GNOME Shell top-bar indicator or grants cross-client caret positioning by itself. Both can open ordinary Wayland windows on GNOME and KDE, but changing the settings toolkit would not unify compositor input-method protocols. Engine, context, candidate, and selection state remain in the Rust daemon; desktop-specific adapters only translate protocol events and present Rust-owned state.

Use the existing `wayland-client` and `wayland-protocols` stack for both native Wayland adapters. It keeps protocol handling in Rust while supporting the different input-method and popup protocols exposed by the compositor. Smithay Client Toolkit's input-method-v2 helper currently omits keyboard grab and popup surface, so it cannot replace this code as a complete input-method client. The shared runtime and engine remain independent of either desktop; GNOME's unavailable compositor endpoint still requires application-side GTK and Qt modules.

A Rust StatusNotifierItem process supplies the input-source indicator and engine menu when the desktop runs a StatusNotifierItem host; the tested Ubuntu GNOME session has one. It talks only to fcitx-rs's own control API. The indicator must register in the current session after installation. A GNOME Shell extension provides a top-bar view when the Shell has no StatusNotifierItem host; it queries and controls the Rust daemon and holds no input-method state. GNOME Shell must discover a newly installed extension before this fallback appears, which may require a new Shell session. Installation must start the daemon immediately and update the user service manager's GTK module environment. Users must not be asked to export variables or log out merely to start the daemon. Existing applications may need to be relaunched to load a new GTK module; the release test must distinguish that from a daemon restart.

## Runtime, configuration, and reliability

Use one clearly owned event loop for Wayland, local IPC, timers, signals, and configuration reload. Keep dictionary loading and indexing off the key path. Bound composition length, candidate count, messages, queued effects, and outstanding candidate-popup SHM buffers by both count and total bytes. On compositor loss or client disconnect, release resources and clear the affected context. Recover or exit with a diagnosable status.

The installed login entry invokes the packaged activation script. When a user systemd manager is reachable, that script starts `fcitxd` with `Restart=on-failure`; an intentional signal shutdown exits cleanly, while a fatal event-loop error exits nonzero so the manager can restart it. When no user manager is reachable, activation starts the daemon directly. A live GNOME crash-restart test proves the supervised path in the current session. Fresh-login startup remains a separate release gate because restarting a daemon in an existing session does not prove that login propagated the toolkit environment or loaded the modules.

The installer must use the same user-manager availability test as activation. The direct path keeps the native Wayland daemon usable without systemd, but automatic GNOME GTK and Qt module discovery currently relies on the systemd user environment. State that session limit in user documentation; do not ask users to export module variables manually.

Use versioned TOML configuration. Validate a new config before replacing the active one. Invalid reload leaves the previous valid config active. Document engine IDs, hotkeys, page size, and per-engine settings. Provide reproducible dictionary build/import steps and redistribution evidence.

## Delivery gates

| Gate | Deliverable | Acceptance evidence |
|---|---|---|
| M0 | Correct the scaffold and diagnostics | Workspace build, format, tests, and Clippy pass. Remove invalid protocol downloads, obsolete panel probes, and false overlay claims. README accurately states what works. |
| M1 | Core and deterministic demo engine | Headless tests cover focus, stale contexts, Unicode cursor offsets, commit order, reset, engine change, unhandled keys, hotkeys, candidate selection, and paging. |
| M2 | Native Wayland input-method spike | On a compositor that exposes a supported endpoint, a controlled text client can focus, send keys, receive preedit and commit, and display candidates at the caret. Record compositor version and protocol trace. |
| M3 | Complete native Wayland frontend | Activation/deactivation, serials, keyboard grab, surrounding text, popup lifecycle, scaling, disconnect, and restart pass real-session tests. |
| M3K (next release) | KDE native Wayland adapter | KWin launches the input-method-v1 adapter over its private `WAYLAND_SOCKET`; Qt and GTK fields receive preedit, commit, and a caret-positioned candidate panel through the existing daemon and engine. Run `scripts/check-plasma-live.sh` in a fresh Plasma Wayland session for physical keys, toolkit focus, restart, and single-daemon checks; visually verify panel position at the caret. The script has not passed in an actual Plasma session. |
| M4 | Independent client modules for the target GNOME session | With no native compositor endpoint, GTK3 and GTK4 applications type through fcitx-rs over its own IPC, including preedit, commit, candidates, focus transfer, and restart. Qt support has a separate ABI and smoke-test gate. |
| M5 | Native Pinyin and direct input | Licensed dictionary, composition, apostrophe syllable boundaries, paging, selection, punctuation, correction, and direct key forwarding pass fixed fixtures and interactive tests. Assess each user-visible behavior against the Apple Simplified Chinese input baseline above and record deliberate differences. |
| M6 | Installable release | The Docker-built Debian package, activation and rollback, user docs, diagnostics, and supported-application matrix pass. No existing input-method daemon is required. Remove the one-time Enable step before claiming zero-config installation. |

The revised release gate also requires immediate daemon activation after installation, an input-source indicator in GNOME's top bar, a visible composition area in every candidate panel, and uninstall that restores the user's prior desktop state without manual environment commands. Prove each item in a live GNOME session as well as in isolated install tests.

Each gate needs a delivery note with changed files, commands, protocol traces or manual procedures, results, and remaining risks. Compilation or a registry snapshot alone cannot close a runtime gate. Prioritize M0 and M1, then prove M2 on a supporting compositor and M4 on the target GNOME session. Work on engines and packaging after the relevant input paths are demonstrated.

## Verification matrix

- Automated: format, workspace build/tests, Clippy, core and engine fixtures, IPC protocol tests, parser and buffer bounds, dictionary license checks.
- Native Wayland: at least one compositor with an advertised and activated input-method endpoint, plus a text-input client; verify key ordering, serials, popup position, scaling, and disconnect.
- GNOME client modules: GTK3 and GTK4 text fields, password fields, non-ASCII surrounding text, application switching, focus loss, candidate popup position, daemon restart, and high-DPI behavior. Qt is tested separately when its module is delivered.
- Performance: measure key-to-effect latency and memory on representative Pinyin input after correctness; set numeric targets from a baseline.

## Protocol references

- [Native Wayland input-method-v2 protocol](https://wayland.app/protocols/input-method-unstable-v2)
- [Smithay Client Toolkit input-method-v2 implementation status](https://docs.rs/smithay-client-toolkit/latest/smithay_client_toolkit/seat/input_method/index.html)
- [KWin input method launch and private connection](https://github.com/KDE/kwin/blob/master/src/inputmethod.cpp)
- [KWin Wayland interface filter](https://github.com/KDE/kwin/blob/master/src/wayland_server.cpp)
- [KDE fake-input test protocol](https://github.com/KDE/plasma-wayland-protocols/blob/master/src/protocols/fake-input.xml)
- [Wayland text-input-v3 protocol](https://wayland.app/protocols/text-input-unstable-v3)
- [Apple Simplified Pinyin behavior](https://support.apple.com/zh-hans/guide/chinese-input-method/cimpys11836/mac)
- [Apple Simplified Chinese input settings](https://support.apple.com/zh-hans/guide/chinese-input-method/cim21aa5fa50/104/mac/27)
- [Apple candidate window behavior](https://support.apple.com/zh-hans/guide/chinese-input-method/cim12992/104/mac/27)
- [GTK module search path](https://docs.gtk.org/gtk4/running.html)
- [Slint custom window adapter](https://docs.slint.dev/latest/docs/rust/slint/platform/trait.WindowAdapter)
- [Iced winit runner](https://docs.iced.rs/iced_winit/index.html)
- [StatusNotifierItem protocol](https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem/StatusNotifierItem/)
- [ksni Rust implementation](https://github.com/iovxw/ksni)
