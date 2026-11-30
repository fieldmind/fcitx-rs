#!/usr/bin/env python3
"""An advertised native endpoint may stall without blocking IPC clients."""

import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import threading
import time


ROOT = Path(__file__).resolve().parents[1]
subprocess.run(["cargo", "build", "--offline", "-p", "fcitx-daemon"], cwd=ROOT, check=True)
BINARY = ROOT / "target/debug/fcitxd"
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)


def receive_exact(connection, count):
    data = b""
    while len(data) < count:
        part = connection.recv(count - len(data))
        if not part:
            raise EOFError
        data += part
    return data


def event(object_id, opcode, payload):
    return struct.pack("=II", object_id, ((len(payload) + 8) << 16) | opcode) + payload


def global_event(registry, name, interface, version):
    encoded = interface.encode() + b"\0"
    encoded += b"\0" * (-len(encoded) % 4)
    payload = struct.pack("=II", name, len(interface) + 1) + encoded
    payload += struct.pack("=I", version)
    return event(registry, 0, payload)


with tempfile.TemporaryDirectory(prefix="stalled-native.", dir=ROOT / "target/tmp") as temp:
    runtime = Path(temp) / "runtime"
    runtime.mkdir(mode=0o700)
    config = Path(temp) / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    wayland = socket.socket(socket.AF_UNIX)
    wayland.bind(str(runtime / "wayland-stalled-native"))
    wayland.listen(8)
    release = threading.Event()
    advertised = threading.Event()
    accepted_after_advertisement = threading.Event()

    def serve():
        first = True
        connections = []
        try:
            while not release.is_set():
                wayland.settimeout(0.2)
                try:
                    connection, _ = wayland.accept()
                except socket.timeout:
                    continue
                connections.append(connection)
                if not first:
                    accepted_after_advertisement.set()
                    continue  # The native worker or display monitor stalls here.
                first = False
                connection.settimeout(3)
                registry = callback = None
                while registry is None or callback is None:
                    object_id, word = struct.unpack("=II", receive_exact(connection, 8))
                    size, opcode = word >> 16, word & 0xffff
                    payload = receive_exact(connection, size - 8)
                    assert object_id == 1
                    if opcode == 1:
                        registry = struct.unpack("=I", payload)[0]
                    elif opcode == 0:
                        callback = struct.unpack("=I", payload)[0]
                connection.sendall(
                    global_event(registry, 2, "zwp_input_method_manager_v2", 1)
                    + global_event(registry, 3, "wl_seat", 1)
                    + event(callback, 0, struct.pack("=I", 1))
                )
                advertised.set()

        finally:
            for connection in connections:
                connection.close()

    server = threading.Thread(target=serve, daemon=True)
    server.start()
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime),
               FCITX_RS_CONFIG=str(config), WAYLAND_DISPLAY="wayland-stalled-native")
    with (Path(temp) / "daemon.err").open("w") as log:
        daemon = subprocess.Popen([str(BINARY), "run"], env=env, stderr=log)
        try:
            assert advertised.wait(timeout=3), "native endpoint was not advertised"
            assert accepted_after_advertisement.wait(timeout=3), "backend did not reconnect"
            pointer = runtime / "fcitx-rs/socket"
            deadline = time.monotonic() + 3
            while not pointer.is_file() and time.monotonic() < deadline:
                time.sleep(0.01)
            assert pointer.is_file(), "daemon did not publish IPC socket"
            with socket.socket(socket.AF_UNIX) as client:
                client.settimeout(2)
                client.connect(pointer.read_text().strip())
                reader = client.makefile("r", encoding="utf-8")
                hello = json.loads(reader.readline())
                assert hello["version"] == 11 and hello["placement"] == "native-unavailable", hello
                for frame in (
                    {"op": "focus"},
                    *({"op": "key", "keysym": ord(char), "modifiers": 0, "utf8": char}
                      for char in "shi"),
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
            wayland.close()
            server.join(timeout=2)
    print("stalled advertised native endpoint did not delay IPC conversion")
