#!/usr/bin/env python3
"""Keep conversion active while a private field excludes its commits from history."""

import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import tomllib


ROOT = Path(__file__).resolve().parents[1]
subprocess.run(["cargo", "build", "--offline", "-p", "fcitx-daemon"], cwd=ROOT, check=True)
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)

with tempfile.TemporaryDirectory(prefix="private-learning-", dir=ROOT / "target/tmp") as temporary:
    base = Path(temporary)
    runtime = base / "runtime"
    runtime.mkdir(mode=0o700)
    config = base / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config),
               WAYLAND_DISPLAY="fcitx-no-compositor")
    with (base / "daemon.err").open("w") as log:
        daemon = subprocess.Popen([str(ROOT / "target/debug/fcitxd"), "run"],
                                  env=env, stderr=log)
        try:
            pointer = runtime / "fcitx-rs/socket"
            for _ in range(100):
                if pointer.is_file():
                    break
                assert daemon.poll() is None, "daemon exited before publishing socket"
                time.sleep(0.02)
            assert pointer.is_file(), "daemon did not publish socket"

            with socket.socket(socket.AF_UNIX) as raw:
                raw.settimeout(3)
                raw.connect(pointer.read_text().strip())
                with raw.makefile("rwb", buffering=0) as stream:
                    assert json.loads(stream.readline())["version"] == 11

                    def send(frame):
                        stream.write((json.dumps(frame) + "\n").encode())
                        replies = []
                        while True:
                            reply = json.loads(stream.readline())
                            if reply["effect"] == "done":
                                return replies
                            replies.append(reply)

                    def key(character):
                        return send({"op": "key", "keysym": ord(character),
                                     "modifiers": 0, "utf8": character})

                    def type_shi():
                        for character in "shi":
                            replies = key(character)
                        assert any(reply.get("input") == "shi" for reply in replies), replies

                    send({"op": "set_learning_enabled", "enabled": False})
                    send({"op": "focus"})
                    type_shi()
                    assert any(reply.get("text") == "时" and reply["effect"] == "commit"
                               for reply in key("3"))
                    type_shi()
                    assert any(reply.get("text") == "是" and reply["effect"] == "commit"
                               for reply in key(","))
                    time.sleep(0.7)
                    history = base / "learned.toml"
                    assert not history.exists() or not tomllib.loads(history.read_text())["entries"]

                    send({"op": "set_learning_enabled", "enabled": True})
                    type_shi()
                    assert any(reply.get("text") == "时" and reply["effect"] == "commit"
                               for reply in key("3"))
                    for _ in range(100):
                        if history.exists() and any(
                            row["code"] == "shi" and row["text"] == "时"
                            for row in tomllib.loads(history.read_text())["entries"]
                        ):
                            break
                        time.sleep(0.02)
                    else:
                        raise AssertionError("normal field did not persist selection")
                    print("private learning: conversion works, private commits are not saved")
        finally:
            daemon.terminate()
            daemon.wait(timeout=5)
