#!/usr/bin/env python3
"""Activation failure must leave either no install or the previous release."""

import hashlib
import os
from pathlib import Path
import subprocess
import tempfile


def install(env: dict[str, str], *, succeeds: bool) -> None:
    result = subprocess.run(
        ["scripts/install-user.sh"], env=env, text=True, capture_output=True
    )
    assert (result.returncode == 0) == succeeds, result.stdout + result.stderr


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


Path("target/tmp").mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(prefix="install-rollback-", dir="target/tmp") as home:
    root = Path(home)
    env = dict(
        os.environ,
        FCITX_USER_ROOT=str(root.resolve()),
        FCITX_ACTIVATE_NOW="1",
        XDG_RUNTIME_DIR=str(root / "missing-runtime"),
    )
    prefix = root / ".local/share/fcitx-rs"
    daemon_entry = root / ".config/autostart/fcitx-rs.desktop"
    tray_entry = root / ".config/autostart/fcitx-rs-tray.desktop"
    settings_entry = root / ".local/share/applications/org.fcitx.FcitxSettings.desktop"
    kwin_entry = root / ".local/share/applications/org.fcitx.FcitxKWin.desktop"
    gnome_extension = root / ".local/share/gnome-shell/extensions/indicator@fcitx-rs.local"

    install(env, succeeds=False)
    assert not prefix.exists() and not daemon_entry.exists() and not tray_entry.exists()
    assert not settings_entry.exists()
    assert not kwin_entry.exists()
    assert not gnome_extension.exists()

    env.pop("FCITX_ACTIVATE_NOW")
    install(env, succeeds=True)
    assert not kwin_entry.exists()
    files = [
        prefix / "bin/fcitxd",
        prefix / "bin/fcitx-tray",
        prefix / "bin/fcitx-settings",
        prefix / "LICENSE",
        prefix / "dict/PROVENANCE.md",
        prefix / "dict/checksums.txt",
        prefix / "docs/LICENSING.md",
        prefix / "docs/THIRD-PARTY-RUST.md",
        daemon_entry,
        tray_entry,
        settings_entry,
        gnome_extension / "extension.js",
        gnome_extension / "metadata.json",
    ]
    before = [digest(path) for path in files]
    checksum = subprocess.run(
        ["sha256sum", "-c", "dict/checksums.txt"],
        cwd=prefix,
        check=False,
        capture_output=True,
        text=True,
    )
    assert checksum.returncode == 0, checksum.stdout + checksum.stderr
    subprocess.run(
        ["scripts/check-dictionary.sh"], cwd=prefix, check=True, capture_output=True
    )
    env["FCITX_ACTIVATE_NOW"] = "1"
    install(env, succeeds=False)
    assert [digest(path) for path in files] == before

print("fresh-install and upgrade activation failures rolled back")
