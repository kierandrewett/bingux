#!/usr/bin/env python3
"""Side-by-side parity pairs for the control centre: the Quickshell reference session and the plugin's session, same crop.

    parity-control-centre.py REFERENCE_DIR SESSION_DIR OUT_DIR

`REFERENCE_DIR` holds `gpu/` and `flat/` captures of the QML shell at 1920 x 1080 and scale 1 (`~/.cache/bingux-shell-port/reference`).
`SESSION_DIR` holds `glass/` and `flat/` full-output captures of the plugin in a headless Gnoblin session at the same size, with the
card placed as the QML puts it (right edge at x 1871, top at y 40): the files `test_full_session_captures_for_the_parity_pairs` in
`session/test_control_centre.py` writes when `BINGUX_PARITY_DIR` is set (glass on `--renderer gles`, flat on `--renderer software`).
Both are cropped to the same box around the card. For each case and look the script writes a pair (reference left, plugin right, a
16 px gap) and an `INDEX.md` with the mean absolute difference over the crop, so a layout that drifted shows as a number as well as
to the eye. The plugin session has no wallpaper behind the card, so the glass pairs differ in the backdrop as well.
"""

from __future__ import annotations

import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

CROP = (1447, 28, 1887, 700)  # left, top, right, bottom: the card (x 1455..1871, from y 40) and a margin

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
        "`diff` is the mean absolute difference in levels over the crop. The reference has a wallpaper behind the card and the plugin",
        "session does not, so read it as a layout measure and look at the pair.",
        "",
        "| case | look | diff | pair |",
        "| --- | --- | --- | --- |",
    ]
    for look, folder in (("glass", "gpu"), ("flat", "flat")):
        for case, ref_name, shot_name in CASES:
            ours_path = session / look / f"{shot_name}.png"
            ref_path = reference / folder / f"{ref_name}.png"
            if not ours_path.exists() or not ref_path.exists():
                lines.append(f"| {case} | {look} | | missing ({'reference' if not ref_path.exists() else 'plugin'}) |")
                continue
            theirs = Image.open(ref_path).convert("RGB").crop(CROP)
            ours = Image.open(ours_path).convert("RGB").crop(CROP)
            a = np.asarray(theirs).astype(np.int16)
            b = np.asarray(ours).astype(np.int16)
            diff = float(np.abs(a - b).mean())
            pair = Image.new("RGB", (theirs.width + 16 + ours.width, theirs.height + 18), (20, 20, 20))
            pair.paste(theirs, (0, 18))
            pair.paste(ours, (theirs.width + 16, 18))
            draw = ImageDraw.Draw(pair)
            draw.text((4, 3), f"{case} {look}: QML", fill=(255, 255, 255))
            draw.text((theirs.width + 20, 3), "plugin", fill=(255, 255, 255))
            name = f"{case}-{look}.png"
            pair.save(out / name)
            lines.append(f"| {case} | {look} | {diff:.1f} | [{name}]({name}) |")
    (out / "INDEX.md").write_text("\n".join(lines) + "\n")
    print(f"wrote {out / 'INDEX.md'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
