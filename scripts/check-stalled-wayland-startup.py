#!/usr/bin/env python3
"""A nonresponding compositor must not prevent IPC startup and conversion."""

import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time


ROOT = Path(__file__).resolve().parents[1]
subprocess.run(["cargo", "build", "--offline", "-p", "fcitx-daemon"], cwd=ROOT, check=True)
BINARY = ROOT / "target/debug/fcitxd"
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)

with tempfile.TemporaryDirectory(prefix="stalled-wayland.", dir=ROOT / "target/tmp") as temp:
    runtime = Path(temp) / "runtime"
    runtime.mkdir(mode=0o700)
    config = Path(temp) / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    stalled = socket.socket(socket.AF_UNIX)
    stalled.bind(str(runtime / "wayland-stalled"))
    stalled.listen(8)
    accepted = threading.Event()
    release = threading.Event()

    def hold_compositor():
        connection, _ = stalled.accept()
        accepted.set()
        release.wait(timeout=10)
        connection.close()

    thread = threading.Thread(target=hold_compositor, daemon=True)
    thread.start()
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime),
               FCITX_RS_CONFIG=str(config), WAYLAND_DISPLAY="wayland-stalled")
    with (Path(temp) / "daemon.err").open("w") as log:
        daemon = subprocess.Popen([str(BINARY), "run"], env=env, stderr=log)
        try:
            assert accepted.wait(timeout=3), "daemon did not probe fake compositor"
            pointer = runtime / "fcitx-rs/socket"
            deadline = time.monotonic() + 3
            while not pointer.is_file() and time.monotonic() < deadline:
                time.sleep(0.01)
            assert pointer.is_file(), "daemon did not publish IPC socket"
            with socket.socket(socket.AF_UNIX) as client:
                client.settimeout(2)
                client.connect(pointer.read_text().strip())
                reader = client.makefile("r", encoding="utf-8")
                assert json.loads(reader.readline())["version"] == 11
                for frame in (
                    {"op": "focus"},
                    {"op": "key", "keysym": ord("s"), "modifiers": 0, "utf8": "s"},
                    {"op": "key", "keysym": ord("h"), "modifiers": 0, "utf8": "h"},
                    {"op": "key", "keysym": ord("i"), "modifiers": 0, "utf8": "i"},
                ):
                    client.sendall((json.dumps(frame) + "\n").encode())
                    replies = []
                    while True:
                        reply = json.loads(reader.readline())
                        if reply["effect"] == "done":
                            break
                        replies.append(reply)
                assert any(reply.get("preedit") == "是" for reply in replies), replies
        finally:
            release.set()
            daemon.terminate()
            try:
                daemon.wait(timeout=3)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait(timeout=3)
            stalled.close()
            thread.join(timeout=2)
    print("stalled Wayland connection did not delay IPC conversion")
