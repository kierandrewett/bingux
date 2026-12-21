#!/usr/bin/env python3
"""Side-by-side parity pairs for the control centre: the Quickshell reference session and the plugin's session, same crop.

    parity-control-centre.py REFERENCE_DIR SESSION_DIR OUT_DIR

`REFERENCE_DIR` holds `gpu/` and `flat/` captures of the QML shell at 1920 x 1080 and scale 1 (`~/.cache/bingux-shell-port/reference`).
`SESSION_DIR` holds `glass/` and `flat/` full-output captures of the plugin in a headless Gnoblin session at the same size, with the
card placed as the QML puts it (right edge at x 1871, top at y 40): the files `test_full_session_captures_for_the_parity_pairs` in
`session/test_control_centre.py` writes when `BINGUX_PARITY_DIR` is set (glass on `--renderer gles`, flat on `--renderer software`).
Both are cropped to the same box around the card. For each case and look the script writes a pair (reference left, plugin right, a
16 px gap) and an `INDEX.md` with each card's height and, for the flat look, the mean absolute difference in levels over the rows
inside both cards (the glass look shows the wallpaper through the card, which the plugin session has not, so it has no number).
The numbers rise with every row that differs in data, so look at the pair; `DIFFERENCES` in `session/test_control_centre.py` says
what is not a bug. The reference machine drew Noto Sans, whose lines are taller than the shell's own face; set
`BINGUX_PARITY_FONT="Noto Sans"` when taking the plugin's captures to compare card heights line for line.
"""

from __future__ import annotations

import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

CROP = (1447, 28, 1887, 700)  # left, top, right, bottom: the card (x 1455..1871, from y 40) and a margin
CARD = (1455, 40, 1871)  # left, top and right of the card in the output
FLAT_FILL = (44, 44, 44)  # the flat card's fill, #2c2c2c


def card_bottom(image: Image.Image) -> int:
    """The last row of a flat card, found down its left padding (12 px in: clear of the 20 px corner, nothing but the fill drawn)."""
    pixels = image.load()
    y = CARD[1] + 20
    while y + 1 < image.height and pixels[CARD[0] + 12, y + 1][:3] == FLAT_FILL:
        y += 1
    return y


def inside_difference(theirs: Image.Image, ours: Image.Image) -> tuple[int, int, float]:
    """The two cards' heights and the mean absolute difference over the rows inside both, 8 px in from the edges."""
    heights = (card_bottom(theirs) - CARD[1] + 1, card_bottom(ours) - CARD[1] + 1)
    box = (CARD[0] + 8, CARD[1] + 8, CARD[2] - 8, CARD[1] + min(heights) - 8)
    a = np.asarray(theirs.crop(box)).astype(np.int16)
    b = np.asarray(ours.crop(box)).astype(np.int16)
    return heights[0], heights[1], float(np.abs(a - b).mean())


# (case, reference name, the plugin session's file name)
CASES = [
    ("overview", "07-control-centre", "overview"),
    ("network", "22-control-centre-page-network", "network"),
    ("bluetooth", "22-control-centre-page-bluetooth", "bluetooth"),
    ("sound-output", "22-control-centre-page-audio", "sound-output"),
    ("sound-input", "22-control-centre-page-audioinput", "sound-input"),
    ("display", "22-control-centre-page-display", "display"),
    ("vpn", "22-control-centre-page-vpn", "vpn"),
    ("power-mode", "22-control-centre-page-power", "power-mode"),
    ("customise", "22-control-centre-page-customise", "customise"),
    ("power-options", "17-session-power-options", "power-options"),
]


def main() -> int:
    reference, session, out = (Path(argument) for argument in sys.argv[1:4])
    out.mkdir(parents=True, exist_ok=True)
    lines = [
        "# Control centre parity",
        "",
        "Reference (Quickshell) on the left, the plugin in a Gnoblin session on the right, the same crop of a 1920 x 1080 output.",
        "Heights are the cards' in px. `diff` is the mean absolute difference in levels over the rows inside both flat cards, 8 px in",
        "from the edges; the glass look shows the wallpaper through the card and has none. Rows that differ in data (the reference",
        "session had a network, a Bluetooth adapter with devices and a sound output) count in it, so look at the pair.",
        "",
        "| case | look | height (QML / plugin) | diff | pair |",
        "| --- | --- | --- | --- | --- |",
    ]
    for look, folder in (("glass", "gpu"), ("flat", "flat")):
        for case, ref_name, shot_name in CASES:
            ours_path = session / look / f"{shot_name}.png"
            ref_path = reference / folder / f"{ref_name}.png"
            if not ours_path.exists() or not ref_path.exists():
                lines.append(
                    f"| {case} | {look} | | | missing ({'reference' if not ref_path.exists() else 'plugin'}) |"
                )
                continue
            whole_theirs = Image.open(ref_path).convert("RGB")
            whole_ours = Image.open(ours_path).convert("RGB")
            if look == "flat":
                height_theirs, height_ours, difference = inside_difference(whole_theirs, whole_ours)
                heights, diff = f"{height_theirs} / {height_ours}", f"{difference:.1f}"
            else:
                heights, diff = "", ""
            theirs = whole_theirs.crop(CROP)
            ours = whole_ours.crop(CROP)
            pair = Image.new("RGB", (theirs.width + 16 + ours.width, theirs.height + 18), (20, 20, 20))
            pair.paste(theirs, (0, 18))
            pair.paste(ours, (theirs.width + 16, 18))
            draw = ImageDraw.Draw(pair)
            draw.text((4, 3), f"{case} {look}: QML", fill=(255, 255, 255))
            draw.text((theirs.width + 20, 3), "plugin", fill=(255, 255, 255))
            name = f"{case}-{look}.png"
            pair.save(out / name)
            lines.append(f"| {case} | {look} | {heights} | {diff} | [{name}]({name}) |")
    (out / "INDEX.md").write_text("\n".join(lines) + "\n")
    print(f"wrote {out / 'INDEX.md'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
