#!/usr/bin/env bash
# M5 dictionary provenance gate. Verifies that the embedded
# dictionary is byte-reproducible from the vendored sources and
# records the current digests. A mismatch means either the derived
# file drifted from the sources or the derivation changed without a
# re-derive, and the gate fails.
set -euo pipefail
export TMPDIR="${TMPDIR:-$PWD/target/tmp}"

DERIVED="${FCITX_DICTIONARY_DERIVED:-crates/fcitx-core/src/dictionary.txt}"
[ -f "$DERIVED" ] || { echo "check-dictionary: $DERIVED missing" >&2; exit 2; }
mkdir -p target/tmp
REBUILT=$(mktemp "$PWD/target/tmp/dictionary.rebuilt.XXXXXX")
trap 'rm -f "$REBUILT"' EXIT
FCITX_DICTIONARY_OUTPUT="$REBUILT" scripts/build-dictionary.sh >/dev/null || {
  echo "check-dictionary: derivation failed" >&2; exit 1; }

if cmp -s "$REBUILT" "$DERIVED"; then
  python3 scripts/build-extra-dictionaries.py --check
  echo "check-dictionary: derived dictionary is reproducible"
  sha256sum "$DERIVED" | awk '{print "derived sha256:", $1}'
  exit 0
else
  echo "check-dictionary: derived dictionary differs from vendored sources" >&2
  sha256sum "$REBUILT" | awk '{print "  re-derived:", $1}' >&2
  sha256sum "$DERIVED" | awk '{print "  on disk:    ", $1}' >&2
  exit 1
fi
