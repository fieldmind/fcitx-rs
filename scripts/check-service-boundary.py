#!/usr/bin/env python3
"""Guard the fundamental service against desktop and distribution dependencies."""

from pathlib import Path
import subprocess


ROOT = Path(__file__).resolve().parents[1]
for package in ("fcitx-core", "fcitx-config", "fcitx-ipc", "fcitx-frontend", "fcitx-service"):
    tree = subprocess.run(
        ["cargo", "tree", "-p", package, "--offline", "--edges", "normal",
         "--prefix", "none", "--format", "{p}"],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout
    dependencies = {line.split(" ", 1)[0] for line in tree.splitlines()}
    forbidden = {
        name for name in dependencies
        if any(part in name.lower() for part in (
            "wayland", "gtk", "qt", "cairo", "fontconfig", "x11",
            "ibus", "gnome", "kde", "dbus",
        ))
    }
    assert not forbidden, f"{package} depends on desktop packages: {sorted(forbidden)}"
print("fundamental service dependency boundary passed")
