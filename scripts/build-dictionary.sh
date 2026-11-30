#!/usr/bin/env bash
# Build the derived pinyin dictionary for the M5 gate.
#
# Inputs (vendored, LGPL-2.1-or-later, from the Debian source package
# documented in dict/PROVENANCE.md):
#   dict/pinyin_table.txt  rows: <text><TAB><code alternatives><TAB><weight>
#   dict/phrase.txt        rows: <text><SPACE><frequency>
#
# Canonical reading rule: the first code alternative of the source row,
# with tone digits stripped. A phrase is kept only when every character
# exists in the character table.
#
# Output: crates/fcitx-core/src/dictionary.txt (derived, reproducible,
# covered by scripts/check-dictionary.sh). Data columns:
#   text <TAB> pinyin <TAB> weight
# Global order: pinyin lexicographic, then weight descending, then text.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/tmp
export TMPDIR="$PWD/target/tmp"
python3 - <<'PY'
import hashlib

CHAR_TABLE = "dict/pinyin_table.txt"
PHRASE_TABLE = "dict/phrase.txt"
import os
OUTPUT = os.environ.get("FCITX_DICTIONARY_OUTPUT", "crates/fcitx-core/src/dictionary.txt")


def rows(path):
    out = []
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            line = line.rstrip("\n")
            if line and not line.startswith("#"):
                out.append(line)
    return out


def canonical(code_field):
    """First code alternative, tone digits stripped, syllables joined."""
    first = code_field.strip().split()[0]
    return "".join(ch for ch in first if not ch.isdigit())


chars = {}
for line in rows(CHAR_TABLE):
    text, code, weight = line.split("\t")
    if text not in chars or int(weight) > chars[text][1]:
        chars[text] = (canonical(code), int(weight))

phrases = {}
dropped = 0
for line in rows(PHRASE_TABLE):
    text, weight = line.split(" ")
    if not all(ch in chars for ch in text):
        dropped += 1
        continue
    # Phrase codes concatenate the per-character readings.
    code = "".join(chars[ch][0] for ch in text)
    if text not in phrases or int(weight) > phrases[text][1]:
        phrases[text] = (canonical(code), int(weight))

merged = dict(chars)
merged.update(phrases)

groups = {}
for text, (code, weight) in merged.items():
    groups.setdefault(code, []).append((weight, text))

lines = []
for code in sorted(groups):
    for weight, text in sorted(groups[code], key=lambda t: (-t[0], t[1])):
        lines.append(f"{text}\t{code}\t{weight}\n")
payload = "".join(lines)

def sha(data):
    return hashlib.sha256(data).hexdigest()


body = payload.encode("utf-8")
header = (
    "# fcitx-rs derived pinyin dictionary\n"
    f"# sources: {CHAR_TABLE} (sha256 {sha(open(CHAR_TABLE,'rb').read())}), "
    f"{PHRASE_TABLE} (sha256 {sha(open(PHRASE_TABLE,'rb').read())})\n"
    f"# entries: {body.count(bytes([10]))}\n"
    "# canonical reading: first code alternative, tone digits stripped\n"
    "# order: pinyin lexicographic, then weight descending, then text\n"
    f"# payload_sha256: {sha(body)}\n"
)
with open(OUTPUT, "w", encoding="utf-8") as out:
    out.write(header + payload)
print(f"derived entries: {body.count(bytes([10]))}, dropped unresolvable phrases: {dropped}")
PY
