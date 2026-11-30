#!/usr/bin/python3
"""Send compositor key events to installed GTK modules on live GNOME Wayland.

The daemon uses a private socket, so this checks application integration
without claiming that the installed release activated at login.
"""

from gi.repository import Gio, GLib
import os
from pathlib import Path
import select
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
PREFIX = Path.home() / ".local/share/fcitx-rs"
DAEMON = Path(os.environ.get("FCITX_TEST_DAEMON", PREFIX / "bin/fcitxd"))
GTK3_ROOT = Path(os.environ.get("FCITX_GTK3_MODULE_ROOT", PREFIX / "gtk3"))
GTK4_ROOT = Path(os.environ.get("FCITX_GTK4_MODULE_ROOT", PREFIX / "gtk4"))
REMOTE = "org.gnome.Mutter.RemoteDesktop"
REMOTE_PATH = "/org/gnome/Mutter/RemoteDesktop"
SESSION = "org.gnome.Mutter.RemoteDesktop.Session"


def compile_fixture(source, output, package):
    flags = subprocess.check_output(
        ["pkg-config", "--cflags", "--libs", package], text=True
    ).split()
    subprocess.run(["cc", str(source), "-o", str(output), *flags], check=True)


def wait_for_file(path, process):
    for _ in range(30):
        if path.is_file():
            return
        if process.poll() is not None:
            raise RuntimeError("private fcitxd exited before publishing its socket")
        time.sleep(0.1)
    raise RuntimeError("private fcitxd did not publish its socket")


def main():
    user_word = os.environ.get("FCITX_TEST_USER_WORD") == "1"
    candidate_nav = os.environ.get("FCITX_TEST_CANDIDATE_NAV") == "1"
    vertical_nav = os.environ.get("FCITX_TEST_CANDIDATE_NAV_VERTICAL") == "1"
    source_punct = os.environ.get("FCITX_TEST_SOURCE_PUNCT") == "1"
    if "GNOME" not in os.environ.get("XDG_CURRENT_DESKTOP", ""):
        raise RuntimeError("a GNOME desktop is required")
    if os.environ.get("XDG_SESSION_TYPE") != "wayland":
        raise RuntimeError("a GNOME Wayland session is required")
    if not DAEMON.is_file():
        raise RuntimeError(f"daemon binary is missing: {DAEMON}")
    original_runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    wayland = os.environ["WAYLAND_DISPLAY"]
    display = wayland if wayland.startswith("/") else str(original_runtime / wayland)

    (ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="gnome-remote-", dir=ROOT / "target/tmp"))
    runtime = root / "runtime"
    runtime.mkdir(mode=0o700)
    config = root / "config.toml"
    appearance = os.environ.get("FCITX_TEST_APPEARANCE", "light")
    if appearance not in ("light", "dark"):
        raise RuntimeError("FCITX_TEST_APPEARANCE must be light or dark")
    config.write_text(
        "version = 1\n"
        + ("\n[appearance]\ntheme = 'dark'\nfont_size = 22\n" if appearance == "dark" else "")
        + ("\n[candidate_window]\npinyin = 'vertical'\n" if vertical_nav else "")
        + ("\n[punctuation]\nstyle = 'ascii'\n[punctuation.by_source]\npinyin = 'chinese'\n" if source_punct else ""),
        encoding="utf-8",
    )
    gtk4 = root / "gtk4-entry"
    gtk3 = root / "gtk3-entry"
    compile_fixture(ROOT / "tests/native-wayland-entry.c", gtk4, "gtk4")
    compile_fixture(ROOT / "tests/gtk3-wayland-entry.c", gtk3, "gtk+-3.0")

    common = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config))
    daemon_env = dict(common, WAYLAND_DISPLAY="fcitx-no-compositor")
    daemon_log = (root / "daemon.err").open("w")
    daemon = subprocess.Popen(
        [str(DAEMON), "run"],
        env=daemon_env,
        stdout=subprocess.DEVNULL,
        stderr=daemon_log,
    )
    app = None
    other_app = None
    bus = None
    session_path = None
    try:
        wait_for_file(runtime / "fcitx-rs/socket", daemon)
        bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        session_path = bus.call_sync(
            REMOTE, REMOTE_PATH, REMOTE, "CreateSession", None,
            GLib.VariantType("(o)"), Gio.DBusCallFlags.NONE, 3000, None,
        ).unpack()[0]

        def call(method, arguments=None):
            return bus.call_sync(
                REMOTE, session_path, SESSION, method, arguments, None,
                Gio.DBusCallFlags.NONE, 3000, None,
            )

        call("Start")

        if user_word:
            added = subprocess.run(
                [str(DAEMON), "user-word", "add", "pinyin", "zz", "自造词"],
                env=common, capture_output=True, text=True, check=True,
            )
            assert added.stdout.strip() == "changed", added.stdout

        def key(keysym):
            call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (keysym, True)))
            call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (keysym, False)))
            time.sleep(0.06)

        def focus_original(label):
            if not select.select([app.stdout], [], [], 3)[0]:
                raise RuntimeError(f"{label} did not request presentation")
            if app.stdout.readline().strip() != "PRESENT_REQUESTED":
                raise RuntimeError(f"{label} presentation marker was not acknowledged")
            if select.select([app.stdout], [], [], 1)[0]:
                if app.stdout.readline().strip() == "FOCUS_RETURNED":
                    print(f"{label} regained focus after presentation")
                    return
            # Mutter may decline a background window's bare present request.
            # Use the compositor's ordinary application switcher instead.
            for attempt in range(30):
                call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (0xFFE9, True)))
                key(0xFF1B)  # Alt+Escape cycles windows without an app switcher.
                call("NotifyKeyboardKeysym", GLib.Variant("(ub)", (0xFFE9, False)))
                if select.select([app.stdout], [], [], 0.2)[0]:
                    if app.stdout.readline().strip() == "FOCUS_RETURNED":
                        print(f"{label} regained focus after {attempt + 1} window switch(es)")
                        return
            raise RuntimeError(f"{label} did not regain compositor focus")

        families = () if os.environ.get("FCITX_GNOME_SWITCH_ONLY") == "1" else (("GTK4", gtk4), ("GTK3", gtk3))
        for family, binary in families:
            if candidate_nav and family == "GTK3":
                daemon.terminate()
                daemon.wait(timeout=3)
                (root / "learned.toml").unlink(missing_ok=True)
                daemon = subprocess.Popen(
                    [str(DAEMON), "run"], env=daemon_env,
                    stdout=subprocess.DEVNULL, stderr=daemon_log,
                )
                wait_for_file(runtime / "fcitx-rs/socket", daemon)
            base_env = dict(
                common,
                WAYLAND_DISPLAY=display,
                GTK_PATH=f"{GTK4_ROOT}:{GTK3_ROOT}",
                GTK_IM_MODULE="fcitx-rs",
                GTK_IM_MODULE_FILE=str(GTK3_ROOT / "3.0.0/immodules.cache"),
                GDK_BACKEND="wayland",
                GSK_RENDERER="cairo",
            )
            if family == "GTK4":
                base_env["FCITX_EXPECT_CONTEXT"] = "fcitx-rs"

            def launch(expected, **checks):
                nonlocal app
                app = subprocess.Popen(
                    [str(binary)],
                    env=dict(base_env, FCITX_EXPECT_TEXT=expected, **checks),
                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                )
                time.sleep(0.8)
                key(0xFF1B)  # Escape clears any compositor shortcut state.

            def finish(label, timeout=5):
                nonlocal app
                output, errors = app.communicate(timeout=timeout)
                if app.returncode:
                    raise RuntimeError(f"{family} {label} failed: {output}\n{errors}")
                print(f"{family} {label}: {output.strip()}")
                app = None

            def type_text(text):
                for letter in text:
                    key(ord(letter))

            if candidate_nav:
                launch("市", FCITX_CHECK_POPUP="1", FCITX_CHECK_PREEDIT="1")
                type_text("shi")
                time.sleep(2.8)
                key(0xFF54 if vertical_nav else 0xFF53)
                key(ord(" "))
                finish("vertical candidate navigation" if vertical_nav else "horizontal candidate navigation")
                continue

            if user_word:
                launch("自造词", FCITX_CHECK_POPUP="1", FCITX_CHECK_PREEDIT="1")
                type_text("zz")
                time.sleep(2.8)
                key(ord(" "))
                finish("shared user word")
                continue

            launch("是，", FCITX_CHECK_POPUP="1", FCITX_CHECK_PREEDIT="1")
            def active_engine():
                return subprocess.check_output(
                    [str(DAEMON), "engine"], env=common,
                    text=True,
                ).strip()

            key(0xFFE1)  # A tap of left Shift switches to Keyboard (ABC).
            assert active_engine() == "direct", (family, active_engine())
            key(0xFFE1)
            assert active_engine() == "pinyin", (family, active_engine())
            for letter in "shi":
                key(ord(letter))
            time.sleep(2.8)  # The fixture inspects the uncommitted popup.
            key(ord(","))
            finish("preedit, candidates, commit")

            launch("是，", FCITX_FOCUS_TEST="1", FCITX_CHECK_PREEDIT="1")
            type_text("shi,")
            time.sleep(1.1)  # The fixture moves focus at two seconds.
            type_text("shi,")
            finish("focus transfer", timeout=10)

            launch("是", FCITX_FOCUS_TEST="1", FCITX_CHECK_PREEDIT="1")
            type_text("shi")
            time.sleep(1.1)
            type_text("shi,")
            finish("open-composition focus transfer", timeout=10)

            launch("safe9", FCITX_PASSWORD_TEST="1")
            type_text("safe9")
            finish("password field")

            launch("α是是，β", FCITX_SURROUND_TEST="1", FCITX_CHECK_POPUP="1")
            type_text("shi")
            time.sleep(2.8)
            key(ord(","))
            finish("surrounding text")

            launch("是，是，")
            type_text("shi,")
            previous_socket = (runtime / "fcitx-rs/socket").read_text().strip()
            daemon.terminate()
            daemon.wait(timeout=3)
            for _ in range(30):
                if not (runtime / "fcitx-rs/socket").exists():
                    break
                time.sleep(0.1)
            else:
                raise RuntimeError("old daemon did not remove its socket pointer")
            daemon = subprocess.Popen(
                [str(DAEMON), "run"], env=daemon_env,
                stdout=subprocess.DEVNULL, stderr=daemon_log,
            )
            wait_for_file(runtime / "fcitx-rs/socket", daemon)
            if (runtime / "fcitx-rs/socket").read_text().strip() == previous_socket:
                raise RuntimeError("restarted daemon reused the old socket")
            type_text("shi,")
            finish("same-field daemon restart")
        if candidate_nav:
            print("GNOME GTK4 and GTK3 selected the highlighted candidate")
            return
        if user_word:
            print("GNOME GTK4 and GTK3 used the same private user dictionary")
            return
        switching_env = dict(
            common,
            WAYLAND_DISPLAY=display,
            GTK_PATH=f"{GTK4_ROOT}:{GTK3_ROOT}",
            GTK_IM_MODULE="fcitx-rs",
            GTK_IM_MODULE_FILE=str(GTK3_ROOT / "3.0.0/immodules.cache"),
            GDK_BACKEND="wayland",
            GSK_RENDERER="cairo",
            FCITX_MANUAL_TEST="1",
            FCITX_EXPECT_TEXT="是，",
            FCITX_CHECK_PREEDIT="1",
            FCITX_PRESENT_ON_FILE=str(root / "present-gtk4"),
        )
        app = subprocess.Popen(
            [str(gtk4)],
            env=dict(switching_env, FCITX_EXPECT_CONTEXT="fcitx-rs"),
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        time.sleep(0.8)
        key(0xFF1B)
        for letter in "shi":
            key(ord(letter))
        other_app = subprocess.Popen(
            [str(gtk3)], env=dict(switching_env, FCITX_EXPECT_TEXT="是，",
                                  FCITX_HOLD_AFTER_COMMIT="1"),
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        time.sleep(0.8)
        key(0xFF1B)
        for letter in "shi,":
            key(ord(letter))
        if not select.select([other_app.stdout], [], [], 5)[0] or \
                other_app.stdout.readline().strip() != "COMMIT_READY":
            raise RuntimeError("GTK3 application switch did not commit")
        print("GTK3 application switch: committed 是，")
        (root / "present-gtk4").touch()
        focus_original("GTK4")
        key(ord(","))
        try:
            output, errors = app.communicate(timeout=8)
        except subprocess.TimeoutExpired as exc:
            raise RuntimeError(f"GTK4 return timed out: {exc.stdout!r} {exc.stderr!r}") from exc
        if app.returncode:
            raise RuntimeError(f"GTK4 focus return failed: {output}\n{errors}")
        print(f"GTK4 focus return: {output.strip()}")
        app = None
        other_app.terminate()
        other_app.wait(timeout=3)
        other_app = None
        (root / "present-gtk3").unlink(missing_ok=True)
        app = subprocess.Popen(
            [str(gtk3)],
            env=dict(switching_env, FCITX_EXPECT_TEXT="是，",
                     FCITX_PRESENT_ON_FILE=str(root / "present-gtk3")),
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        time.sleep(0.8)
        key(0xFF1B)
        for letter in "shi":
            key(ord(letter))
        other_app = subprocess.Popen(
            [str(gtk4)],
            env=dict({k: v for k, v in switching_env.items()
                      if k != "FCITX_PRESENT_ON_FILE"},
                     FCITX_EXPECT_CONTEXT="fcitx-rs", FCITX_EXPECT_TEXT="是，",
                     FCITX_HOLD_AFTER_COMMIT="1"),
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        time.sleep(0.8)
        key(0xFF1B)
        for letter in "shi,":
            key(ord(letter))
        if not select.select([other_app.stdout], [], [], 5)[0] or \
                other_app.stdout.readline().strip() != "COMMIT_READY":
            raise RuntimeError("GTK4 reverse application switch did not commit")
        print("GTK4 reverse application switch: committed 是，")
        (root / "present-gtk3").touch()
        focus_original("GTK3")
        key(ord(","))
        output, errors = app.communicate(timeout=8)
        if app.returncode:
            raise RuntimeError(f"GTK3 focus return failed: {output}\n{errors}")
        print(f"GTK3 focus return: {output.strip()}")
        app = None
        other_app.terminate()
        other_app.wait(timeout=3)
        other_app = None
        if os.environ.get("FCITX_TEST_LEARNING") == "1":
            learning_env = dict(
                common, WAYLAND_DISPLAY=display,
                GTK_PATH=f"{GTK4_ROOT}:{GTK3_ROOT}",
                GTK_IM_MODULE="fcitx-rs",
                GTK_IM_MODULE_FILE=str(GTK3_ROOT / "3.0.0/immodules.cache"),
                GDK_BACKEND="wayland", GSK_RENDERER="cairo",
                FCITX_EXPECT_TEXT="时", FCITX_CHECK_PREEDIT="1",
            )

            def learn_case(label, binary, spelling):
                nonlocal app
                app = subprocess.Popen(
                    [str(binary)],
                    env=dict(learning_env, **({"FCITX_EXPECT_CONTEXT": "fcitx-rs"}
                                             if binary == gtk4 else {})),
                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                )
                time.sleep(0.8)
                key(0xFF1B)
                for letter in spelling:
                    key(ord(letter))
                output, errors = app.communicate(timeout=8)
                if app.returncode:
                    raise RuntimeError(f"{label} learning failed: {output}\n{errors}")
                print(f"{label}: {output.strip()}")
                app = None

            learn_case("GTK4 selected third candidate", gtk4, "shi3")
            learn_case("GTK3 used learned first candidate", gtk3, "shi ")
            daemon.terminate()
            daemon.wait(timeout=3)
            history = root / "learned.toml"
            if 'text = "时"' not in history.read_text(encoding="utf-8"):
                raise RuntimeError("explicit GTK4 selection was not persisted")
            daemon = subprocess.Popen(
                [str(DAEMON), "run"], env=daemon_env,
                stdout=subprocess.DEVNULL, stderr=daemon_log,
            )
            wait_for_file(runtime / "fcitx-rs/socket", daemon)
            learn_case("GTK4 used learned first candidate after restart", gtk4, "shi ")
        print(f"GNOME Wayland compositor-key GTK4/GTK3 integration passed: {root}")
    finally:
        if bus is not None and session_path is not None:
            try:
                call("Stop")
            except Exception:
                pass
        if app is not None and app.poll() is None:
            app.terminate()
            app.wait(timeout=3)
        if other_app is not None and other_app.poll() is None:
            other_app.terminate()
            other_app.wait(timeout=3)
        if daemon.poll() is None:
            daemon.terminate()
        daemon.wait(timeout=3)
        daemon_log.close()


if __name__ == "__main__":
    main()
