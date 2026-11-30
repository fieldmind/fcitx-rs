#!/usr/bin/env python3
"""Install and remove a real user build when systemctl exists but cannot connect."""

import os
from pathlib import Path
import subprocess
import tempfile


def run(command: list[str], env: dict[str, str]) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(command, env=env, capture_output=True, text=True, timeout=180)
    if result.returncode:
        raise RuntimeError(
            f"{' '.join(command)} exited {result.returncode}\n"
            f"{result.stdout[-2000:]}\n{result.stderr[-2000:]}"
        )
    return result


def main() -> None:
    project = Path(__file__).resolve().parent.parent
    (project / "target/tmp").mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="fcitx-no-user-manager-", dir=project / "target/tmp") as temp:
        root = Path(temp).resolve()
        home, runtime, wrappers = (root / part for part in ("home", "runtime", "bin"))
        for path in (home, runtime, wrappers):
            path.mkdir()
        runtime.chmod(0o700)
        systemctl = wrappers / "systemctl"
        systemctl.write_text("#!/bin/sh\nexit 1\n")
        systemctl.chmod(0o755)
        env = dict(os.environ)
        for name in (
            "FCITX_USER_ROOT", "FCITX_ACTIVATE_NOW", "DBUS_SESSION_BUS_ADDRESS",
            "QT6_ROOT", "GTK_IM_MODULE", "GTK_PATH",
        ):
            env.pop(name, None)
        env.update(
            HOME=str(home),
            XDG_RUNTIME_DIR=str(runtime),
            XDG_CONFIG_HOME=str(home / ".config"),
            XDG_STATE_HOME=str(home / ".local/state"),
            XDG_CURRENT_DESKTOP="TEST",
            XDG_SESSION_TYPE="wayland",
            WAYLAND_DISPLAY="fcitx-no-compositor",
            PATH=f"{wrappers}:{env['PATH']}",
        )
        prefix = home / ".local/share/fcitx-rs"
        try:
            install = run([str(project / "scripts/install-user.sh")], env)
            if "The installed daemon is active in this session." not in install.stdout:
                raise RuntimeError("installer did not activate the daemon")
            if (prefix / "manager-env.previous").exists():
                raise RuntimeError("installer tried to snapshot an unavailable user manager")
            pointer = runtime / "fcitx-rs/socket"
            if not pointer.is_file() or not Path(pointer.read_text().strip()).is_socket():
                raise RuntimeError("direct fallback did not publish a socket")
            run([str(project / "scripts/uninstall-user.sh")], env)
            if prefix.exists() or pointer.exists():
                raise RuntimeError("uninstall left an installation or socket pointer")
        finally:
            if prefix.exists():
                run([str(project / "scripts/uninstall-user.sh")], env)
    print("no-user-manager install, direct activation, and uninstall passed")


if __name__ == "__main__":
    main()
