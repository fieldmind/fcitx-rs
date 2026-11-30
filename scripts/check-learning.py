#!/usr/bin/env python3
"""Verify the headless daemon owns learning across client and process restarts."""

import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
headless = sys.argv[1:] == ["--headless"]
assert not sys.argv[1:] or headless, "usage: check-learning.py [--headless]"
build = ["cargo", "build", "--offline", "-p", "fcitx-daemon"]
if headless:
    build.append("--no-default-features")
subprocess.run(build, cwd=ROOT, check=True)
BINARY = ROOT / "target/debug/fcitxd"
if headless:
    linked = subprocess.run(["ldd", str(BINARY)], check=True,
                            capture_output=True, text=True).stdout
    forbidden = ("libwayland", "libcairo", "libfontconfig", "libX11", "libgtk")
    assert not any(library in linked for library in forbidden), linked
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)


def connect(runtime):
    pointer = runtime / "fcitx-rs/socket"
    for _ in range(50):
        if pointer.is_file():
            break
        time.sleep(0.1)
    assert pointer.is_file(), "daemon did not publish socket"
    sock = socket.socket(socket.AF_UNIX)
    sock.settimeout(3)
    sock.connect(pointer.read_text().strip())
    reader = sock.makefile("r", encoding="utf-8")
    assert json.loads(reader.readline())["version"] == 11
    return sock, reader


def request(sock, reader, frame):
    sock.sendall((json.dumps(frame) + "\n").encode())
    replies = []
    while True:
        reply = json.loads(reader.readline())
        if reply["effect"] == "done":
            return replies
        replies.append(reply)


def compose(sock, reader):
    request(sock, reader, {"op": "focus"})
    for char in "shi":
        replies = request(sock, reader, {
            "op": "key", "keysym": ord(char), "modifiers": 0, "utf8": char,
        })
    return next(reply for reply in replies if reply["effect"] == "update")


with tempfile.TemporaryDirectory(prefix="learning.", dir=ROOT / "target/tmp") as temp:
    runtime = Path(temp) / "runtime"
    runtime.mkdir(mode=0o700)
    config = Path(temp) / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config))
    for desktop_variable in (
        "WAYLAND_DISPLAY", "DISPLAY", "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_TYPE", "DBUS_SESSION_BUS_ADDRESS",
    ):
        env.pop(desktop_variable, None)
    for generation in (0, 1, 2):
        with (Path(temp) / f"daemon-{generation}.err").open("w") as log:
            daemon = subprocess.Popen([str(BINARY), "run"], env=env, stderr=log)
            try:
                sock, reader = connect(runtime)
                try:
                    preedit = compose(sock, reader)
                    candidates = preedit["candidates"]
                    if generation == 0:
                        assert candidates[0] == "是" and candidates[2] == "时", candidates
                        selected = request(sock, reader, {
                            "op": "key", "keysym": ord("3"),
                            "modifiers": 0, "utf8": "3",
                        })
                        assert [r["text"] for r in selected if r["effect"] == "commit"] == ["时"]
                        added = request(sock, reader, {
                            "op": "add_user_word", "engine": "pinyin",
                            "code": "xi'an", "text": "新案",
                        })
                        assert any(r.get("effect") == "user_word_changed" and r.get("changed")
                                   for r in added), added
                    elif generation == 1:
                        assert candidates[0] == "时", candidates
                        words = request(sock, reader, {
                            "op": "list_user_words", "offset": 0, "limit": 100,
                        })
                        assert any(
                            entry["code"] == "xi'an" and entry["text"] == "新案"
                            for reply in words if reply.get("effect") == "user_words"
                            for entry in reply["entries"]
                        ), words
                        cleared = request(sock, reader, {"op": "clear_learning"})
                        assert any(r.get("effect") == "learning_cleared" and r.get("changed")
                                   for r in cleared), cleared
                        updated = next(r for r in cleared if r.get("effect") == "update")
                        assert updated["candidates"][0] == "是", updated
                    else:
                        assert candidates[0] == "是", candidates
                        words = request(sock, reader, {
                            "op": "list_user_words", "offset": 0, "limit": 100,
                        })
                        assert any(
                            entry["code"] == "xi'an" and entry["text"] == "新案"
                            for reply in words if reply.get("effect") == "user_words"
                            for entry in reply["entries"]
                        ), words
                finally:
                    reader.close()
                    sock.close()
            finally:
                daemon.terminate()
                daemon.wait(timeout=3)
        if generation == 0:
            history = Path(temp) / "learned.toml"
            assert history.is_file(), "selection history was not saved"
            assert 'text = "时"' in history.read_text(encoding="utf-8")
            assert 'code = "xi\'an"' in history.read_text(encoding="utf-8")
    print(f"{'Wayland-free build' if headless else 'default build'}: "
          "selection learning, clear, user-word preservation, and restart passed")
