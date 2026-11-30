#!/usr/bin/env python3
"""Uninstall restores our manager values without erasing later user changes."""

import json
import os
from pathlib import Path
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]


def main() -> None:
    (ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="uninstall-env-", dir=ROOT / "target/tmp") as temp:
        home = Path(temp) / "home"
        prefix = home / ".local/share/fcitx-rs"
        prefix.mkdir(parents=True)
        marker = "fcitx-rs user installation v1\n"
        (prefix / ".install-marker").write_text(marker)
        (prefix / "gnome-indicator.previous-enabled").write_text("1\n")
        qt_plugin = prefix / "qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so"
        qt_plugin.parent.mkdir(parents=True)
        qt_plugin.touch()
        previous = {
            "GTK_PATH": "/old/gtk",
            "GTK_IM_MODULE_FILE": "/old/cache",
            "GTK_IM_MODULE": "old-gtk",
            "QT_PLUGIN_PATH": "/old/qt",
            "QT_IM_MODULE": "old-qt",
            "QT_IM_MODULES": "old-qt;wayland",
        }
        previous_text = "".join(f"{name}={value}\n" for name, value in previous.items())
        (prefix / "manager-env.previous").write_text(previous_text)
        state = Path(temp) / "manager.json"
        installed = {
            "GTK_PATH": f"{prefix}/gtk4:{prefix}/gtk3",
            "GTK_IM_MODULE_FILE": f"{prefix}/gtk3/3.0.0/immodules.cache",
            "GTK_IM_MODULE": "other-gtk",  # Changed after installation.
            "QT_PLUGIN_PATH": f"{prefix}/qt6:/old/qt",
            "QT_IM_MODULE": "other-qt",  # Changed after installation.
            "QT_IM_MODULES": "fcitx-rs;wayland",
        }
        state.write_text(json.dumps(installed))
        fake_bin = Path(temp) / "bin"
        fake_bin.mkdir()
        systemctl = fake_bin / "systemctl"
        systemctl.write_text(
            "#!/usr/bin/python3\n"
            "import json, os, pathlib, sys\n"
            "path = pathlib.Path(os.environ['FCITX_TEST_MANAGER_STATE'])\n"
            "state = json.loads(path.read_text())\n"
            "args = sys.argv[1:]\n"
            "if args[:2] == ['--user', 'show-environment']:\n"
            "    for name, value in state.items():\n"
            "        rendered = f\"$'{value}'\" if name == 'QT_IM_MODULES' else value\n"
            "        print(f'{name}={rendered}')\n"
            "elif args[:2] == ['--user', 'unset-environment']:\n"
            "    for name in args[2:]: state.pop(name, None)\n"
            "elif args[:2] == ['--user', 'set-environment']:\n"
            "    for item in args[2:]:\n"
            "        name, value = item.split('=', 1); state[name] = value\n"
            "elif args[:2] not in (['--user', 'stop'], ['--user', 'daemon-reload']):\n"
            "    raise SystemExit(f'unexpected systemctl call: {args}')\n"
            "path.write_text(json.dumps(state))\n"
        )
        systemctl.chmod(0o755)
        env = dict(os.environ)
        env.pop("FCITX_USER_ROOT", None)
        env.update(
            HOME=str(home),
            XDG_CONFIG_HOME=str(home / ".config"),
            XDG_RUNTIME_DIR=str(Path(temp) / "runtime"),
            XDG_CURRENT_DESKTOP="TEST",
            FCITX_TEST_MANAGER_STATE=str(state),
            PATH=f"{fake_bin}:{env['PATH']}",
        )
        subprocess.run([str(ROOT / "scripts/uninstall-user.sh")], env=env, check=True)
        expected = dict(previous, GTK_IM_MODULE="other-gtk", QT_IM_MODULE="other-qt")
        actual = json.loads(state.read_text())
        assert actual == expected, (actual, expected)
        assert not prefix.exists()
        # An installation that omitted the Qt plugin does not own Qt's
        # manager values, even if another program chose the same name.
        prefix.mkdir(parents=True)
        (prefix / ".install-marker").write_text(marker)
        (prefix / "gnome-indicator.previous-enabled").write_text("1\n")
        (prefix / "manager-env.previous").write_text(previous_text)
        state.write_text(json.dumps(dict(installed, QT_IM_MODULE="fcitx-rs")))
        subprocess.run([str(ROOT / "scripts/uninstall-user.sh")], env=env, check=True)
        actual = json.loads(state.read_text())
        assert actual == dict(
            previous,
            GTK_IM_MODULE="other-gtk",
            QT_PLUGIN_PATH=installed["QT_PLUGIN_PATH"],
            QT_IM_MODULE="fcitx-rs",
            QT_IM_MODULES=installed["QT_IM_MODULES"],
        ), actual
        assert not prefix.exists()
        # A repeat uninstall without our install marker is a no-op for
        # another application's similarly named manager variables.
        state.write_text(json.dumps({"QT_IM_MODULE": "fcitx-rs", "GTK_IM_MODULE": "fcitx-rs"}))
        subprocess.run([str(ROOT / "scripts/uninstall-user.sh")], env=env, check=True)
        assert json.loads(state.read_text()) == {
            "QT_IM_MODULE": "fcitx-rs", "GTK_IM_MODULE": "fcitx-rs"
        }
        # Changing GTK_PATH itself must not prevent cleanup of the Qt
        # variables and other GTK values that still belong to fcitx-rs.
        prefix.mkdir(parents=True)
        (prefix / ".install-marker").write_text(marker)
        (prefix / "gnome-indicator.previous-enabled").write_text("1\n")
        (prefix / "manager-env.previous").write_text(previous_text)
        qt_plugin.parent.mkdir(parents=True)
        qt_plugin.touch()
        state.write_text(json.dumps(dict(
            installed,
            GTK_PATH="/custom/gtk",
            GTK_IM_MODULE="fcitx-rs",
            QT_IM_MODULE="fcitx-rs",
        )))
        subprocess.run([str(ROOT / "scripts/uninstall-user.sh")], env=env, check=True)
        expected = dict(previous, GTK_PATH="/custom/gtk")
        actual = json.loads(state.read_text())
        assert actual == expected, (actual, expected)
        assert not prefix.exists()
    print("uninstall restored owned GTK/Qt values and preserved later edits")


if __name__ == "__main__":
    main()
