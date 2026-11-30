#!/usr/bin/env python3
"""Verify user words over headless IPC, including persistence and removal."""

import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
subprocess.run(["cargo", "build", "--offline", "-p", "fcitx-daemon",
                "--no-default-features"], cwd=ROOT, check=True)
BINARY = ROOT / "target/debug/fcitxd"
(ROOT / "target/tmp").mkdir(exist_ok=True)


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


def run_daemon(env, runtime, fn):
    daemon = subprocess.Popen([str(BINARY), "run"], env=env,
                              stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    try:
        sock, reader = connect(runtime)
        try:
            fn(sock, reader)
        finally:
            reader.close()
            sock.close()
    finally:
        daemon.terminate()
        _, errors = daemon.communicate(timeout=5)
        assert daemon.returncode in (0, -15), errors.decode()


def compose(sock, reader, code="zz"):
    request(sock, reader, {"op": "unfocus"})
    request(sock, reader, {"op": "focus"})
    for char in code:
        replies = request(sock, reader, {"op": "key", "keysym": ord(char),
                                           "modifiers": 0, "utf8": char})
    return next(reply for reply in replies if reply["effect"] == "update")


with tempfile.TemporaryDirectory(prefix="user-words.", dir=ROOT / "target/tmp") as temp:
    runtime = Path(temp) / "runtime"
    runtime.mkdir(mode=0o700)
    config = Path(temp) / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config))
    for name in ("WAYLAND_DISPLAY", "DISPLAY", "XDG_CURRENT_DESKTOP",
                 "XDG_SESSION_TYPE", "DBUS_SESSION_BUS_ADDRESS"):
        env.pop(name, None)

    def add(sock, reader):
        assert request(sock, reader, {"op": "add_user_word", "engine": "pinyin",
                                      "code": "zz", "text": "自造词"})[0]["changed"]
        listed = subprocess.run([str(BINARY), "user-word", "list"], env=env,
                                capture_output=True, text=True, check=True)
        assert "pinyin\tzz\t自造词" in listed.stdout
        words = request(sock, reader, {"op": "list_user_words", "offset": 0, "limit": 100})[0]
        assert words["total"] == 1 and words["entries"][0]["text"] == "自造词"
        assert compose(sock, reader)["candidates"][0] == "自造词"
        selected = request(sock, reader, {"op": "key", "keysym": 32,
                                          "modifiers": 0, "utf8": " "})
        assert [item["text"] for item in selected if item["effect"] == "commit"] == ["自造词"]
        assert compose(sock, reader, "shi")["candidates"][0] == "是"
        request(sock, reader, {"op": "key", "keysym": 0xff54,
                               "modifiers": 0, "utf8": None})
        committed = request(sock, reader, {"op": "key", "keysym": ord(","),
                                           "modifiers": 0, "utf8": ","})
        assert [item["text"] for item in committed if item["effect"] == "commit"] == ["师", "，"]

    run_daemon(env, runtime, add)
    history = Path(temp) / "learned.toml"
    assert 'user_word = true' in history.read_text(encoding="utf-8")

    def remove(sock, reader):
        assert compose(sock, reader, "shi")["candidates"][0] == "师"
        assert compose(sock, reader)["candidates"][0] == "自造词"
        removed = subprocess.run([str(BINARY), "user-word", "remove", "pinyin",
                                  "zz", "自造词"], env=env, capture_output=True,
                                 text=True, check=True)
        assert removed.stdout.strip() == "changed"
        assert request(sock, reader, {"op": "list_user_words", "offset": 0,
                                      "limit": 100})[0]["total"] == 0
        assert "自造词" not in compose(sock, reader)["candidates"]

    run_daemon(env, runtime, remove)
    print("headless user words and punctuation selection learning passed across restart")
