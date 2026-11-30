#!/usr/bin/python3
"""Check the native popup's live light-to-dark layout change on screenshots."""

import sys

from PIL import Image


def colored_region(image: Image.Image, color: tuple[int, int, int]) -> tuple[int, tuple[int, int, int, int]]:
    pixels = image.load()
    count = 0
    left, top = image.width, image.height
    right = bottom = -1
    for y in range(image.height):
        for x in range(image.width):
            sample = pixels[x, y]
            if sample == color:
                count += 1
                left, top = min(left, x), min(top, y)
                right, bottom = max(right, x), max(bottom, y)
    return count, (left, top, right, bottom)


def main() -> None:
    if len(sys.argv) != 3:
        raise SystemExit("usage: check-panel-appearance-screenshots.py BEFORE.png AFTER.png")
    before = Image.open(sys.argv[1]).convert("RGB")
    after = Image.open(sys.argv[2]).convert("RGB")
    if before.size != after.size:
        raise AssertionError("output size changed during appearance reload")
    light_count, light = colored_region(before, (249, 249, 251))
    dark_count, dark = colored_region(after, (38, 40, 48))
    selected_count, _ = colored_region(after, (97, 140, 225))
    if light_count < 5000 or dark_count < 5000 or selected_count < 100:
        raise AssertionError(
            f"panel theme or highlighted candidate missing: light={light_count}, "
            f"dark={dark_count}, selected={selected_count}"
        )
    if not (dark[2] - dark[0] < light[2] - light[0] and
            dark[3] - dark[1] > light[3] - light[1] + 50):
        raise AssertionError(f"vertical panel did not replace horizontal panel: {light} -> {dark}")
    if dark[3] >= after.height - 2:
        raise AssertionError(f"vertical candidate panel is clipped by output edge: {dark}")
    print(f"native popup changed light/horizontal {light} to dark/vertical {dark}; bottom margin={after.height - 1 - dark[3]} px")


if __name__ == "__main__":
    main()
