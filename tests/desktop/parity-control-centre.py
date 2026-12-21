#!/usr/bin/env python3
"""Side-by-side parity pairs for the control centre: the Quickshell reference capture and the plugin's render.

    parity-control-centre.py REFERENCE_DIR SHOTS_DIR OUT_DIR

`REFERENCE_DIR` holds `gpu/` and `flat/` captures of the QML shell at 1920 x 1080 and scale 1 (the card is cropped out at the place
the QML puts it: right edge 49 px from the output's right edge, top at y 40). `SHOTS_DIR` holds the PNGs the plugin's render test
writes (`BINGUX_CC_SHOTS=... cargo test -p bingux-shell-control-centre --test render`), named `<case>-<look>-<scale>x.png`. For each
case and look the script writes a pair (reference left, plugin right, a 16 px gap) and an `INDEX.md` that lists them with the mean
absolute difference over the card's size, so a layout that drifted shows as a number as well as to the eye.
"""

from __future__ import annotations

import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

CARD = (1455, 36, 1879)  # left, top, right (the card is 416 wide with the 1 px outline outside it)

# (case, reference name, the plugin's case name)
CASES = [
    ("overview", "07-control-centre", "overview"),
    ("network", "22-control-centre-page-network", "network"),
    ("bluetooth", "22-control-centre-page-bluetooth", "bluetooth"),
    ("sound-output", "22-control-centre-page-audio", "sound"),
    ("sound-input", "22-control-centre-page-audioinput", "sound-input"),
    ("display", "22-control-centre-page-display", "display"),
    ("vpn", "22-control-centre-page-vpn", "vpn"),
    ("power-mode", "22-control-centre-page-power", "power-mode"),
    ("customise", "22-control-centre-page-customise", "customise"),
    ("power-options", "17-session-power-options", "power-options"),
]


def crop_reference(path: Path, height: int) -> Image.Image:
    image = Image.open(path).convert("RGB")
    return image.crop((CARD[0], CARD[1], CARD[2], CARD[1] + height))


def main() -> int:
    reference, shots, out = (Path(argument) for argument in sys.argv[1:4])
    out.mkdir(parents=True, exist_ok=True)
    lines = [
        "# Control centre parity",
        "",
        "Reference (Quickshell) on the left, the plugin on the right. `diff` is the mean absolute difference in levels over the",
        "overlap; the two are over different backdrops in the glass look, so read it as a layout measure, and look at the pair.",
        "",
        "| case | look | reference size | plugin size | diff | pair |",
        "| --- | --- | --- | --- | --- | --- |",
    ]
    for look, folder in (("glass", "gpu"), ("flat", "flat")):
        for case, ref_name, shot_name in CASES:
            ours_path = shots / f"{shot_name}-{look}-1x.png"
            ref_path = reference / folder / f"{ref_name}.png"
            if not ours_path.exists() or not ref_path.exists():
                lines.append(f"| {case} | {look} | {'-' if not ref_path.exists() else 'ok'} | {'-' if not ours_path.exists() else 'ok'} | | missing |")
                continue
            ours = Image.open(ours_path).convert("RGB")
            theirs = crop_reference(ref_path, ours.height + 40)
            # The reference card ends where its fill ends: find the last row that differs from the wallpaper row above the dock.
            height = min(theirs.height, ours.height)
            a = np.asarray(theirs.crop((0, 0, ours.width, height))).astype(np.int16)
            b = np.asarray(ours.crop((0, 0, ours.width, height))).astype(np.int16)
            width = min(a.shape[1], b.shape[1])
            diff = float(np.abs(a[:, :width] - b[:, :width]).mean())
            pair = Image.new("RGB", (theirs.width + 16 + ours.width, max(theirs.height, ours.height) + 18), (20, 20, 20))
            pair.paste(theirs, (0, 18))
            pair.paste(ours, (theirs.width + 16, 18))
            draw = ImageDraw.Draw(pair)
            draw.text((4, 3), f"{case} {look}: QML", fill=(255, 255, 255))
            draw.text((theirs.width + 20, 3), "plugin", fill=(255, 255, 255))
            name = f"{case}-{look}.png"
            pair.save(out / name)
            lines.append(
                f"| {case} | {look} | {theirs.width}x{theirs.height} | {ours.width}x{ours.height} | {diff:.1f} | [{name}]({name}) |"
            )
    (out / "INDEX.md").write_text("\n".join(lines) + "\n")
    print(f"wrote {out / 'INDEX.md'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
