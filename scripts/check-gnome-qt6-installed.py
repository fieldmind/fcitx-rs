#!/usr/bin/python3
"""Check installed Qt plugin and daemon through a user-manager-launched Qt app."""

from gi.repository import Gio, GLib
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
PREFIX = Path.home() / ".local/share/fcitx-rs"
if not (PREFIX / ".install-marker").is_file():
    PREFIX = Path("/usr/lib/fcitx-rs")
SOURCE_DAEMON = os.environ.get("FCITX_TEST_DAEMON")
REMOTE = "org.gnome.Mutter.RemoteDesktop"
REMOTE_PATH = "/org/gnome/Mutter/RemoteDesktop"
SESSION = "org.gnome.Mutter.RemoteDesktop.Session"


def manager_environment():
    output = subprocess.check_output(
        ["busctl", "--user", "--json=short", "get-property",
         "org.freedesktop.systemd1", "/org/freedesktop/systemd1",
         "org.freedesktop.systemd1.Manager", "Environment"],
        text=True,
    )
    return dict(item.split("=", 1) for item in json.loads(output)["data"])


def main():
    if sys.argv[1:] not in ([], ["--physical"], ["--physical-typing"], ["--physical-pointer"], ["--shell-environment"]):
        raise SystemExit("usage: check-gnome-qt6-installed.py [--physical|--physical-typing|--physical-pointer|--shell-environment]")
    shell_environment = sys.argv[1:] == ["--shell-environment"]
    physical = sys.argv[1:] in (["--physical"], ["--physical-typing"], ["--physical-pointer"])
    physical_pointer = sys.argv[1:] == ["--physical-pointer"]
    physical_visual = physical and sys.argv[1:] != ["--physical-typing"]
    learning = os.environ.get("FCITX_TEST_LEARNING") == "1"
    user_word = os.environ.get("FCITX_TEST_USER_WORD") == "1"
    restart = os.environ.get("FCITX_TEST_RESTART") == "1"
    appearance_reload = os.environ.get("FCITX_TEST_APPEARANCE_RELOAD") == "1"
    appearance_frontend = os.environ.get("FCITX_TEST_APPEARANCE_FRONTEND", "Widgets")
    if appearance_reload and (SOURCE_DAEMON is None or physical or appearance_frontend not in ("Widgets", "Quick")):
        raise RuntimeError("Qt appearance reload requires a source daemon, compositor keys, and Widgets or Quick")
    if appearance_reload and (learning or user_word):
        raise RuntimeError("run Qt appearance reload separately from learning and user-word gates")
    if learning and (SOURCE_DAEMON is None or physical):
        raise RuntimeError("Qt learning gate requires FCITX_TEST_DAEMON and compositor keys")
    if user_word and (SOURCE_DAEMON is None or physical):
        raise RuntimeError("Qt user-word gate requires FCITX_TEST_DAEMON and compositor keys")
    if restart and (SOURCE_DAEMON is None or physical or learning or user_word or appearance_reload):
        raise RuntimeError("Qt restart gate requires a private daemon and compositor keys")
    if "GNOME" not in os.environ.get("XDG_CURRENT_DESKTOP", ""):
        raise RuntimeError("GNOME session required")
    if os.environ.get("XDG_SESSION_TYPE") != "wayland":
        raise RuntimeError("GNOME Wayland session required")
    if not os.environ.get("QT6_ROOT"):
        raise SystemExit("check-gnome-qt6-installed: set QT6_ROOT to the matching Qt test root")
    qt_root = Path(os.environ["QT6_ROOT"]).resolve()
    plugin = PREFIX / "qt6/platforminputcontexts/libfcitxrsplatforminputcontextplugin.so"
    if not plugin.is_file():
        raise RuntimeError("installed Qt plugin missing")
    version = (PREFIX / "qt6/qt-version").read_text().strip()
    build_env = dict(
        os.environ,
        PKG_CONFIG_PATH=str(qt_root / "usr/lib/x86_64-linux-gnu/pkgconfig"),
        PKG_CONFIG_SYSROOT_DIR=str(qt_root),
        LD_LIBRARY_PATH=f"{qt_root}/usr/lib/x86_64-linux-gnu:{qt_root}/lib/x86_64-linux-gnu",
    )
    runtime_version = subprocess.check_output(
        ["pkg-config", "--modversion", "Qt6Gui"], env=build_env, text=True
    ).strip()
    if version != runtime_version:
        raise RuntimeError(f"installed Qt ABI {version} != runtime {runtime_version}")
    manager = manager_environment()
    if manager.get("QT_IM_MODULES") != "fcitx-rs;wayland":
        raise RuntimeError("user manager did not select fcitx-rs first for Qt")
    if str(PREFIX / "qt6") not in manager.get("QT_PLUGIN_PATH", "").split(":"):
        raise RuntimeError("user manager does not advertise installed Qt plugin")
    shell_module_environment = {}
    if shell_environment:
        lines = subprocess.check_output(["busctl", "--user", "list"], text=True).splitlines()
        shell_pid = next(int(parts[1]) for line in lines
                         if (parts := line.split()) and parts[0] == "org.gnome.Shell")
        entries = Path(f"/proc/{shell_pid}/environ").read_bytes().split(b"\0")
        shell_module_environment = {
            key: value for item in entries if b"=" in item
            for key, value in [os.fsdecode(item).split("=", 1)]
            if key in {"QT_PLUGIN_PATH", "QT_IM_MODULE", "QT_IM_MODULES"}
        }
    if SOURCE_DAEMON is None:
        daemon = PREFIX / "bin/fcitxd"
        pointer = Path(os.environ["XDG_RUNTIME_DIR"]) / "fcitx-rs/socket"
        socket = Path(pointer.read_text().strip())
        daemon_pid = int(socket.name.removeprefix("socket_"))
        if Path(f"/proc/{daemon_pid}/exe").resolve() != daemon:
            raise RuntimeError("installed daemon is not active")
    elif not Path(SOURCE_DAEMON).is_file():
        raise RuntimeError(f"source daemon is missing: {SOURCE_DAEMON}")

    (ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)
    base = Path(tempfile.mkdtemp(prefix="gnome-qt6-installed-", dir=ROOT / "target/tmp"))
    private_runtime = base / "runtime"
    private_daemon = None
    daemon_log = None
    entry = base / "qt-entry"
    flags = subprocess.check_output(
        ["pkg-config", "--cflags", "--libs", "Qt6Widgets"],
        env=build_env, text=True,
    ).split()
    subprocess.run(
        ["c++", "-std=c++17", "-fPIC", "-Wall", "-Wextra", "-Werror",
         str(ROOT / "tests/kwin-qt-entry.cpp"), *flags,
         f"-Wl,-rpath-link,{qt_root}/usr/lib/x86_64-linux-gnu",
         "-o", str(entry)],
        cwd=ROOT, env=build_env, check=True,
    )
    quick_entry = base / "qt-quick-entry"
    quick_flags = subprocess.check_output(
        ["pkg-config", "--cflags", "--libs", "Qt6Quick"],
        env=build_env, text=True,
    ).split()
    subprocess.run(
        ["c++", "-std=c++17", "-fPIC", "-Wall", "-Wextra", "-Werror",
         str(ROOT / "tests/qt6-quick-entry.cpp"), *quick_flags,
         f"-Wl,-rpath-link,{qt_root}/usr/lib/x86_64-linux-gnu",
         "-o", str(quick_entry)],
        cwd=ROOT, env=build_env, check=True,
    )
    restart_entry = base / "qt-restart-entry"
    if restart:
        subprocess.run(
            ["c++", "-std=c++17", "-fPIC", "-Wall", "-Wextra", "-Werror",
             str(ROOT / "tests/qt6-restart-entry.cpp"), *flags,
             f"-Wl,-rpath-link,{qt_root}/usr/lib/x86_64-linux-gnu",
             "-o", str(restart_entry)],
            cwd=ROOT, env=build_env, check=True,
        )
    (base / "qt.conf").write_text(
        f"[Paths]\nPlugins={qt_root}/usr/lib/x86_64-linux-gnu/qt6/plugins\n",
        encoding="utf-8",
    )

    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None) if not physical else None
    session_path = None
    if bus is not None:
        session_path = bus.call_sync(
            REMOTE, REMOTE_PATH, REMOTE, "CreateSession", None,
            GLib.VariantType("(o)"), Gio.DBusCallFlags.NONE, 3000, None,
        ).unpack()[0]

    def call(method, arguments=None):
        return bus.call_sync(REMOTE, session_path, SESSION, method,
                             arguments, None, Gio.DBusCallFlags.NONE,
                             3000, None)

    def key(sym):
        call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (sym, True)))
        call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (sym, False)))
        time.sleep(0.08)

    app = None
    gtk_app = None
    unit = None
    try:
        if SOURCE_DAEMON is not None:
            private_runtime.mkdir(mode=0o700)
            config = base / "config.toml"
            config.write_text("version = 1\n", encoding="utf-8")
            daemon_env = dict(os.environ, XDG_RUNTIME_DIR=str(private_runtime),
                              FCITX_RS_CONFIG=str(config), WAYLAND_DISPLAY="fcitx-no-compositor")
            daemon_log = (base / "daemon.err").open("w")
            private_daemon = subprocess.Popen([SOURCE_DAEMON, "run"], env=daemon_env,
                                              stderr=daemon_log)
            pointer = private_runtime / "fcitx-rs/socket"
            for _ in range(50):
                if pointer.is_file():
                    break
                if private_daemon.poll() is not None:
                    raise RuntimeError("source daemon exited before publishing IPC")
                time.sleep(0.1)
            if not pointer.is_file():
                raise RuntimeError("source daemon did not publish IPC")
        if not physical:
            call("Start")
        cases = (
            ("Widgets", [str(entry)], "Qt Wayland Entry: committed 是，", []),
            ("Quick", [str(quick_entry), str(ROOT / "tests/qt6-quick-entry.qml")],
             "Qt Quick TextInput: preedit, popup, committed 是，",
             [f"--setenv=QML_IMPORT_PATH={qt_root}/usr/lib/x86_64-linux-gnu/qt6/qml",
              "--setenv=QT_QUICK_BACKEND=software"]),
        )
        if appearance_reload:
            cases = tuple(case for case in cases if case[0] == appearance_frontend)
        if restart:
            cases = ()
        for label, argv, expected, extra_env in cases:
            if appearance_reload:
                expected = expected.replace("是，", "市")
            elif physical_pointer:
                expected = expected.replace("是，", "市")
            unit = f"fcitx-qt6-installed-check-{os.getpid()}-{label.lower()}"
            command = [
                "systemd-run", "--user", "--pipe", "--wait", "--collect",
                f"--unit={unit}",
                f"--setenv=LD_LIBRARY_PATH={build_env['LD_LIBRARY_PATH']}",
                "--setenv=QT_QPA_PLATFORM=wayland",
                "--setenv=FCITX_EXPECT_QT_POPUP=1",
                *(f"--setenv={key}={value}"
                  for key, value in shell_module_environment.items()),
                *(["--setenv=FCITX_EXPECT_QT_TEXT=市"] if appearance_reload or physical_pointer else []),
                *([f"--setenv=XDG_RUNTIME_DIR={private_runtime}",
                   f"--setenv=WAYLAND_DISPLAY={Path(os.environ['XDG_RUNTIME_DIR']) / os.environ['WAYLAND_DISPLAY']}",
                   f"--setenv=DBUS_SESSION_BUS_ADDRESS={os.environ['DBUS_SESSION_BUS_ADDRESS']}"]
                  if private_daemon is not None else []),
                *(["--setenv=FCITX_MANUAL_TEST=1"] if physical else []),
                *extra_env, *argv,
            ]
            if physical:
                if physical_pointer:
                    print(f"Qt {label}: type shi with the physical keyboard, then double-click the second candidate with the physical mouse; check that the panel appears beside the caret.", flush=True)
                else:
                    print(f"Qt {label}: type shi, with the physical keyboard; check that the candidate panel appears beside the caret.", flush=True)
            app = subprocess.Popen(command, stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE, text=True)
            time.sleep(1.0)
            if app.poll() is not None:
                out, err = app.communicate()
                raise RuntimeError(f"Qt {label} exited before typing: {out}\n{err}")
            if not physical:
                for sym in (0xFF1B, ord("s"), ord("h"), ord("i")):
                    key(sym)
                if appearance_reload:
                    key(0xFF53)
                    config.write_text(
                        "version = 1\n[candidate_window]\npinyin = 'vertical'\n"
                        "[appearance]\ntheme = 'dark'\nfont_size = 20\n",
                        encoding="utf-8",
                    )
                    log_path = base / "daemon.err"
                    prior = log_path.read_text().count("configuration reloaded")
                    subprocess.run([SOURCE_DAEMON, "reload"], env=daemon_env,
                                   check=True, capture_output=True)
                    for _ in range(50):
                        if log_path.read_text().count("configuration reloaded") > prior:
                            break
                        time.sleep(0.1)
                    else:
                        raise RuntimeError(f"source daemon did not reload: {log_path.read_text()}")
                    key(ord(" "))
                else:
                    key(ord(","))
            out, err = app.communicate(timeout=68 if physical else 15 if appearance_reload else 10)
            app = None
            if expected not in out:
                raise RuntimeError(f"installed Qt {label} typing failed: {out}\n{err}")
            if physical_visual:
                try:
                    with open("/dev/tty", encoding="utf-8") as tty:
                        print(f"Qt {label}: was the candidate panel beside the caret"
                              f"{' and did the physical mouse select 市' if physical_pointer else ''}? Type yes: ",
                              end="", flush=True)
                        confirmed = tty.readline().strip() == "yes"
                except OSError as error:
                    raise RuntimeError("physical-key check requires an interactive terminal") from error
                if not confirmed:
                    raise RuntimeError(f"Qt {label} panel placement was not confirmed")
                with (base / "visual-confirmation.txt").open("a", encoding="utf-8") as proof:
                    proof.write(f"Qt {label}: candidate panel beside caret"
                                f"{' and physical mouse selection' if physical_pointer else ''} confirmed\n")
            print(f"GNOME Wayland installed Qt6 {label} typed {'市' if appearance_reload or physical_pointer else '是，'}")
            unit = None
        if restart:
            for label, argv, expected, extra_env in (
                ("Widgets", [str(restart_entry)],
                 "Qt Wayland restart: stale preedit cleared; committed 是，", []),
                ("Quick", [str(quick_entry), str(ROOT / "tests/qt6-quick-entry.qml")],
                 "Qt Quick restart: stale preedit cleared; committed 是，",
                 [f"--setenv=QML_IMPORT_PATH={qt_root}/usr/lib/x86_64-linux-gnu/qt6/qml",
                  "--setenv=QT_QUICK_BACKEND=software",
                  "--setenv=FCITX_QUICK_EXPECT_RESTART=1"]),
            ):
                unit = f"fcitx-qt6-restart-{os.getpid()}-{label.lower()}"
                app = subprocess.Popen([
                    "systemd-run", "--user", "--pipe", "--wait", "--collect",
                    f"--unit={unit}",
                    f"--setenv=LD_LIBRARY_PATH={build_env['LD_LIBRARY_PATH']}",
                    "--setenv=QT_QPA_PLATFORM=wayland",
                    f"--setenv=XDG_RUNTIME_DIR={private_runtime}",
                    f"--setenv=WAYLAND_DISPLAY={Path(os.environ['XDG_RUNTIME_DIR']) / os.environ['WAYLAND_DISPLAY']}",
                    f"--setenv=DBUS_SESSION_BUS_ADDRESS={os.environ['DBUS_SESSION_BUS_ADDRESS']}",
                    *extra_env, *argv,
                ], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                time.sleep(1.0)
                key(0xFF1B)
                for symbol in "shi":
                    key(ord(symbol))
                previous_socket = pointer.read_text().strip()
                private_daemon.terminate()
                private_daemon.wait(timeout=3)
                for _ in range(30):
                    if not pointer.exists():
                        break
                    time.sleep(0.1)
                else:
                    raise RuntimeError("old Qt daemon did not remove its socket")
                private_daemon = subprocess.Popen([SOURCE_DAEMON, "run"], env=daemon_env,
                                                  stderr=daemon_log)
                for _ in range(50):
                    if pointer.is_file():
                        break
                    if private_daemon.poll() is not None:
                        raise RuntimeError("restarted Qt daemon exited")
                    time.sleep(0.1)
                else:
                    raise RuntimeError("restarted Qt daemon did not publish IPC")
                if pointer.read_text().strip() == previous_socket:
                    raise RuntimeError("restarted Qt daemon reused its socket")
                for symbol in "shi,":
                    key(ord(symbol))
                out, err = app.communicate(timeout=12)
                app = None
                if expected not in out:
                    raise RuntimeError(f"Qt {label} restart failed: {out}\n{err}")
                print(f"GNOME Wayland Qt6 {label} reconnected after daemon restart")
                unit = None
        if learning or user_word:
            def learning_case(label, argv, extra_env, symbols, expected="时"):
                nonlocal app, unit
                unit = f"fcitx-qt6-learning-{os.getpid()}-{label.lower()}"
                command = [
                    "systemd-run", "--user", "--pipe", "--wait", "--collect",
                    f"--unit={unit}",
                    f"--setenv=LD_LIBRARY_PATH={build_env['LD_LIBRARY_PATH']}",
                    "--setenv=QT_QPA_PLATFORM=wayland",
                    "--setenv=FCITX_EXPECT_QT_POPUP=1",
                    f"--setenv=FCITX_EXPECT_QT_TEXT={expected}",
                    f"--setenv=XDG_RUNTIME_DIR={private_runtime}",
                    f"--setenv=WAYLAND_DISPLAY={Path(os.environ['XDG_RUNTIME_DIR']) / os.environ['WAYLAND_DISPLAY']}",
                    f"--setenv=DBUS_SESSION_BUS_ADDRESS={os.environ['DBUS_SESSION_BUS_ADDRESS']}",
                    *extra_env, *argv,
                ]
                app = subprocess.Popen(command, stdout=subprocess.PIPE,
                                       stderr=subprocess.PIPE, text=True)
                time.sleep(1.0)
                if app.poll() is not None:
                    out, err = app.communicate()
                    raise RuntimeError(f"Qt {label} exited before learning: {out}\n{err}")
                key(0xFF1B)
                for sym in symbols:
                    key(sym)
                out, err = app.communicate(timeout=10)
                app = None
                if f"committed {expected}" not in out:
                    raise RuntimeError(f"Qt {label} expected {expected}: {out}\n{err}")
                print(f"GNOME Wayland Qt6 {label} committed {expected}")
                unit = None

        if user_word:
            added = subprocess.run(
                [SOURCE_DAEMON, "user-word", "add", "pinyin", "zz", "自造词"],
                env=daemon_env, capture_output=True, text=True, check=True,
            )
            if added.stdout.strip() != "changed":
                raise RuntimeError(f"Qt user word was not added: {added.stdout}")
            learning_case("WidgetsUserWord", [str(entry)], [],
                          [ord(char) for char in "zz "], "自造词")
            learning_case("QuickUserWord", [str(quick_entry),
                          str(ROOT / "tests/qt6-quick-entry.qml")],
                          [f"--setenv=QML_IMPORT_PATH={qt_root}/usr/lib/x86_64-linux-gnu/qt6/qml",
                           "--setenv=QT_QUICK_BACKEND=software"],
                          [ord(char) for char in "zz "], "自造词")

            gtk_entry = base / "gtk4-entry"
            gtk_flags = subprocess.check_output(
                ["pkg-config", "--cflags", "--libs", "gtk4"], text=True,
            ).split()
            subprocess.run(["cc", str(ROOT / "tests/native-wayland-entry.c"),
                            "-o", str(gtk_entry), *gtk_flags], check=True)
            gtk_env = dict(
                os.environ,
                XDG_RUNTIME_DIR=str(private_runtime),
                WAYLAND_DISPLAY=str(Path(os.environ["XDG_RUNTIME_DIR"]) /
                                    os.environ["WAYLAND_DISPLAY"]),
                GTK_PATH=f"{PREFIX / 'gtk4'}:{PREFIX / 'gtk3'}",
                GTK_IM_MODULE="fcitx-rs",
                GTK_IM_MODULE_FILE=str(PREFIX / "gtk3/3.0.0/immodules.cache"),
                GDK_BACKEND="wayland",
                GSK_RENDERER="cairo",
                FCITX_EXPECT_CONTEXT="fcitx-rs",
                FCITX_EXPECT_TEXT="自造词",
                FCITX_CHECK_PREEDIT="1",
                FCITX_CHECK_POPUP="1",
            )
            app = subprocess.Popen([str(gtk_entry)], env=gtk_env,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            time.sleep(0.8)
            if app.poll() is not None:
                out, err = app.communicate()
                raise RuntimeError(f"GTK4 exited before mixed-client typing: {out}\n{err}")
            key(0xFF1B)
            key(ord("z"))
            key(ord("z"))
            time.sleep(2.8)
            key(ord(" "))
            out, err = app.communicate(timeout=8)
            app = None
            if "committed 自造词" not in out:
                raise RuntimeError(f"GTK4 mixed-client user word failed: {out}\n{err}")
            print("GNOME Wayland GTK4 and Qt6 used one private user dictionary")

            present_marker = base / "present-gtk4"
            gtk_app = subprocess.Popen(
                [str(gtk_entry)],
                env=dict(gtk_env, FCITX_MANUAL_TEST="1",
                         FCITX_EXPECT_TEXT="是自造词",
                         FCITX_PRESENT_ON_FILE=str(present_marker)),
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            )
            time.sleep(0.8)
            key(0xFF1B)
            for symbol in "shi":
                key(ord(symbol))
            time.sleep(0.5)
            learning_case("WidgetsDuringGtkOpen", [str(entry)], [],
                          [ord(char) for char in "zz "], "自造词")
            present_marker.touch()
            if not select.select([gtk_app.stdout], [], [], 3)[0]:
                raise RuntimeError("GTK4 did not request focus after Qt client exited")
            if gtk_app.stdout.readline().strip() != "PRESENT_REQUESTED":
                raise RuntimeError("GTK4 focus marker was not acknowledged")
            time.sleep(0.5)
            for symbol in "zz ":
                key(ord(symbol))
            out, err = gtk_app.communicate(timeout=8)
            gtk_app = None
            if "committed 是自造词" not in out:
                raise RuntimeError(f"GTK4/Qt focus handoff failed: {out}\n{err}")
            print("GNOME Wayland GTK4 and Qt6 shared a daemon across focus transfer")

        if learning:
            # The baseline Widgets/Quick cases above commit 是 for shi.
            # Start the cross-client promotion check with an empty ranking.
            subprocess.run([SOURCE_DAEMON, "learning", "clear"],
                           env=daemon_env, capture_output=True, text=True, check=True)
            learning_case("WidgetsSelected", [str(entry)], [],
                          [ord(char) for char in "shi3"])
            learning_case("QuickPromoted", [str(quick_entry),
                          str(ROOT / "tests/qt6-quick-entry.qml")],
                          [f"--setenv=QML_IMPORT_PATH={qt_root}/usr/lib/x86_64-linux-gnu/qt6/qml",
                           "--setenv=QT_QUICK_BACKEND=software"],
                          [ord(char) for char in "shi "])
            private_daemon.terminate()
            private_daemon.wait(timeout=3)
            history = base / "learned.toml"
            if 'text = "时"' not in history.read_text(encoding="utf-8"):
                raise RuntimeError("Qt selection was not persisted")
            pointer = private_runtime / "fcitx-rs/socket"
            for _ in range(30):
                if not pointer.is_file():
                    break
                time.sleep(0.1)
            if pointer.is_file():
                raise RuntimeError("old Qt test daemon did not remove its socket")
            private_daemon = subprocess.Popen([SOURCE_DAEMON, "run"], env=daemon_env,
                                              stderr=daemon_log)
            for _ in range(50):
                if pointer.is_file():
                    break
                if private_daemon.poll() is not None:
                    raise RuntimeError("restarted Qt test daemon exited")
                time.sleep(0.1)
            if not pointer.is_file():
                raise RuntimeError("restarted Qt test daemon did not publish IPC")
            learning_case("WidgetsPersisted", [str(entry)], [],
                          [ord(char) for char in "shi "])
        daemon_label = "source daemon" if private_daemon is not None else "installed daemon"
        print(f"GNOME Wayland installed Qt6 plugin and {daemon_label} passed: {base}")
    finally:
        if session_path is not None:
            try:
                call("Stop")
            except Exception:
                pass
        if app is not None and app.poll() is None and unit is not None:
            subprocess.run(["systemctl", "--user", "stop", f"{unit}.service"],
                           check=False)
            app.terminate()
            app.wait(timeout=3)
        if gtk_app is not None and gtk_app.poll() is None:
            gtk_app.terminate()
            gtk_app.wait(timeout=3)
        if private_daemon is not None:
            private_daemon.terminate()
            private_daemon.wait(timeout=3)
        if daemon_log is not None:
            daemon_log.close()


if __name__ == "__main__":
    main()
