#!/usr/bin/env python3
"""Check buffered request progress and bounded replies against a private daemon."""

import json
import os
from pathlib import Path
import select
import signal
import socket
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
subprocess.run(["cargo", "build", "--offline", "-p", "fcitx-daemon"], cwd=ROOT, check=True)
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)

with tempfile.TemporaryDirectory(prefix="ipc-backpressure-", dir=ROOT / "target/tmp") as temporary:
    base = Path(temporary)
    runtime = base / "runtime"
    runtime.mkdir(mode=0o700)
    config = base / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config))
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("DISPLAY", None)
    process = subprocess.Popen(
        [str(ROOT / "target/debug/fcitxd"), "run"],
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        pointer = runtime / "fcitx-rs/socket"
        for _ in range(100):
            if pointer.is_file():
                break
            if process.poll() is not None:
                raise RuntimeError(f"daemon exited: {process.stderr.read()}")
            time.sleep(0.02)
        else:
            raise RuntimeError("daemon did not publish its socket")
        address = pointer.read_text().strip()

        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(3)
            client.connect(address)
            with client.makefile("rwb", buffering=0) as stream:
                assert json.loads(stream.readline())["effect"] == "ready"
                # All 40 frames fit in one read. The 33rd must still be
                # serviced after the per-tick decoding limit is reached.
                client.sendall(b'{"op":"focus"}\n' * 40)
                completed = 0
                while completed < 40:
                    try:
                        line = stream.readline()
                    except TimeoutError as error:
                        raise RuntimeError(f"only {completed} of 40 buffered requests completed") from error
                    if json.loads(line)["effect"] == "done":
                        completed += 1

        # The protocol limit counts JSON bytes but not its newline. A
        # maximal valid frame must survive the daemon's read buffer.
        prefix = b'{"op":"hello","client":"'
        suffix = b'","app_id":null}'
        exact = prefix + b"x" * (65536 - len(prefix) - len(suffix)) + suffix
        assert len(exact) == 65536
        with socket.socket(socket.AF_UNIX) as boundary:
            boundary.settimeout(3)
            boundary.connect(address)
            with boundary.makefile("rwb", buffering=0) as stream:
                assert json.loads(stream.readline())["effect"] == "ready"
                stream.write(exact + b"\n")
                assert json.loads(stream.readline())["effect"] == "done"

        with socket.socket(socket.AF_UNIX) as oversized:
            oversized.settimeout(3)
            oversized.connect(address)
            with oversized.makefile("rwb", buffering=0) as stream:
                assert json.loads(stream.readline())["effect"] == "ready"
                stream.write(exact + b"x\n")
                assert stream.readline() == b"", "oversized frame was accepted"

        with socket.socket(socket.AF_UNIX) as stalled:
            stalled.settimeout(8)
            stalled.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
            stalled.connect(address)
            assert json.loads(stalled.recv(4096).split(b"\n", 1)[0])["effect"] == "ready"
            disconnected = False
            # Keep each burst far below the inbound limit. Responses
            # accumulate because this client never reads them.
            for _ in range(1500):
                try:
                    stalled.sendall(b'{"op":"focus"}\n' * 16)
                except (BrokenPipeError, ConnectionResetError):
                    disconnected = True
                    break
                time.sleep(0.002)
            if not disconnected:
                # A peer that has stopped reading must be disconnected,
                # even if its whole request burst reached the kernel.
                while True:
                    try:
                        data = stalled.recv(65536)
                    except ConnectionResetError:
                        break
                    if not data:
                        break

        with socket.socket(socket.AF_UNIX) as healthy:
            healthy.settimeout(3)
            healthy.connect(address)
            with healthy.makefile("rwb", buffering=0) as stream:
                assert json.loads(stream.readline())["effect"] == "ready"
                healthy.sendall(b'{"op":"focus"}\n')
                while json.loads(stream.readline())["effect"] != "done":
                    pass

        with socket.socket(socket.AF_UNIX) as reloading:
            reloading.settimeout(3)
            reloading.connect(address)
            assert json.loads(reloading.recv(4096).split(b"\n", 1)[0])["effect"] == "ready"
            # Each acknowledged SIGHUP queues a refresh for this idle
            # connection. Signal acknowledgement avoids coalescing.
            reload_log = b""
            for expected in range(1, 66):
                process.send_signal(signal.SIGHUP)
                deadline = time.monotonic() + 3
                while reload_log.count(b"configuration reloaded") < expected:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or not select.select([process.stderr], [], [], remaining)[0]:
                        raise RuntimeError(f"reload {expected} was not acknowledged")
                    reload_log += os.read(process.stderr.fileno(), 4096)
            assert reloading.recv(1) == b"", "reload replies grew without a limit"
        with socket.socket(socket.AF_UNIX) as healthy:
            healthy.settimeout(3)
            healthy.connect(address)
            with healthy.makefile("rwb", buffering=0) as stream:
                assert json.loads(stream.readline())["effect"] == "ready"
                healthy.sendall(b'{"op":"focus"}\n')
                while json.loads(stream.readline())["effect"] != "done":
                    pass
        assert process.poll() is None, "daemon stopped after a stalled peer"
        print("IPC: exact-limit frame accepted, oversized frame rejected, buffered frames drained, stalled reader and reload queue retired")
    finally:
        process.terminate()
        try:
            process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate()
