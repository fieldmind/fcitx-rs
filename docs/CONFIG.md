# Configuration reference

For normal use, install fcitx-rs and open **fcitx-rs Settings** from the
application or status-item menu. The default Pinyin and Keyboard (ABC) sources
work without creating this file. Settings exposes the supported source and
appearance choices. This document describes the stored format for advanced
users, diagnostics, and automation.

fcitx-rs reads `$XDG_CONFIG_HOME/fcitx-rs/config.toml`, or
`~/.config/fcitx-rs/config.toml` when `XDG_CONFIG_HOME` is unset.
`FCITX_RS_CONFIG` can point to a specific file for an isolated session.
An absent default file uses the defaults below. An explicitly named
missing file, malformed TOML, unknown field, or invalid value prevents
startup. Run `fcitxd check-config` before starting the daemon.

Open **fcitx-rs Settings** from the desktop application menu or
**Settings…** from the fcitx-rs tray menu. The launcher runs
`~/.local/share/fcitx-rs/bin/fcitx-settings`. The Rust/Iced settings
window edits this same schema and asks a running daemon to reload when
you save. If the daemon is stopped, the saved settings take effect at
its next start. The editor rewrites the TOML file, so comments in that
file are not preserved. Ctrl+S also saves and applies settings.

The file has schema version 1. For example:

```toml
version = 1
engines = ["pinyin", "direct"]
text_width = "half"

[candidate_window]
pinyin = "horizontal"

[pinyin]
page_size = 5
max_input_chars = 16

[hotkeys]
switch_engine = "Ctrl+Space"
toggle_direct = "shift"

[punctuation]
style = "chinese"

[punctuation.by_source]
pinyin = "chinese"
```

Run `~/.local/share/fcitx-rs/bin/fcitxd reload` or send SIGHUP to the
resident daemon to request a reload. The daemon prepares changed engines
off the input thread and keeps the current configuration active until
preparation finishes. Changing the enabled engines or Pinyin engine
parameters commits open composition once, keeps client context IDs and focus,
and refreshes candidate state. Changing appearance, candidate orientation,
punctuation, or shortcuts preserves open composition and the selected
candidate. Native Wayland updates its open popup on reload; visible GTK and
Qt popups poll for presentation changes and repaint without another key.
An invalid reload leaves the active settings
in place and writes a diagnostic to stderr. The config file is read and
validated before the engine registry changes.

## Engines

| Engine   | Behavior |
|---|---|
| `pinyin` | Pinyin-to-hanzi conversion over the bundled dictionary. |
| `aosp-pinyin` | Independent Rust conversion over the AOSP PinyinIME dictionary; this is not the proprietary Google desktop IME. |
| `wubi` | Wubi 86 four-letter shape codes from the Fcitx5 Wubi table. |
| `direct` | Keyboard (ABC) passthrough by default; optional full-width ASCII conversion. This is a keyboard source, not a conversion IME. |

`engines` is an ordered, nonempty list of up to four unique sources
from the table above. The first is initially active. The default list
remains `pinyin`, `direct`; add other sources in Settings. `switch_engine`
accepts `disabled` or one or more of `Ctrl`, `Shift`, `Alt`, `Super`
followed by `Space`, for example `Alt+Space`.
`toggle_direct` accepts `shift` (the default) or `disabled`. When `direct`
and a conversion source are both enabled, a Shift tap toggles between
Keyboard (ABC) and the last selected conversion source if enabled.
Holding Shift while typing another key leaves the source unchanged.
Settings exposes this choice under **Switch between ABC and the last
Chinese source**. Saving it reloads both the IPC service and native Wayland
seats without a daemon restart.

In Settings, select a conversion source and set **Candidate window** to
**Horizontal** or **Vertical**. The choice is saved per source under
`[candidate_window]`; omitted sources use horizontal. The keyboard source
has no candidate window. Horizontal lays candidates in one row; vertical
stacks them. Both GTK and Qt client panels and the native Wayland panel
use the selected orientation after the daemon reloads.
The candidate panel is painted by the Rust `fcitx-panel` crate using its
own selectable Light or Dark palette, rounded frame, and bundled Noto CJK font.
In Settings, **Candidate appearance** sets the palette and text size (16, 18,
20, or 22 logical pixels) for every source. The values live in `[appearance]`, for example:

```toml
[appearance]
theme = "dark"
font_size = 20
```

GTK and Qt
only provide a popup surface and caret placement; desktop themes and
installed distribution fonts do not set the panel appearance. The iced
Settings window uses the same bundled font and a fixed application theme.
`fcitxd display` reads physical output modes and integer buffer scales
directly from the Wayland session. Where the compositor offers `xdg-output`,
it also reports the logical output size and position. For example, a
2160×1350 output at 150% scale reports `2160x1350 scale 2 logical 1440x900`.
The daemon records this state at startup and refreshes it when the display
configuration changes. The logical fields are omitted when `xdg-output` is
unavailable; the integer buffer scale alone cannot describe fractional scale.

While Pinyin composition is open, Backspace removes its last letter,
Space or Enter selects the highlighted candidate,
digits 1–9 select the corresponding candidate, and Up/Down change
pages in horizontal layout while Left/Right move the highlight across
candidates. In vertical layout, Up/Down move the highlight and
Left/Right change pages. Moving past a page boundary continues on the
adjacent page.
While the candidate window is open, `-` or `[` moves to the previous
page, and `=` or `]` moves to the next page. Apple documents these
[keys for moving between candidate rows](https://support.apple.com/en-al/guide/chinese-input-method/cim12992/mac);
fcitx-rs uses them for pages in its page-based panel.
Outside composition these keys
retain their ordinary text behavior. Modified keys are passed through.
The GTK4 candidate popup also accepts a double-click on a displayed candidate
and wheel scrolling between pages. Each action is checked against the
composition and page that were actually displayed, so a stale popup event
cannot select a newly ranked candidate. Other frontends still need their
own pointer event wiring.
In Pinyin mode, supported punctuation produces Chinese forms;
if composition is open, it commits its current candidate first. The
default map includes `,` → `，`, `.` → `。`, `?` → `？`, `!` → `！`,
`:` → `：`, `;` → `；`, `<` → `《`, `>` → `》`, `\` → `、`,
`$` → `￥`, `^` → `……`, `*` → `×`, `_` → `——`, and
parentheses `()` → `（）`. Single and double quotes alternate between
`‘’` and `“”` independently in each input field. While a Pinyin
composition is open, an ASCII apostrophe separates syllables: `xi'an`
selects `西安` first from the bundled dictionary instead of interpreting
`xian` as one syllable. Outside composition, apostrophe follows the
punctuation setting.
For phrase shortcuts, initial letters can select a matching dictionary
phrase: `zg` selects `中国`. Phrases of up to four characters also accept
mixed full and initial spellings, such as `zguo`, `zguoren`, and
`beijingdx` for `北京大学`.
Unlisted keys retain their ordinary behavior.
`[punctuation] style` is the default for conversion sources. Choose
**Punctuation for this source** in Settings, or add an entry under
`[punctuation.by_source]`, to override it for Pinyin, AOSP Pinyin, or Wubi 86.
For example, a global `style = "ascii"` with
`[punctuation.by_source] pinyin = "chinese"` keeps Chinese punctuation in
Pinyin and ASCII punctuation in the other conversion sources. Keyboard
(ABC) remains direct input. A punctuation key still commits the current
candidate first. The daemon applies both the default and overrides on
configuration reload to IPC clients and native Wayland seats.
Set `text_width = "full"` or choose **Full-width** under **ASCII width**
to convert uncomposed ASCII printable keys and spaces to Unicode
full-width forms. It works in Keyboard (ABC) and for uncomposed keys in
conversion sources. Ctrl, Alt, and Super shortcuts keep their original
keys. Chinese comma/period mapping takes precedence when enabled; with
ASCII punctuation selected, comma and period use full-width ASCII forms.
The default is `"half"`.
Escape cancels composition. Modified editing
keys are passed to the application unless configured as a hotkey.
When a new letter cannot extend the current dictionary match but can
start another one, Pinyin commits the current candidate and starts a
new composition with that letter. For example, typing `nihaoshijie`
continues as `你好` followed by `世界`, even without a whole-sentence
dictionary entry. A letter that cannot start a new match is forwarded
unchanged. AOSP Pinyin uses source-frequency ranking without Android's
prediction model. Space, Enter, digit, and punctuation commits in Pinyin,
AOSP Pinyin, and Wubi update a shared selection history. Focus loss,
engine switching, and automatic phrase-boundary commits do not train it.
Wubi accepts at most four letters and uses the
same explicit Space, digit, Backspace, and Escape controls; it does not
auto-commit a unique four-letter code.

## Selection history

The daemon stores explicit candidate selections in
`$XDG_DATA_HOME/fcitx-rs/learned.toml`, or
`~/.local/share/fcitx-rs/learned.toml` when `XDG_DATA_HOME` is unset.
An isolated session using `FCITX_RS_CONFIG` writes `learned.toml` beside
that config file. The versioned file records source ID, exact code,
candidate text, a selection count, and whether it is a user word. Version 1
selection history loads unchanged and is written as version 2 after the next
edit. Add, list, or remove custom words through the running service:

```sh
fcitxd user-word add pinyin shijie 世界
fcitxd user-word list
fcitxd user-word remove pinyin shijie 世界
fcitxd learning clear
```

The source must be `pinyin`, `aosp-pinyin`, or `wubi`; codes use lowercase
ASCII letters (Wubi at most four). A user word appears while its code is
being typed, including at a prefix. Explicit selection increases its rank.
The Settings window offers the same add, remove, and paginated list controls
on its **User Words** page. Open it with the visible tab or directly with
`fcitx-settings --user-words`. The daemon must be running to edit this list.
The **Candidate learning** section on that page asks for confirmation before
clearing learned candidate order. It preserves custom words and their codes;
the command above performs the same reset without restarting the daemon.
It writes the file atomically from a background worker, outside the key path.
If a history file is invalid or has an unsupported version, the daemon
preserves it and starts with empty in-memory history, logging the error.

## Pinyin engine constants

| Constant | Value | Effect |
|---|---|---|
| page size | 5 (range 1–9) | candidates per page |
| max input | 16 (range 1–64) | maximum composition length in characters |

## Daemon constants

| Constant | Value | Effect |
|---|---|---|
| poll cadence | 100 ms | maximum idle wait per tick |
| idle timeout | 30 s | unfocused silent connections without pending effects are retired; the focused composition stays live |
| max connections | 64 | bounded poll set |
| max inbound | 64 KiB JSON + newline | per-connection buffer bound |
| max queued replies | 256 KiB | disconnects a peer that stops reading |
| max deferred effects | 64 frames | bounds reload and cross-context responses awaiting the next key |
| write chunk | 4 KiB | per-flush write bound |

Client IPC waits at most 500 ms for the daemon handshake and shares a
500 ms deadline across all response frames for each request. On timeout,
the input frontend can reconnect or forward the original key.

## Runtime layout

- `$XDG_RUNTIME_DIR/fcitx-rs/socket` — pointer file naming the live
  socket.
- `$XDG_RUNTIME_DIR/fcitx-rs/socket_<pid>` — the bound socket.
  The runtime directory must be owned by the current user and inaccessible
  to other users. If `XDG_RUNTIME_DIR` is unset, fcitx-rs uses
  `/run/user/<uid>` if that directory exists with private permissions;
  it will not place its IPC socket under `/tmp`.
- `target/modules/gtk4/`, `target/modules/gtk3/` — client-module
  scan layout, one root per GTK family.
- `~/.config/environment.d/60-fcitx-rs.conf` — systemd user
  environment drop-in exporting `GTK_PATH`,
  `GTK_IM_MODULE_FILE` for the GTK3 cache; written by
  `scripts/install-user.sh` for the user-local release installation.
  The installer also activates the daemon and module paths in the
  current session; users do not set these variables themselves.
- `~/.local/share/fcitx-rs/` — user-local release daemon and GTK modules.
- `~/.local/share/gnome-shell/extensions/indicator@fcitx-rs.local/` —
  GNOME Shell 51 top-bar indicator. The installer enables it in the
  user's GNOME Shell settings and records whether its UUID was already
  enabled. Uninstall removes only this extension and restores that prior
  enabled state without changing other extensions.
  It reads the Rust daemon's engine state; GNOME Shell may discover a new
  extension only after a new Shell session.
- `~/.config/autostart/fcitx-rs.desktop` — runs the installed activation
  script after login. On a systemd user session it supervises the daemon
  with restart on failure; otherwise it starts the daemon directly.
  Written by `scripts/install-user.sh`.
- GNOME's `org.gnome.desktop.interface gtk-im-module` setting selects
  `fcitx-rs` for GTK applications. The installer writes it only when
  `XDG_CURRENT_DESKTOP` identifies a GNOME session. A real user install saves its prior
  user value and restores it on uninstall if it still names `fcitx-rs`.
- Earlier experimental installs could register a KWin launcher. The current
  GNOME release does not ship it. Uninstall clears the legacy
  `Wayland/InputMethod` setting only if it points to this installation,
  using `kwriteconfig6 --notify` so KWin sees the change.

After a fresh GNOME Wayland login, run `scripts/check-live-session.sh`
from a new terminal. It checks the running Shell's GTK module paths,
the running Shell's Qt selection when the Qt plugin is installed,
the installed daemon socket, both GTK module loaders, and either a
registered Rust tray item in a real status host or the active GNOME Shell
indicator. It fails if
the current session still has the old checkout-local environment.
The GNOME physical-key check can run before a fresh login with
`scripts/check-gnome-wayland-manual.sh`. It uses the installed release
modules and an isolated daemon on the current GNOME display. After a
fresh login, run `scripts/check-gnome-wayland-manual.sh --live` to test
the daemon started by the session and module selection without an
explicit `GTK_IM_MODULE` override. For each GTK family, type `shi,` in the
first field, click the second field, and type `shi,` there. The command
checks both commits, candidates, and uncommitted preedit. It then opens a
password field for `safe9` and a field prefilled with `α是β` for a
surrounding-text check. Finally, it keeps one field open while restarting
the installed daemon and requires a second `shi,` commit in that same
field. The ordinary windows time out after 30 seconds; the restart window
allows 60 seconds. The script asks the tester to confirm that each
candidate panel appeared beside the caret and, in `--live` mode, that the
input-source indicator is visible in GNOME's top bar.

After the live gate passes, run `scripts/uninstall-user.sh`, log out and
back in, and run `scripts/check-gnome-rollback.sh`. That check verifies
the removed registration is absent from the new session and requires
physical-key `safe9` typing in GTK4 and GTK3 password fields.

For GTK3 and GTK4 fields marked with the GTK password or PIN input
purpose, the client module inserts printable text locally and does not
send keys or surrounding text to the daemon. Nontext and modified keys
continue to the widget. The private Wayland password fixture also runs
with the daemon stopped.

`scripts/check-config-reload.py` verifies a valid and an invalid SIGHUP
reload against a private daemon and socket.
