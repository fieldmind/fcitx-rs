#!/usr/bin/env python3
"""A compositor-detached target must not receive a delayed commit."""

import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
subprocess.run(["cargo", "build", "--offline", "-p", "fcitx-daemon"], cwd=ROOT, check=True)
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)


def request(stream, payload):
    stream.write(json.dumps(payload).encode() + b"\n")
    effects = []
    while True:
        frame = json.loads(stream.readline())
        if frame["effect"] == "done":
            return effects
        effects.append(frame)


with tempfile.TemporaryDirectory(prefix="cancel-focus-", dir=ROOT / "target/tmp") as temporary:
    runtime = Path(temporary) / "runtime"
    runtime.mkdir(mode=0o700)
    config = Path(temporary) / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config))
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("DISPLAY", None)
    daemon = subprocess.Popen(
        [str(ROOT / "target/debug/fcitxd"), "run"], env=env,
        stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
    )
    try:
        pointer = runtime / "fcitx-rs/socket"
        for _ in range(30):
            if pointer.is_file():
                break
            if daemon.poll() is not None:
                raise RuntimeError(f"daemon exited: {daemon.stderr.read()}")
            time.sleep(0.1)
        else:
            raise RuntimeError("daemon did not publish a socket")
        address = pointer.read_text().strip()
        with socket.socket(socket.AF_UNIX) as first, socket.socket(socket.AF_UNIX) as second:
            for connection in (first, second):
                connection.settimeout(3)
                connection.connect(address)
            with first.makefile("rwb", buffering=0) as a, second.makefile("rwb", buffering=0) as b:
                assert json.loads(a.readline())["effect"] == "ready"
                assert json.loads(b.readline())["effect"] == "ready"
                request(a, {"op": "focus"})
                for letter in "shi":
                    request(a, {"op": "key", "keysym": ord(letter), "modifiers": 0, "utf8": letter})
                # Focusing B queues A's unfinished commit for later delivery.
                request(b, {"op": "focus"})
                cancelled = request(a, {"op": "cancel_focus"})
                assert not any(effect["effect"] == "commit" for effect in cancelled), cancelled
                returned = request(a, {"op": "key", "keysym": ord(","), "modifiers": 0, "utf8": ","})
                assert [effect["text"] for effect in returned if effect["effect"] == "commit"] == ["，"], returned
                # The direct deactivation case must also discard open composition.
                request(a, {"op": "focus"})
                for letter in "shi":
                    request(a, {"op": "key", "keysym": ord(letter), "modifiers": 0, "utf8": letter})
                cancelled = request(a, {"op": "cancel_focus"})
                assert not any(effect["effect"] == "commit" for effect in cancelled), cancelled
                resumed = request(a, {"op": "key", "keysym": ord(","), "modifiers": 0, "utf8": ","})
                assert [effect["text"] for effect in resumed if effect["effect"] == "commit"] == ["，"], resumed
        assert daemon.poll() is None
        print("cancel focus: detached target discarded open and delayed composition")
    finally:
        daemon.terminate()
        daemon.wait(timeout=3)
