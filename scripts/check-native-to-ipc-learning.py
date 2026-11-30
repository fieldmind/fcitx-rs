#!/usr/bin/env python3
"""Hold an IPC composition while a native Wayland seat changes ranking."""

import json
import os
from pathlib import Path
import socket
import sys
import time


ready, release = map(Path, sys.argv[1:])
pointer = Path(os.environ["XDG_RUNTIME_DIR"]) / "fcitx-rs/socket"
sock = socket.socket(socket.AF_UNIX)
sock.settimeout(3)
sock.connect(pointer.read_text().strip())
reader = sock.makefile("r", encoding="utf-8")
assert json.loads(reader.readline())["version"] == 11


def request(frame):
    sock.sendall((json.dumps(frame) + "\n").encode())
    replies = []
    while True:
        reply = json.loads(reader.readline())
        if reply["effect"] == "done":
            return replies
        replies.append(reply)


try:
    request({"op": "focus"})
    for char in "shi":
        replies = request({"op": "key", "keysym": ord(char),
                           "modifiers": 0, "utf8": char})
    candidate = next(reply for reply in replies if reply["effect"] == "update")
    assert candidate["candidates"][0] == "是"
    assert candidate["candidates"][2] == "时"
    ready.touch()
    for _ in range(200):
        if release.exists():
            break
        time.sleep(0.05)
    assert release.exists(), "native selection did not complete"
    replies = request({"op": "key", "keysym": 32,
                       "modifiers": 0, "utf8": " "})
    committed = [reply["text"] for reply in replies if reply["effect"] == "commit"]
    assert committed == ["时"], replies
    print("IPC open composition used selection learned by native Wayland seat")
finally:
    reader.close()
    sock.close()
