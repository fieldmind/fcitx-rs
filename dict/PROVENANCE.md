# Pinyin dictionary provenance

The vendored `pinyin_table.txt.bz2` and `phrase.txt.bz2` are byte-for-byte
copies of the files in Debian's `ibus-table` package version `1.17.19-1`
(`data/pinyin_table.txt.bz2` and `data/phrase.txt.bz2`). The package's
`debian/copyright` lists its files under LGPL-2.1-or-later and credits
Yu Yuwei and Mike FABIAN. The root [LICENSE](../LICENSE) contains the
LGPL-2.1-or-later terms. These files are dictionary data only; fcitx-rs
does not use the IBus daemon or its engine runtime.

The unpacked text files and the derived
`crates/fcitx-core/src/dictionary.txt` have their SHA-256 digests in
[`checksums.txt`](checksums.txt). `scripts/build-dictionary.sh` documents
the deterministic conversion. `scripts/check-dictionary.sh` independently
rebuilds the derived file and fails if it differs from the committed copy.
