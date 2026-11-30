#!/usr/bin/env python3
"""A stale PID socket and two concurrent starts leave one live daemon."""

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

with tempfile.TemporaryDirectory(prefix="single-daemon-", dir=ROOT / "target/tmp") as temporary:
    base = Path(temporary)
    runtime = base / "runtime"
    runtime.mkdir(mode=0o700)
    socket_dir = runtime / "fcitx-rs"
    socket_dir.mkdir(mode=0o700)
    stale = socket_dir / f"socket_{os.getpid()}"
    with socket.socket(socket.AF_UNIX) as abandoned:
        abandoned.bind(str(stale))
    pointer = socket_dir / "socket"
    pointer.write_text(f"{stale}\n", encoding="utf-8")
    config = base / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config))
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("DISPLAY", None)
    processes = [
        subprocess.Popen(
            [str(ROOT / "target/debug/fcitxd"), "run"],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )
        for _ in range(2)
    ]
    try:
        for _ in range(100):
            live = [process for process in processes if process.poll() is None]
            if len(live) == 1 and pointer.is_file():
                break
            time.sleep(0.02)
        else:
            raise RuntimeError("expected exactly one advertised daemon")
        winner = live[0]
        loser = next(process for process in processes if process is not winner)
        if loser.wait(timeout=2) == 0:
            raise RuntimeError("second daemon unexpectedly succeeded")
        socket_path = Path(pointer.read_text().strip())
        if stale.exists():
            raise RuntimeError("abandoned socket with a reused PID was not pruned")
        with socket.socket(socket.AF_UNIX) as connection:
            connection.settimeout(2)
            connection.connect(str(socket_path))
            ready = json.loads(connection.recv(65536).split(b"\n", 1)[0])
        if ready.get("effect") != "ready":
            raise RuntimeError(f"winner did not answer handshake: {ready!r}")
        winner.terminate()
        winner.wait(timeout=3)
        if pointer.exists():
            raise RuntimeError("winner left a published pointer after shutdown")
        print("single daemon: loser rejected, winner served and cleaned up")
    finally:
        for process in processes:
            if process.poll() is None:
                process.kill()
            process.wait()
