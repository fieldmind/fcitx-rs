#!/usr/bin/python3
"""Check migration from an old user installation to the system package."""

import importlib.util
from pathlib import Path
from tempfile import TemporaryDirectory


source = Path(__file__).with_name("system-session-bridge.py")
spec = importlib.util.spec_from_file_location("session_bridge", source)
bridge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bridge)

with TemporaryDirectory() as temp:
    base = Path(temp)
    prefix = base / "system"
    for name in ("gtk3", "gtk4", "qt6"):
        (prefix / name).mkdir(parents=True)
    (prefix / "gtk3/3.0.0").mkdir()
    (prefix / "gtk3/3.0.0/immodules.cache").write_text("cache")
    (prefix / "qt6/platforminputcontexts").mkdir()
    (prefix / "qt6/platforminputcontexts/plugin.so").write_text("plugin")
    user = base / "home/.local/share/fcitx-rs"
    user.mkdir(parents=True)
    (user / "learned.toml").write_text("words")
    old = {
        "GTK_PATH": f"{user}/gtk4:{user}/gtk3",
        "GTK_IM_MODULE_FILE": f"{user}/gtk3/3.0.0/immodules.cache",
        "QT_PLUGIN_PATH": f"{user}/qt6",
    }
    bridge.reconcile(prefix, user, old)
    assert (user / "gtk3/3.0.0/immodules.cache").read_text() == "cache"
    assert (user / "qt6/platforminputcontexts/plugin.so").read_text() == "plugin"
    bridge.reconcile(prefix, user, old)  # Repeated activation is safe.
    bridge.reconcile(prefix, user, {})  # A new Shell no longer needs the bridge.
    assert (user / "learned.toml").read_text() == "words"
    assert all(not (user / name).exists() for name in ("gtk3", "gtk4", "qt6"))
    assert not (user / ".system-package-session-bridge").exists()
    (user / "gtk3").mkdir()
    try:
        bridge.reconcile(prefix, user, old)
    except RuntimeError:
        pass
    else:
        raise AssertionError("unrelated module path was overwritten")
    assert (user / "gtk3").is_dir()

print("system session bridge migration, repeat activation, and cleanup passed")
