#!/usr/bin/env bash
# Exercise desktop autostart when the status item runs before the daemon.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/tmp
cargo build --offline --locked -p fcitx-daemon -p fcitx-tray
runner=${DBUS_RUN_SESSION_BIN:-dbus-run-session}
command -v "$runner" >/dev/null || {
    echo 'check-tray-startup: dbus-run-session is required' >&2
    exit 2
}
runner_args=()
if [ -n "${DBUS_DAEMON_BIN:-}" ]; then
    runner_args+=("--dbus-daemon=$DBUS_DAEMON_BIN")
fi
"$runner" "${runner_args[@]}" -- python3 - <<'PY'
import os
import json
from pathlib import Path
import stat
import subprocess
import tempfile
import time

root = Path.cwd()
with tempfile.TemporaryDirectory(prefix="tray-startup.", dir=root / "target/tmp") as temp:
    runtime = Path(temp) / "runtime"
    runtime.mkdir(mode=0o700)
    config = Path(temp) / "config.toml"
    config.write_text("version = 1\n")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config))
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("DISPLAY", None)

    def title(service):
        result = subprocess.run(
            ["busctl", "--user", "--json=short", "get-property", service,
             "/StatusNotifierItem", "org.kde.StatusNotifierItem", "Title"],
            env=env, capture_output=True, text=True, check=True,
        )
        return json.loads(result.stdout)["data"]

    tray = subprocess.Popen([str(root / "target/debug/fcitx-tray")], env=env)
    daemon = None
    try:
        directory = runtime / "fcitx-rs"
        lock = directory / "tray.lock"
        for _ in range(50):
            if lock.is_file():
                break
            assert tray.poll() is None, "tray exited before creating its lock"
            time.sleep(0.1)
        assert lock.is_file(), "tray did not create its private runtime directory"
        assert stat.S_IMODE(directory.stat().st_mode) == 0o700
        assert stat.S_IMODE(lock.stat().st_mode) == 0o600
        assert not (directory / "socket").exists(), "daemon started too early"
        service = f"org.kde.StatusNotifierItem-{tray.pid}-1"
        for _ in range(50):
            try:
                initial = title(service)
                break
            except subprocess.CalledProcessError:
                assert tray.poll() is None, "tray exited before registering"
                time.sleep(0.1)
        else:
            raise AssertionError("tray did not register on the private session bus")
        assert initial == "fcitx-rs · disconnected", initial

        daemon = subprocess.Popen(
            [str(root / "target/debug/fcitxd"), "run"], env=env,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        for _ in range(50):
            if (directory / "socket").is_file():
                break
            assert daemon.poll() is None, "daemon exited before publishing its socket"
            time.sleep(0.1)
        assert (directory / "socket").is_file(), "daemon socket missing"
        for _ in range(50):
            if title(service) == "fcitx-rs · 拼音":
                break
            assert tray.poll() is None, "tray exited after daemon startup"
            time.sleep(0.1)
        else:
            raise AssertionError("tray did not update to Pinyin after daemon startup")
        subprocess.run([str(root / "target/debug/fcitxd"), "engine", "direct"],
                       env=env, capture_output=True, check=True)
        switched_at = time.monotonic()
        while time.monotonic() - switched_at < 1.2:
            if title(service) == "fcitx-rs · Keyboard":
                break
            time.sleep(0.03)
        else:
            raise AssertionError("tray icon did not follow the engine switch within 1.2 seconds")
        print(f"tray-first startup and engine switch passed; icon latency "
              f"{time.monotonic() - switched_at:.3f}s")
    finally:
        for process in (tray, daemon):
            if process is not None and process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
PY
