#!/usr/bin/python3
"""Type through user-manager-selected GTK modules and the installed daemon."""

from gi.repository import Gio, GLib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
PREFIX = Path.home() / ".local/share/fcitx-rs"
if not (PREFIX / ".install-marker").is_file():
    PREFIX = Path("/usr/lib/fcitx-rs")
REMOTE = "org.gnome.Mutter.RemoteDesktop"
REMOTE_PATH = "/org/gnome/Mutter/RemoteDesktop"
SESSION = "org.gnome.Mutter.RemoteDesktop.Session"


def compile_fixture(source: Path, output: Path, package: str) -> None:
    flags = subprocess.check_output(
        ["pkg-config", "--cflags", "--libs", package], text=True
    ).split()
    subprocess.run(["cc", str(source), "-o", str(output), *flags], check=True)


def main() -> None:
    args = sys.argv[1:]
    if len(args) != len(set(args)) or set(args) - {"--xwayland", "--phrase-boundary", "--shift-toggle", "--appearance-reload", "--shell-environment"}:
        raise SystemExit("usage: check-gnome-live-installed.py [--xwayland] [--phrase-boundary] [--shift-toggle] [--appearance-reload] [--shell-environment]")
    xwayland = "--xwayland" in args
    phrase_boundary = "--phrase-boundary" in args
    shift_toggle = "--shift-toggle" in args
    appearance_reload = "--appearance-reload" in args
    shell_environment = "--shell-environment" in args
    if sum((phrase_boundary, shift_toggle, appearance_reload)) > 1:
        raise SystemExit("typing gates must be run separately")
    if shell_environment and appearance_reload:
        raise SystemExit("shell environment and appearance reload are separate gates")
    if "GNOME" not in os.environ.get("XDG_CURRENT_DESKTOP", ""):
        raise RuntimeError("GNOME desktop required")
    if os.environ.get("XDG_SESSION_TYPE") != "wayland":
        raise RuntimeError("GNOME Wayland session required")
    subprocess.run(["scripts/check-live-session.sh", "--current"], cwd=ROOT, check=True)
    shell_module_environment = {}
    if shell_environment:
        lines = subprocess.check_output(["busctl", "--user", "list"], text=True).splitlines()
        shell_pid = next(int(parts[1]) for line in lines
                         if (parts := line.split()) and parts[0] == "org.gnome.Shell")
        entries = Path(f"/proc/{shell_pid}/environ").read_bytes().split(b"\0")
        shell_module_environment = {
            key: value for item in entries if b"=" in item
            for key, value in [os.fsdecode(item).split("=", 1)]
            if key in {"GTK_PATH", "GTK_IM_MODULE_FILE", "GTK_IM_MODULE"}
        }
    if appearance_reload:
        subprocess.run(["cargo", "build", "--offline", "-p", "fcitx-daemon"], cwd=ROOT, check=True)
    root = Path(tempfile.mkdtemp(prefix="gnome-live-installed-", dir=ROOT / "target/tmp"))
    gtk4 = root / "gtk4-entry"
    gtk3 = root / "gtk3-entry"
    compile_fixture(ROOT / "tests/native-wayland-entry.c", gtk4, "gtk4")
    compile_fixture(ROOT / "tests/gtk3-wayland-entry.c", gtk3, "gtk+-3.0")
    private_daemon = None
    private_env = None
    private_log = root / "daemon.err"
    if appearance_reload:
        runtime = root / "runtime"
        runtime.mkdir(mode=0o700)
        config = root / "config.toml"
        config.write_text("version = 1\n", encoding="utf-8")
        display = os.environ["WAYLAND_DISPLAY"]
        if not display.startswith("/"):
            display = str(Path(os.environ["XDG_RUNTIME_DIR"]) / display)
        private_env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime),
                           FCITX_RS_CONFIG=str(config), WAYLAND_DISPLAY=display)

    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    session = bus.call_sync(
        REMOTE, REMOTE_PATH, REMOTE, "CreateSession", None,
        GLib.VariantType("(o)"), Gio.DBusCallFlags.NONE, 3000, None,
    ).unpack()[0]

    daemon = PREFIX / "bin/fcitxd"
    original_engine = None
    if shift_toggle:
        original_engine = subprocess.check_output([daemon, "engine"], text=True).strip()

    def engine() -> str:
        return subprocess.check_output([daemon, "engine"], text=True).strip()

    def select_engine(name: str) -> None:
        subprocess.run([daemon, "engine", name], check=True, capture_output=True, text=True)

    def call(method: str, args=None):
        return bus.call_sync(
            REMOTE, session, SESSION, method, args, None,
            Gio.DBusCallFlags.NONE, 3000, None,
        )

    def key(keysym: int) -> None:
        call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (keysym, True)))
        call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (keysym, False)))
        time.sleep(0.06)

    app = None
    unit = None
    session_started = False
    try:
        if appearance_reload:
            with private_log.open("w") as errors:
                private_daemon = subprocess.Popen(
                    [str(ROOT / "target/debug/fcitxd"), "run"], env=private_env,
                    stdout=subprocess.DEVNULL, stderr=errors,
                )
            for _ in range(50):
                if (runtime / "fcitx-rs/socket").is_file():
                    break
                if private_daemon.poll() is not None:
                    raise RuntimeError(f"private daemon exited: {private_log.read_text()}")
                time.sleep(0.1)
            else:
                raise RuntimeError(f"private daemon did not publish its socket: {private_log.read_text()}")
        call("Start")
        session_started = True
        families = [("GTK4", gtk4), ("GTK3", gtk3)]
        for family, binary in families:
            if appearance_reload and family == "GTK3":
                pointer = runtime / "fcitx-rs/socket"
                old_pointer = pointer.read_text() if pointer.exists() else None
                private_daemon.terminate()
                private_daemon.wait(timeout=3)
                (root / "learned.toml").unlink(missing_ok=True)
                with private_log.open("w") as errors:
                    private_daemon = subprocess.Popen(
                        [str(ROOT / "target/debug/fcitxd"), "run"], env=private_env,
                        stdout=subprocess.DEVNULL, stderr=errors,
                    )
                for _ in range(50):
                    if pointer.is_file() and pointer.read_text() != old_pointer:
                        break
                    if private_daemon.poll() is not None:
                        raise RuntimeError(f"private daemon restart failed: {private_log.read_text()}")
                    time.sleep(0.1)
                else:
                    raise RuntimeError(f"private daemon did not republish its socket: {private_log.read_text()}")
            if appearance_reload:
                config.write_text("version = 1\n", encoding="utf-8")
                previous_reloads = private_log.read_text().count("configuration reloaded")
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"],
                               env=private_env, check=True, capture_output=True)
                for _ in range(50):
                    if private_log.read_text().count("configuration reloaded") > previous_reloads:
                        break
                    time.sleep(0.1)
                else:
                    raise RuntimeError(f"private daemon did not reset: {private_log.read_text()}")
            if shift_toggle:
                select_engine("pinyin")
            if phrase_boundary:
                expected = "你好世界"
            elif shift_toggle:
                expected = "abcX是，"
            elif appearance_reload:
                expected = "市"
            else:
                expected = "是，"
            unit = f"fcitx-gtk-installed-check-{os.getpid()}-{family.lower()}"
            command = [
                "systemd-run", "--user", "--pipe", "--wait", "--collect",
                f"--unit={unit}",
                f"--setenv=GDK_BACKEND={'x11' if xwayland else 'wayland'}",
                f"--setenv=FCITX_EXPECT_TEXT={expected}",
                "--setenv=FCITX_CHECK_PREEDIT=1",
                "--setenv=FCITX_CHECK_POPUP=1",
            ]
            if appearance_reload:
                prefix = PREFIX
                command.extend([
                    f"--setenv=XDG_RUNTIME_DIR={private_env['XDG_RUNTIME_DIR']}",
                    f"--setenv=WAYLAND_DISPLAY={private_env['WAYLAND_DISPLAY']}",
                    f"--setenv=GTK_PATH={prefix / 'gtk4'}:{prefix / 'gtk3'}",
                    f"--setenv=GTK_IM_MODULE_FILE={prefix / 'gtk3/3.0.0/immodules.cache'}",
                    "--setenv=GTK_IM_MODULE=fcitx-rs",
                    "--setenv=FCITX_MANUAL_TEST=1",
                ])
            elif shell_environment:
                command.extend(f"--setenv={key}={value}"
                               for key, value in shell_module_environment.items())
            else:
                command.append("--property=UnsetEnvironment=GTK_IM_MODULE")
            if family == "GTK4":
                command.append("--setenv=FCITX_EXPECT_CONTEXT=fcitx-rs")
            if phrase_boundary and family == "GTK3":
                command.append("--setenv=FCITX_EXPECT_PREEDIT=世界")
            display_type = "GdkX11Display" if xwayland else "GdkWaylandDisplay"
            command.append(f"--setenv=FCITX_EXPECT_GDK_DISPLAY_TYPE={display_type}")
            command.append(str(binary))
            app = subprocess.Popen(
                command,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            )
            time.sleep(0.8)
            if app.poll() is not None:
                out, err = app.communicate()
                raise RuntimeError(f"{family} exited before typing: {out}\n{err}")
            key(0xFF1B)  # Escape clears a preceding composition.
            if shift_toggle:
                key(0xFFE1)  # Shift tap selects Keyboard (ABC).
                if engine() != "direct":
                    raise RuntimeError(f"{family} Shift tap did not select ABC")
                for letter in "abc":
                    key(ord(letter))
                key(0xFFE1)  # The next tap restores Pinyin.
                if engine() != "pinyin":
                    raise RuntimeError(f"{family} Shift tap did not restore Pinyin")
                call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (0xFFE1, True)))
                try:
                    key(ord("X"))  # Shift+letter must pass through as ordinary text.
                finally:
                    call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (0xFFE1, False)))
                if engine() != "pinyin":
                    raise RuntimeError(f"{family} Shift+letter changed the source")
            for letter in ("nihaoshijie" if phrase_boundary else "shi"):
                key(ord(letter))
            time.sleep(2.8)  # The fixture inspects the open candidate popup.
            if appearance_reload:
                key(0xFF53)  # Highlight the second candidate.
                config.write_text(
                    "version = 1\n[candidate_window]\npinyin = 'vertical'\n"
                    "[appearance]\ntheme = 'dark'\nfont_size = 20\n",
                    encoding="utf-8",
                )
                previous_reloads = private_log.read_text().count("configuration reloaded")
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"],
                               env=private_env, check=True, capture_output=True)
                for _ in range(50):
                    if private_log.read_text().count("configuration reloaded") > previous_reloads:
                        break
                    time.sleep(0.1)
                else:
                    raise RuntimeError(f"private daemon did not reload: {private_log.read_text()}")
                key(ord(" "))
            else:
                key(ord(" ") if phrase_boundary else ord(","))
            out, err = app.communicate(timeout=35 if appearance_reload else 8)
            if app.returncode:
                raise RuntimeError(f"{family} installed typing failed: {out}\n{err}")
            print(f"{family} {'XWayland' if xwayland else 'Wayland'} installed typing: {out.strip()}")
            app = None
            unit = None
    finally:
        if app is not None and app.poll() is None:
            if unit is not None:
                subprocess.run(["systemctl", "--user", "stop", f"{unit}.service"],
                               check=False)
            app.terminate()
            app.wait(timeout=3)
        try:
            if session_started:
                call("Stop")
        finally:
            if original_engine is not None:
                select_engine(original_engine)
            if private_daemon is not None and private_daemon.poll() is None:
                private_daemon.terminate()
                private_daemon.wait(timeout=3)
    path = "XWayland GTK4/GTK3" if xwayland else "Wayland GTK4/GTK3"
    runtime_label = "source daemon and installed modules" if appearance_reload else "installed daemon and modules"
    print(f"GNOME {path} {runtime_label} typed successfully: {root}")


if __name__ == "__main__":
    main()
