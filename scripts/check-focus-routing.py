#!/usr/bin/env python3
"""A focus switch must never send one application's commit to another."""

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


with tempfile.TemporaryDirectory(prefix="focus-routing-", dir=ROOT / "target/tmp") as temporary:
    base = Path(temporary)
    runtime = base / "runtime"
    runtime.mkdir(mode=0o700)
    config = base / "config.toml"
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
                switched = request(b, {"op": "focus"})
                assert not any(effect["effect"] == "commit" for effect in switched), switched
                next_b = request(b, {"op": "key", "keysym": ord("a"), "modifiers": 0, "utf8": "a"})
                assert any(effect["effect"] == "update" for effect in next_b), next_b
                # The background application may stay open beyond the
                # daemon's normal 30-second idle cutoff.
                time.sleep(31)
                unfocused = request(a, {"op": "unfocus"})
                assert not any(effect["effect"] == "commit" for effect in unfocused), unfocused
                cursor = request(a, {"op": "set_cursor_rect", "x": 0, "y": 0, "width": 1, "height": 1})
                assert not any(effect["effect"] == "commit" for effect in cursor), cursor
                refocused = request(a, {"op": "focus"})
                assert not any(effect["effect"] == "commit" for effect in refocused), refocused
                returned = request(a, {"op": "key", "keysym": ord(","), "modifiers": 0, "utf8": ","})
                commits = [effect["text"] for effect in returned if effect["effect"] == "commit"]
                assert commits == ["是"], returned
                assert any(effect["effect"] == "forward_key" for effect in returned), returned
        assert daemon.poll() is None
        print("focus routing: outgoing commit stayed with its client; keys restored focus")
    finally:
        daemon.terminate()
        daemon.wait(timeout=3)
