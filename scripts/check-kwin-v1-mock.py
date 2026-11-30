#!/usr/bin/env python3
"""Exercise the KWin v1 adapter against a minimal private Wayland peer."""

import os
from pathlib import Path
import select
import socket
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
XML = Path("/usr/share/wayland-protocols/unstable/input-method/input-method-unstable-v1.xml")
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)


def run(*args):
    subprocess.run(args, cwd=ROOT, check=True)


run("cargo", "build", "--offline", "-p", "fcitx-daemon", "-p", "fcitx-kwin")
with tempfile.TemporaryDirectory(prefix="kwin-v1-", dir=ROOT / "target/tmp") as temporary:
    base = Path(temporary)
    header = base / "input-method-v1-server.h"
    protocol = base / "input-method-v1-protocol.c"
    mock = base / "kwin-v1-mock"
    run("wayland-scanner", "server-header", str(XML), str(header))
    run("wayland-scanner", "private-code", str(XML), str(protocol))
    flags = subprocess.check_output(
        ["pkg-config", "--cflags", "--libs", "wayland-server", "xkbcommon"],
        text=True,
    ).split()
    run("cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", str(base),
        str(ROOT / "tests/kwin-v1-mock.c"), str(protocol), *flags, "-o", str(mock))

    runtime = base / "runtime"
    runtime.mkdir(mode=0o700)
    config = base / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config))
    env.pop("WAYLAND_SOCKET", None)
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("DISPLAY", None)
    def start_daemon():
        process = subprocess.Popen(
            [str(ROOT / "target/debug/fcitxd"), "run"], env=env,
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
        )
        pointer = runtime / "fcitx-rs/socket"
        for _ in range(50):
            if pointer.is_file():
                return process
            if process.poll() is not None:
                raise RuntimeError(f"fcitxd exited: {process.stderr.read()}")
            time.sleep(0.05)
        raise RuntimeError("fcitxd did not publish its socket")

    daemon = start_daemon()
    server = adapter = None
    try:
        server_socket, client_socket = socket.socketpair()
        try:
            server = subprocess.Popen(
                [str(mock), str(server_socket.fileno())], env=env,
                pass_fds=(server_socket.fileno(),),
                stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                stderr=subprocess.PIPE, text=True,
            )
            adapter_env = dict(env, WAYLAND_SOCKET=str(client_socket.fileno()))
            adapter = subprocess.Popen(
                [str(ROOT / "target/debug/fcitx-kwin")], env=adapter_env,
                pass_fds=(client_socket.fileno(),),
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            )
        finally:
            server_socket.close()
            client_socket.close()

        ready, _, _ = select.select([server.stdout], [], [], 15)
        if not ready:
            raise RuntimeError("mock did not reach daemon restart phase")
        marker = server.stdout.readline().strip()
        if marker != "KWIN_V1_RESTART_READY":
            raise RuntimeError(f"mock exited before daemon restart: {marker}; {server.stderr.read()}")
        old_pid = daemon.pid
        daemon.terminate()
        daemon.wait(timeout=3)
        server.stdin.write("x")
        server.stdin.flush()
        ready, _, _ = select.select([server.stdout], [], [], 5)
        if not ready or server.stdout.readline().strip() != "KWIN_V1_FALLBACK_READY":
            raise RuntimeError("adapter did not forward keys while daemon was down")
        assert adapter.poll() is None, "adapter exited while daemon was down"
        daemon = start_daemon()
        assert daemon.pid != old_pid
        if adapter.poll() is not None:
            raise RuntimeError(f"adapter exited during daemon restart: {adapter.stderr.read()}")
        server.stdin.write("r")
        server.stdin.flush()
        server.stdin.close()
        out = server.stdout.read()
        err = server.stderr.read()
        server.wait(timeout=15)
        if server.returncode:
            if adapter.poll() is None:
                adapter.terminate()
            _, adapter_error = adapter.communicate(timeout=3)
            raise RuntimeError(f"mock failed ({server.returncode}): {err}; adapter: {adapter_error}")
        assert "preedit, hotplugged scale-2 panel and removal, stalled-buffer cap and recovery, commit, password bypass, key forwarding, daemon restart, reset, deactivate passed" in out, out
        assert daemon.poll() is None
        print(out.strip())
    finally:
        for process in (adapter, server, daemon):
            if process is not None and process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=3)
