#!/usr/bin/env python3
"""Rebuild the AOSP Pinyin and Wubi tables from vendored source data."""

import bz2
from collections import defaultdict
from pathlib import Path
import sys


ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "dict"
OUTPUT = ROOT / "crates/fcitx-core/src"


def aosp_rows():
    raw = bz2.decompress((SOURCE / "aosp-pinyin-raw.txt.bz2").read_bytes())
    best = {}
    for line in raw.decode("utf-16").splitlines():
        columns = line.split()
        if len(columns) < 4:
            continue
        text, frequency, _, *syllables = columns
        code = "".join(syllables)
        if not code.isascii() or not code.isalpha() or not text:
            continue
        weight = round(float(frequency) * 1000)
        key = (code.lower(), text)
        best[key] = max(weight, best.get(key, 0))
    return [(code, text, weight) for (code, text), weight in best.items()]


def wubi_rows():
    raw = bz2.decompress((SOURCE / "wubi-large-raw.txt.bz2").read_bytes())
    in_data = False
    order = defaultdict(int)
    rows = []
    for line in raw.decode("utf-8").splitlines():
        if line == "[数据]":
            in_data = True
            continue
        if not in_data:
            continue
        columns = line.split(maxsplit=1)
        if len(columns) != 2:
            continue
        code, text = columns
        if not code.isascii() or not code.isalpha() or len(code) > 4:
            continue
        rank = order[code]
        order[code] += 1
        rows.append((code.lower(), text, 1_000_000 - rank))
    return rows


def render(rows):
    rows.sort(key=lambda row: (row[0], -row[2], row[1]))
    return "".join(f"{text}\t{code}\t{weight}\n" for code, text, weight in rows).encode()


def main():
    check = sys.argv[1:] == ["--check"]
    if sys.argv[1:] not in ([], ["--check"]):
        raise SystemExit("usage: build-extra-dictionaries.py [--check]")
    for name, rows in (("dictionary-aosp.txt", aosp_rows()),
                       ("dictionary-wubi.txt", wubi_rows())):
        path = OUTPUT / name
        data = render(rows)
        if check:
            if not path.is_file() or path.read_bytes() != data:
                raise SystemExit(f"{path}: derived data differs from vendored source")
        else:
            path.write_bytes(data)
        print(f"{name}: {len(rows)} rows")


if __name__ == "__main__":
    main()
