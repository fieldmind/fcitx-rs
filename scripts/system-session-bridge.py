#!/usr/bin/python3
"""Keep an already-running GNOME Shell's old user-module paths usable."""

import os
from pathlib import Path
import subprocess
import sys


MARKER = "fcitx-rs system session bridge v1\n"
NAMES = ("gtk3", "gtk4", "qt6")


def shell_environment():
    output = subprocess.check_output(["busctl", "--user", "list"], text=True)
    for line in output.splitlines():
        parts = line.split()
        if parts and parts[0] == "org.gnome.Shell":
            entries = Path(f"/proc/{int(parts[1])}/environ").read_bytes().split(b"\0")
            return dict(os.fsdecode(item).split("=", 1)
                        for item in entries if b"=" in item)
    return {}


def needs_bridge(environment, user_prefix):
    paths = set(environment.get("GTK_PATH", "").split(":"))
    qt_paths = set(environment.get("QT_PLUGIN_PATH", "").split(":"))
    return (str(user_prefix / "gtk3") in paths
            or str(user_prefix / "gtk4") in paths
            or environment.get("GTK_IM_MODULE_FILE") == str(
                user_prefix / "gtk3/3.0.0/immodules.cache")
            or str(user_prefix / "qt6") in qt_paths)


def cleanup(prefix, user_prefix):
    marker = user_prefix / ".system-package-session-bridge"
    if not marker.is_file() or marker.read_text() != MARKER:
        return
    for name in NAMES:
        link = user_prefix / name
        if link.is_symlink() and os.readlink(link) == str(prefix / name):
            link.unlink()
    if any((user_prefix / name).exists() or (user_prefix / name).is_symlink()
           for name in NAMES):
        return
    marker.unlink()
    try:
        user_prefix.rmdir()
    except OSError:
        pass  # User data such as learned.toml belongs here.


def reconcile(prefix, user_prefix, environment):
    if not needs_bridge(environment, user_prefix):
        cleanup(prefix, user_prefix)
        return
    if user_prefix.is_symlink() or (user_prefix.exists() and not user_prefix.is_dir()):
        raise RuntimeError(f"cannot create session bridge at {user_prefix}")
    marker = user_prefix / ".system-package-session-bridge"
    if marker.is_symlink() or (marker.exists() and marker.read_text() != MARKER):
        raise RuntimeError(f"refusing unknown session bridge marker: {marker}")
    for name in NAMES:
        link = user_prefix / name
        if (link.exists() or link.is_symlink()) and \
           (not link.is_symlink() or os.readlink(link) != str(prefix / name)):
            raise RuntimeError(f"refusing unrelated module path: {link}")
    user_prefix.mkdir(parents=True, exist_ok=True)
    for name in NAMES:
        link = user_prefix / name
        if not link.is_symlink() and (prefix / name).exists():
            link.symlink_to(prefix / name, target_is_directory=True)
    marker.write_text(MARKER)


def main():
    if sys.argv[1:] not in (["reconcile"], ["cleanup"]):
        raise SystemExit("usage: system-session-bridge.py reconcile|cleanup")
    prefix = Path(__file__).resolve().parents[1]
    user_prefix = Path.home() / ".local/share/fcitx-rs"
    if sys.argv[1] == "cleanup":
        cleanup(prefix, user_prefix)
    elif "GNOME" in os.environ.get("XDG_CURRENT_DESKTOP", ""):
        reconcile(prefix, user_prefix, shell_environment())


if __name__ == "__main__":
    main()
