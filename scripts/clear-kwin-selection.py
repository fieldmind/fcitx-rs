#!/usr/bin/env python3
"""Clear KWin's input-method choice only when it names this installation."""

import os
from pathlib import Path
import shutil
import subprocess
import sys


def selects_entry(config: Path, entry: Path, home: Path) -> bool:
    if not config.is_file():
        return False
    section = ""
    target = entry.resolve()
    for raw in config.read_text(encoding="utf-8", errors="replace").splitlines():
        line = raw.strip()
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1]
            continue
        if section != "Wayland" or "=" not in line:
            continue
        key, value = (part.strip() for part in line.split("=", 1))
        if key not in {"InputMethod", "InputMethod[$e]"}:
            continue
        value = value.replace("${HOME}", str(home)).replace("$HOME", str(home))
        if value.startswith("~/"):
            value = str(home) + value[1:]
        if value and Path(value).resolve() == target:
            return True
    return False


def main() -> None:
    if len(sys.argv) == 5 and sys.argv[1] == "--selected":
        config, entry, home = (Path(arg) for arg in sys.argv[2:])
        raise SystemExit(0 if selects_entry(config, entry, home) else 1)
    if len(sys.argv) != 4:
        raise SystemExit("usage: clear-kwin-selection.py [--selected] CONFIG ENTRY HOME")
    config, entry, home = (Path(arg) for arg in sys.argv[1:])
    if not selects_entry(config, entry, home):
        return
    writer = shutil.which("kwriteconfig6")
    if writer is None:
        raise SystemExit("uninstall-user: kwriteconfig6 is required to clear the selected KWin input method")
    env = dict(os.environ, XDG_CONFIG_HOME=str(config.parent), HOME=str(home))
    subprocess.run(
        [writer, "--notify", "--file", "kwinrc", "--group", "Wayland",
         "--key", "InputMethod", ""],
        env=env, check=True,
    )
    if selects_entry(config, entry, home):
        raise SystemExit("uninstall-user: KWin still selects fcitx-rs; keeping its installation")


if __name__ == "__main__":
    main()
