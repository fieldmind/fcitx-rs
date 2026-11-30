# Troubleshooting

## Input is unavailable after installation or upgrade

For a Debian package installation, open **Enable fcitx-rs Input Method**
from the application menu to activate the daemon and tray in this session.
Relaunch an application that was open before installation so it discovers
the installed GTK or Qt client module. Use `fcitxd --version` to identify
the installed build without requiring a Wayland connection. For a source
user installation, run `scripts/activate-user.sh` instead.
On GNOME Wayland, `scripts/check-live-session.sh` checks the installed
daemon, module registration, and input-source indicator.

## A gate reports `stale socket` or a stale pointer file

A killed daemon cannot remove its socket files. Check whether a daemon
is still advertised, then start the daemon normally. It removes stale
per-process socket files before binding a new listener:

```sh
fcitxd status
scripts/activate-system.sh
```

If binding reports that the runtime directory is not private, fix the
permissions on the user-owned `XDG_RUNTIME_DIR` or use the session's
normal `/run/user/<uid>` directory. Do not point it at `/tmp`.

## Temporary writes fail (`EDQUOT`)

Choose a writable location with available quota for `TMPDIR` and
rerun the command. The repository's CI script uses `target/tmp`.

## Two daemons racing

`fcitxd run` refuses to start while a live daemon owns the
pointer file. Inspect it with `fcitxd status`; stop only the daemon
that owns the current installation. `scripts/perf-baseline.sh` uses
its own private runtime and does not touch the session daemon.

## The live-session gate reports a stale systemd user manager

Activation updates the current systemd user manager. Run the activation
script for the installation type and inspect the result:

```sh
scripts/activate-system.sh
systemctl --user show-environment | rg '^GTK_(PATH|IM_MODULE|IM_MODULE_FILE)='
```

A running GNOME Shell retains the environment from its own startup. If
the live-session check reports only that Shell's old module paths, new
applications launched by the updated user manager can still use the
installed modules. A new Shell session is needed to verify its startup
environment; daemon activation itself does not require one.
