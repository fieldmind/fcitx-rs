#!/usr/bin/env python3
"""KWin selection is cleared on uninstall only for fcitx-rs's own entry."""

import os
from pathlib import Path
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)


def setup(home: Path, selection: str) -> tuple[Path, Path]:
    prefix = home / ".local/share/fcitx-rs"
    prefix.mkdir(parents=True)
    (prefix / ".install-marker").write_text("fcitx-rs user installation v1\n")
    entry = home / ".local/share/applications/org.fcitx.FcitxKWin.desktop"
    entry.parent.mkdir(parents=True)
    entry.write_text("# fcitx-rs user installation v1\n[Desktop Entry]\n")
    config = home / ".config/kwinrc"
    config.parent.mkdir(parents=True)
    config.write_text(f"[Wayland]\nInputMethod={selection}\n[Other]\nKeep=yes\n")
    return prefix, entry


with tempfile.TemporaryDirectory(prefix="kwin-uninstall-", dir=ROOT / "target/tmp") as tmp:
    base = Path(tmp).resolve()
    own = base / "own"
    own.mkdir()
    own_entry = own / ".local/share/applications/org.fcitx.FcitxKWin.desktop"
    own_prefix, _ = setup(own, str(own_entry))
    config = own / ".config/kwinrc"
    helper = ROOT / "scripts/clear-kwin-selection.py"
    missing = subprocess.run(
        ["/usr/bin/python3", str(helper), str(config), str(own_entry), str(own)],
        env=dict(os.environ, PATH=""), capture_output=True, text=True,
    )
    assert missing.returncode != 0 and "kwriteconfig6" in missing.stderr
    assert own_prefix.exists() and str(own_entry) in config.read_text()

    tools = base / "bin"
    tools.mkdir()
    writer = tools / "kwriteconfig6"
    writer.write_text("""#!/bin/sh
test "$#" -eq 8 && test "$1" = --notify && test "$2" = --file &&
test "$3" = kwinrc && test "$4" = --group && test "$5" = Wayland &&
test "$6" = --key && test "$7" = InputMethod && test -z "$8" || exit 2
printf '%s\\n' called >>"$XDG_CONFIG_HOME/../writer.log"
sed -i 's|^InputMethod=.*|InputMethod=|' "$XDG_CONFIG_HOME/kwinrc"
""")
    writer.chmod(0o755)
    env = dict(os.environ, FCITX_USER_ROOT=str(own),
               XDG_RUNTIME_DIR=str(base / "runtime"),
               PATH=f"{tools}:{os.environ['PATH']}")
    subprocess.run([str(ROOT / "scripts/uninstall-user.sh")], env=env, check=True,
                   capture_output=True, text=True)
    assert not own_prefix.exists() and not own_entry.exists()
    assert "InputMethod=\n" in config.read_text()
    assert "[Other]\nKeep=yes" in config.read_text()
    assert (own / "writer.log").read_text().strip() == "called"

    other = base / "other"
    other.mkdir()
    other_prefix, other_entry = setup(other, "/usr/share/applications/another-im.desktop")
    env["FCITX_USER_ROOT"] = str(other)
    subprocess.run([str(ROOT / "scripts/uninstall-user.sh")], env=env, check=True,
                   capture_output=True, text=True)
    assert not other_prefix.exists() and not other_entry.exists()
    assert "InputMethod=/usr/share/applications/another-im.desktop" in (
        other / ".config/kwinrc").read_text()
    assert not (other / "writer.log").exists()

print("KWin selection cleanup and unrelated selection preservation passed")
