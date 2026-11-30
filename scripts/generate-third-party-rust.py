#!/usr/bin/env python3
"""Record license declarations for Linux-resolved registry crates."""

import argparse
import json
import subprocess
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "docs/THIRD-PARTY-RUST.md"
TARGET = "x86_64-unknown-linux-gnu"


def render() -> str:
    raw = subprocess.check_output(
        [
            "cargo",
            "metadata",
            "--locked",
            "--offline",
            "--format-version",
            "1",
            "--filter-platform",
            TARGET,
        ],
        cwd=ROOT,
    )
    metadata = json.loads(raw)
    resolved = {node["id"] for node in metadata["resolve"]["nodes"]}
    unsupported_sources = sorted(
        f"{package['name']} {package['version']}: {package['source']}"
        for package in metadata["packages"]
        if package["id"] in resolved
        and package.get("source")
        and not package["source"].startswith("registry+")
    )
    if unsupported_sources:
        raise SystemExit("unlisted non-registry dependencies: " + ", ".join(unsupported_sources))
    packages = sorted(
        (
            package
            for package in metadata["packages"]
            if package["id"] in resolved
            and (package.get("source") or "").startswith("registry+")
        ),
        key=lambda package: (package["name"].lower(), package["version"]),
    )
    lines = [
        "# Third-party Rust crates for Linux",
        "",
        f"Generated from the locked {TARGET} Cargo dependency graph with",
        "`python3 scripts/generate-third-party-rust.py`. The table records",
        "the license expression declared by each package, not a legal",
        "determination. It covers the whole workspace build graph; an",
        "individual binary may link only a subset. System shared libraries",
        "are installed separately by the distribution and are not bundled",
        "with the local `.deb`.",
        "",
        f"Resolved third-party registry packages: **{len(packages)}**.",
        "",
        "| Crate | Version | Declared license | Upstream |",
        "|---|---|---|---|",
    ]
    for package in packages:
        license_expression = package.get("license")
        if not license_expression:
            raise SystemExit(
                f"missing license declaration: {package['name']} {package['version']}"
            )
        upstream = package.get("repository") or package.get("homepage")
        if not upstream:
            raise SystemExit(f"missing upstream URL: {package['name']} {package['version']}")
        lines.append(
            f"| `{package['name']}` | `{package['version']}` | "
            f"`{license_expression}` | [source]({upstream}) |"
        )
    return "\n".join(lines) + "\n"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the manifest is stale")
    args = parser.parse_args()
    expected = render()
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding="utf-8") != expected:
            raise SystemExit(f"stale third-party manifest: {OUTPUT}")
        print(f"third-party manifest current: {OUTPUT}")
    else:
        OUTPUT.write_text(expected, encoding="utf-8")
        print(f"wrote third-party manifest: {OUTPUT}")


if __name__ == "__main__":
    main()
