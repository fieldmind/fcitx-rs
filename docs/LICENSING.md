# Licensing review for the unreleased source

fcitx-rs code uses LGPL-2.1-or-later; the repository root contains the
LGPL 2.1 text. The bundled Pinyin source and derived dictionary are
redistributed under LGPL-2.1-or-later. Their original package version,
copyright attribution, hashes, and reproducible conversion are in
[dict/PROVENANCE.md](../dict/PROVENANCE.md).

On 2026-11-28, the locked `x86_64-unknown-linux-gnu` workspace graph
selected 248 third-party Rust packages, recorded in the generated
[third-party crate inventory](THIRD-PARTY-RUST.md). Each selected
package declared a license and upstream URL in Cargo metadata. None
was GPL-only; the
`self_cell` manifest offers Apache-2.0 **or** GPL-2.0-only, and the
Apache option applies. Most selected packages offer MIT and/or
Apache-2.0. This check covers this target and lockfile, not every
platform package in the lockfile or system GTK, Qt, Cairo, and Wayland
libraries.

The source installer builds those dependencies locally; it does not
vendor their source in this repository. CI checks the inventory against
the lockfile. The inventory records package declarations, not a legal
review of the final binary or linked system libraries. Complete that
review before a public binary release, and regenerate the inventory
when the lockfile or target changes.

Additional source data is documented in
[dict/EXTRA-PROVENANCE.md](../dict/EXTRA-PROVENANCE.md). The AOSP PinyinIME
dictionary and notice are Apache-2.0, with the notice included in
`dict/AOSP-PinyinIME-NOTICE`. The Wubi source is from Debian's
`fcitx5-table-extra`; its upstream README states that table data are
public domain, while Debian's copyright record applies GPL-3.0-or-later
to files without a specific exception. The Wubi source and its derived
runtime file are conservatively distributed under GPL-3.0-or-later and
loaded separately from the distributed LGPL daemon. Unit tests embed the
table as a fixture; those test binaries are not distributed. Neither
external input-method runtime is used by fcitx-rs.
