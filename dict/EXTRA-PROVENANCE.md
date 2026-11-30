# Additional input-source data

`aosp-pinyin-raw.txt.bz2` is the compressed, unchanged UTF-16
`jni/data/rawdict_utf16_65105_freq.txt` from Android Open Source Project
PinyinIME commit `49aebad1c1cfbbcaa9288ffed5161e79e57c3679`:

https://android.googlesource.com/platform/packages/inputmethods/PinyinIME/+/49aebad1c1cfbbcaa9288ffed5161e79e57c3679/jni/data/rawdict_utf16_65105_freq.txt

The original uncompressed SHA-256 is
`408700f28a56091fa07f3b849a0f134fbfc71e6b2ae9b3f52973a5b076f599ff`.
The AOSP PinyinIME notice and Apache-2.0 terms are preserved in
`AOSP-PinyinIME-NOTICE`. `dictionary-aosp.txt` removes syllable spaces,
keeps the highest source frequency for duplicate code/text pairs, scales
that frequency by 1000, and sorts by code and rank. This engine is an
independent Rust implementation over AOSP data; it is not Google's
proprietary desktop input method.

`wubi-large-raw.txt.bz2` is the compressed, unchanged `tables/wubi-large.txt`
from Debian's `fcitx5-table-extra` source package version `5.1.7-1`:

https://sources.debian.org/src/fcitx5-table-extra/5.1.7-1/tables/wubi-large.txt/

The original uncompressed SHA-256 is
`4e21463af024c32147f71b4d63e66551842138845cac62a87af27762ef6732a7`.
The upstream README states that table data are public domain; Debian's
copyright file applies a GPL-3.0-or-later wildcard with specific
exceptions for other tables. We conservatively distribute this Wubi
source and its derived table as GPL-3.0-or-later, following that record.
`dictionary-wubi.txt` retains the source code/text rows and their order
within each code. It is loaded as a separate runtime data file and is
not embedded in the distributed LGPL-2.1-or-later daemon. The `include_str!`
reference in `engine.rs` is confined to a unit test and embeds the fixture
only in that test binary. No Fcitx5 runtime code is included or called.

Run `python3 scripts/build-extra-dictionaries.py --check` to reproduce
and verify both derived files from the vendored inputs. SHA-256 digests
for all source and derived files are in `checksums.txt`.
