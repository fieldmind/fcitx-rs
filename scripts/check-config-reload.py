#!/usr/bin/env python3
"""Exercise config reload against a private fcitxd and Unix socket."""

import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(["cargo", "build", "-p", "fcitx-daemon", "--offline"], cwd=ROOT, check=True)
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)


def send(sock, request):
    sock.write(json.dumps(request).encode() + b"\n")
    sock.flush()
    batch = []
    while True:
        frame = json.loads(sock.readline())
        batch.append(frame)
        if frame["effect"] == "done":
            return batch


with tempfile.TemporaryDirectory(prefix="fcitx-config-", dir=ROOT / "target/tmp") as temporary:
    base = Path(temporary)
    runtime = base / "runtime"
    runtime.mkdir()
    runtime.chmod(0o700)
    config = base / "config.toml"
    config.write_text("version = 1\n[pinyin]\npage_size = 9\n", encoding="utf-8")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), FCITX_RS_CONFIG=str(config))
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
            if pointer.exists():
                break
            if process.poll() is not None:
                raise AssertionError(f"daemon exited: {process.stderr.read()}")
            time.sleep(0.02)
        else:
            raise AssertionError("daemon did not publish a socket")

        with socket.socket(socket.AF_UNIX) as raw:
            raw.settimeout(3)
            raw.connect(pointer.read_text().strip())
            with raw.makefile("rwb", buffering=0) as sock:
                ready = json.loads(sock.readline())
                assert ready["effect"] == "ready", ready
                assert ready["engines"] == ["pinyin", "direct"], ready
                send(sock, {"op": "hello", "client": "test", "app_id": None})
                send(sock, {"op": "focus"})

                config.write_text(
                    "version = 1\n[pinyin]\npage_size = 9\n"
                    "[punctuation]\nstyle = 'ascii'\n",
                    encoding="utf-8",
                )
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"], env=env, check=True)
                time.sleep(0.15)
                for letter in "shi":
                    send(sock, {"op": "key", "keysym": ord(letter), "modifiers": 0, "utf8": letter})
                batch = send(sock, {"op": "key", "keysym": ord(","), "modifiers": 0, "utf8": ","})
                assert [frame["text"] for frame in batch if frame["effect"] == "commit"] == ["是", ","], batch

                for letter in "shi":
                    send(sock, {"op": "key", "keysym": ord(letter), "modifiers": 0, "utf8": letter})
                batch = send(sock, {"op": "key", "keysym": 0xFF53, "modifiers": 0})
                assert any(
                    frame["effect"] == "update" and frame["selected_slot"] == 1
                    for frame in batch
                ), batch
                send(sock, {"op": "set_output_height", "logical_height": 675})
                config.write_text(
                    "version = 1\n[candidate_window]\npinyin = 'vertical'\n"
                    "[pinyin]\npage_size = 9\n"
                    "[appearance]\ntheme = 'dark'\nfont_size = 20\n"
                    "[punctuation]\nstyle = 'ascii'\n"
                    "[hotkeys]\nswitch_engine = 'Alt+Space'\n",
                    encoding="utf-8",
                )
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"], env=env, check=True)
                time.sleep(0.15)
                batch = send(sock, {"op": "refresh"})
                assert any(
                    frame["effect"] == "update"
                    and frame["input"] == "shi"
                    and frame["selected_slot"] == 1
                    and frame["vertical_candidates"]
                    and len(frame["candidates"]) == 6
                    and frame["theme"] == "dark"
                    and frame["font_size"] == 20
                    for frame in batch
                ), batch
                assert not any(frame["effect"] == "commit" for frame in batch), batch
                assert send(sock, {"op": "refresh"}) == [{"effect": "done"}]
                batch = send(sock, {"op": "key", "keysym": 0x20, "modifiers": 0, "utf8": " "})
                assert [frame["text"] for frame in batch if frame["effect"] == "commit"] == ["市"], batch
                batch = send(sock, {"op": "key", "keysym": 0x20, "modifiers": 4, "utf8": " "})
                assert [frame["effect"] for frame in batch] == ["forward_key", "done"], batch
                batch = send(sock, {"op": "key", "keysym": 0x20, "modifiers": 8, "utf8": " "})
                assert not any(frame["effect"] == "forward_key" for frame in batch), batch
                batch = send(sock, {"op": "engine", "set": None})
                assert next(frame["active"] for frame in batch if frame["effect"] == "engine_status") == "direct", batch
                send(sock, {"op": "engine", "set": "pinyin"})

                config.write_text(
                    "version = 1\n[punctuation]\nstyle = 'ascii'\n"
                    "[punctuation.by_source]\npinyin = 'chinese'\n",
                    encoding="utf-8",
                )
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"], env=env, check=True)
                time.sleep(0.15)
                for letter in "shi":
                    send(sock, {"op": "key", "keysym": ord(letter), "modifiers": 0, "utf8": letter})
                batch = send(sock, {"op": "key", "keysym": ord(","), "modifiers": 0, "utf8": ","})
                assert [frame["text"] for frame in batch if frame["effect"] == "commit"] == ["是", "，"], batch

                for letter in "shi":
                    send(sock, {"op": "key", "keysym": ord(letter), "modifiers": 0, "utf8": letter})

                config.write_text("version = 1\nengines = ['direct']\n", encoding="utf-8")
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"], env=env, check=True)
                time.sleep(0.15)
                batch = send(sock, {"op": "key", "keysym": ord("a"), "modifiers": 0, "utf8": "a"})
                assert [frame["effect"] for frame in batch] == ["commit", "update", "forward_key", "done"], batch
                assert batch[0]["text"] == "是", batch

                config.write_text("version = 1\nengines = ['direct']\ntext_width = 'full'\n", encoding="utf-8")
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"], env=env, check=True)
                time.sleep(0.15)
                batch = send(sock, {"op": "key", "keysym": ord("a"), "modifiers": 0, "utf8": "a"})
                assert [frame["text"] for frame in batch if frame["effect"] == "commit"] == ["ａ"], batch
                batch = send(sock, {"op": "key", "keysym": 0x20, "modifiers": 0, "utf8": " "})
                assert [frame["text"] for frame in batch if frame["effect"] == "commit"] == ["　"], batch
                batch = send(sock, {"op": "key", "keysym": ord("a"), "modifiers": 4, "utf8": "a"})
                assert [frame["effect"] for frame in batch] == ["forward_key", "done"], batch

                config.write_text("version = 2\n", encoding="utf-8")
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"], env=env, check=True)
                time.sleep(0.15)
                batch = send(sock, {"op": "key", "keysym": ord("b"), "modifiers": 0, "utf8": "b"})
                assert [frame["text"] for frame in batch if frame["effect"] == "commit"] == ["ｂ"], batch

                def active_engine():
                    batch = send(sock, {"op": "engine", "set": None})
                    return next(frame["active"] for frame in batch if frame["effect"] == "engine_status")

                def shift_tap():
                    send(sock, {"op": "key", "keysym": 0xffe1, "modifiers": 1, "utf8": None})
                    return send(sock, {"op": "key_release", "keysym": 0xffe1, "modifiers": 0})

                config.write_text(
                    "version = 1\nengines = ['pinyin', 'direct']\n"
                    "[hotkeys]\ntoggle_direct = 'disabled'\n",
                    encoding="utf-8",
                )
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"], env=env, check=True)
                time.sleep(0.15)
                send(sock, {"op": "engine", "set": "pinyin"})
                assert active_engine() == "pinyin"
                disabled_tap = shift_tap()
                assert active_engine() == "pinyin", "disabled Shift tap changed source"
                assert not any(frame["effect"] == "source_changed" for frame in disabled_tap)

                config.write_text("version = 1\n", encoding="utf-8")
                subprocess.run([str(ROOT / "target/debug/fcitxd"), "reload"], env=env, check=True)
                time.sleep(0.15)
                enabled_tap = shift_tap()
                assert active_engine() == "direct", "re-enabled Shift tap did not change source"
                assert any(
                    frame["effect"] == "source_changed"
                    and frame["engine"] == "direct"
                    and frame["theme"] == "light"
                    for frame in enabled_tap
                ), enabled_tap
        print("config reload: live candidate appearance, punctuation, full-width text, Shift toggle, and invalid replacement passed")
    finally:
        process.terminate()
        try:
            _, errors = process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            _, errors = process.communicate()
        if "invalid configuration; keeping active configuration" not in errors:
            raise AssertionError(errors)
