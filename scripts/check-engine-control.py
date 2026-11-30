#!/usr/bin/env python3
"""Exercise desktop engine control against a private resident daemon."""

import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
subprocess.run(["cargo", "build", "--offline", "-p", "fcitx-daemon"], cwd=ROOT, check=True)
binary = ROOT / "target/debug/fcitxd"
(ROOT / "target/tmp").mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(prefix="engine-control.", dir=ROOT / "target/tmp") as temp:
    runtime = Path(temp) / "runtime"
    runtime.mkdir(mode=0o700)
    config = Path(temp) / "config.toml"
    config.write_text("version = 1\n", encoding="utf-8")
    env = dict(
        os.environ,
        XDG_RUNTIME_DIR=str(runtime),
        FCITX_RS_CONFIG=str(config),
        WAYLAND_DISPLAY="fcitx-no-compositor",
    )
    log = (Path(temp) / "daemon.err").open("w")
    daemon = subprocess.Popen([str(binary), "run"], env=env, stderr=log)
    try:
        pointer = runtime / "fcitx-rs/socket"
        for _ in range(50):
            if pointer.is_file():
                break
            assert daemon.poll() is None, "daemon exited before publishing socket"
            time.sleep(0.1)
        assert pointer.is_file(), "daemon did not publish socket"
        sock = socket.socket(socket.AF_UNIX)
        sock.settimeout(3)
        sock.connect(pointer.read_text().strip())
        reader = sock.makefile("r", encoding="utf-8")
        assert json.loads(reader.readline())["version"] == 11

        def request(frame):
            sock.sendall((json.dumps(frame) + "\n").encode())
            replies = []
            while True:
                line = reader.readline()
                assert line, "daemon closed client connection"
                reply = json.loads(line)
                if reply["effect"] == "done":
                    return replies
                replies.append(reply)

        def key(char):
            return request({"op": "key", "keysym": ord(char), "modifiers": 0, "utf8": char})

        def cli(*args, success=True):
            result = subprocess.run(
                [str(binary), "engine", *args], env=env,
                capture_output=True, text=True,
            )
            assert (result.returncode == 0) == success, (args, result)
            return result.stdout.strip()

        request({"op": "focus"})
        for char in "shi":
            replies = key(char)
        assert any(r.get("input") == "shi" and r.get("preedit") == "是"
                   and r.get("engine") == "pinyin" and r.get("page_index") == 0
                   and r.get("page_count", 0) > 1
                   and r.get("theme") == "light" and r.get("font_size") == 18
                   for r in replies), replies
        for char, expected_page in (("=", 1), ("]", 2), ("[", 1), ("-", 0)):
            replies = key(char)
            update = next(r for r in replies if r["effect"] == "update")
            assert update["page_index"] == expected_page, replies
            assert not any(r["effect"] == "commit" for r in replies), replies
        assert cli() == "pinyin"
        def shift_tap():
            request({"op": "key", "keysym": 0xffe1, "modifiers": 1,
                     "utf8": None})
            return request({"op": "key_release", "keysym": 0xffe1,
                            "modifiers": 0})

        first_shift = shift_tap()
        assert [r["text"] for r in first_shift if r["effect"] == "commit"] == ["是"], first_shift
        assert cli() == "direct"
        shift_tap()
        assert cli() == "pinyin"
        assert cli("direct") == "direct"
        replies = key("a")
        assert not any(r["effect"] == "commit" for r in replies), replies
        assert any(r["effect"] == "forward_key" for r in replies), replies
        cli("missing-engine", success=False)
        assert cli() == "direct"
        assert cli("pinyin") == "pinyin"
        commits = []
        for char in "shi,":
            commits.extend(r["text"] for r in key(char) if r["effect"] == "commit")
        assert "".join(commits) == "是，", commits
        for char, expected in ((",", "，"), (".", "。")):
            replies = key(char)
            assert [r["text"] for r in replies if r["effect"] == "commit"] == [expected], replies
        phrase_commits = []
        for char in "nihaoshijie":
            replies = key(char)
            phrase_commits.extend(r["text"] for r in replies if r["effect"] == "commit")
            assert not any(r["effect"] == "forward_key" for r in replies), replies
        assert phrase_commits == ["你好"], phrase_commits
        assert any(r.get("input") == "shijie" and r.get("preedit") == "世界"
                   for r in replies), replies
        replies = key(" ")
        assert [r["text"] for r in replies if r["effect"] == "commit"] == ["世界"], replies
        for char in "shi":
            replies = key(char)
        initial = next(r for r in replies if r["effect"] == "update")
        assert len(initial["candidates"]) > 1, initial
        replies = request({"op": "key", "keysym": 0xff53,
                           "modifiers": 0, "utf8": None})
        moved = next(r for r in replies if r["effect"] == "update")
        assert moved["selected_slot"] == 1, moved
        assert moved["preedit"] == moved["candidates"][1], moved
        replies = key(" ")
        assert [r["text"] for r in replies if r["effect"] == "commit"] == [moved["preedit"]], replies
        for char in "shi":
            replies = key(char)
        current = next(r for r in replies if r["effect"] == "update")
        page_request = {"op": "page_candidates", "forward": True,
                        "page_index": current["page_index"], "input": current["input"]}
        page_replies = request(page_request)
        assert next(r for r in page_replies if r["effect"] == "update")["page_index"] == 1
        assert not any(r["effect"] == "update" for r in request(page_request))
        back = dict(page_request, forward=False, page_index=1)
        assert next(r for r in request(back) if r["effect"] == "update")["page_index"] == 0
        candidate = current["candidates"][1]
        selection = {"op": "select_candidate", "slot": 1,
                     "page_index": current["page_index"],
                     "input": current["input"], "text": candidate}
        stale = dict(selection, text="not the displayed candidate")
        assert not any(r["effect"] == "commit" for r in request(stale))
        assert [r["text"] for r in request(selection) if r["effect"] == "commit"] == [candidate]
        assert not any(r["effect"] == "commit" for r in request(selection))
        request({"op": "unfocus"})
        assert not any(r["effect"] == "commit" for r in request(selection))
        assert cli("direct") == "direct"
        replies = key(",")
        assert not any(r["effect"] == "commit" for r in replies), replies
        assert any(r["effect"] == "forward_key" for r in replies), replies
        config.write_text(
            "version = 1\nengines = ['pinyin', 'aosp-pinyin', 'wubi', 'direct']\n"
            "[candidate_window]\nwubi = 'vertical'\n"
            "[appearance]\ntheme = 'dark'\nfont_size = 22\n",
            encoding="utf-8",
        )
        subprocess.run([str(binary), "reload"], env=env, check=True,
                       capture_output=True, text=True)
        expected_engines = ["pinyin", "aosp-pinyin", "wubi", "direct"]
        for _ in range(100):
            listed = cli("--list").splitlines()
            if listed == expected_engines:
                break
            time.sleep(0.1)
        else:
            raise AssertionError(f"reload did not apply engines: {listed}")
        assert cli("aosp-pinyin") == "aosp-pinyin"
        for char in "shi":
            replies = key(char)
        assert any(r.get("preedit") == "是" and r.get("engine") == "aosp-pinyin"
                   for r in replies), replies
        assert [r["text"] for r in key(" ") if r["effect"] == "commit"] == ["是"]
        assert cli("wubi") == "wubi"
        for char in "wq":
            replies = key(char)
        assert any(r.get("preedit") == "你" and r.get("engine") == "wubi"
                   and r.get("vertical_candidates") is True
                   and r.get("theme") == "dark" and r.get("font_size") == 22
                   for r in replies), replies
        assert [r["text"] for r in key(" ") if r["effect"] == "commit"] == ["你"]
        print("engine control, Pinyin, AOSP Pinyin, Wubi, direct passthrough, and reload passed")
    finally:
        daemon.terminate()
        daemon.wait(timeout=3)
        log.close()
