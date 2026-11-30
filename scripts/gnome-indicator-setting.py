#!/usr/bin/python3
"""Update only fcitx-rs's GNOME Shell extension selection."""

import sys

from gi.repository import Gio


UUID = "indicator@fcitx-rs.local"
settings = Gio.Settings.new("org.gnome.shell")
current = list(settings.get_strv("enabled-extensions"))
action = sys.argv[1]

if action == "is-enabled":
    print("1" if UUID in current else "0")
elif action == "enable":
    if UUID not in current and not settings.set_strv("enabled-extensions", [*current, UUID]):
        raise SystemExit("could not enable fcitx-rs GNOME indicator")
elif action == "disable":
    if UUID in current and not settings.set_strv(
        "enabled-extensions", [item for item in current if item != UUID]
    ):
        raise SystemExit("could not disable fcitx-rs GNOME indicator")
else:
    raise SystemExit("usage: gnome-indicator-setting.py is-enabled|enable|disable")
