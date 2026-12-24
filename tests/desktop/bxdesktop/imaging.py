"""Screenshots and the comparisons tests make on them.

Needs Pillow and numpy (the existing probes in scripts/ need them too).
"""

from __future__ import annotations

import csv
import io
import shutil
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path

import numpy as np
from PIL import Image, ImageOps

Box = tuple[int, int, int, int]  # left, top, right, bottom; right and bottom are exclusive


@dataclass
class Screenshot:
    """A captured stage. `path` is where it was kept, if it was."""

    path: Path
    pixels: np.ndarray  # height x width x 3, uint8

    @classmethod
    def open(cls, path: Path) -> Screenshot:
        with Image.open(path) as image:
            return cls(path, np.asarray(image.convert("RGB")).copy())

    @property
    def size(self) -> tuple[int, int]:
        return self.pixels.shape[1], self.pixels.shape[0]

    def region(self, box: Box) -> np.ndarray:
        left, top, right, bottom = box
        return self.pixels[top:bottom, left:right]

    def distinct_colours(self, box: Box | None = None) -> int:
        """How many different colours a region holds. A black frame has one."""
        region = self.pixels if box is None else self.region(box)
        return len(np.unique(region.reshape(-1, 3), axis=0))

    def is_blank(self, box: Box | None = None, spread: int = 2) -> bool:
        """True when every channel of the region varies by at most `spread` levels."""
        region = self.pixels if box is None else self.region(box)
        return int((region.max(axis=(0, 1)) - region.min(axis=(0, 1))).max()) <= spread

    def mean_colour(self, box: Box | None = None) -> tuple[int, int, int]:
        region = self.pixels if box is None else self.region(box)
        r, g, b = region.reshape(-1, 3).mean(axis=0)
        return int(r), int(g), int(b)

    def changed_box(self, other: Screenshot, tolerance: int = 8) -> Box | None:
        """The smallest box (left, top, right, bottom) that holds every pixel that differs from `other` by more than `tolerance`
        in some channel, or None when nothing differs."""
        if self.pixels.shape != other.pixels.shape:
            raise ValueError(f"screenshots differ in size: {self.pixels.shape} against {other.pixels.shape}")
        changed = np.abs(self.pixels.astype(np.int16) - other.pixels.astype(np.int16)).max(axis=2) > tolerance
        rows, columns = np.flatnonzero(changed.any(axis=1)), np.flatnonzero(changed.any(axis=0))
        if rows.size == 0:
            return None
        return int(columns[0]), int(rows[0]), int(columns[-1]) + 1, int(rows[-1]) + 1

    def changed_fraction(self, other: Screenshot, box: Box | None = None, tolerance: int = 8) -> float:
        """The fraction of pixels of `box` whose largest channel difference exceeds `tolerance`."""
        a = self.pixels if box is None else self.region(box)
        b = other.pixels if box is None else other.region(box)
        if a.shape != b.shape:
            raise ValueError(f"screenshots differ in size: {a.shape} against {b.shape}")
        difference = np.abs(a.astype(np.int16) - b.astype(np.int16)).max(axis=2)
        return float((difference > tolerance).mean())

    def changed_box(
        self, other: Screenshot, region: Box | None = None, tolerance: int = 6, min_run: int = 40
    ) -> Box | None:
        """The bounding box of what differs from `other` in `region`, or None when nothing does.

        A row or a column counts only when at least `min_run` of its pixels differ, so a text cursor, a blinking dot or an
        anti-aliased speck is not taken for a card that came up. Coordinates are those of the whole screenshot.
        """
        if self.pixels.shape != other.pixels.shape:
            raise ValueError(f"screenshots differ in size: {self.pixels.shape} against {other.pixels.shape}")
        left, top, right, bottom = region or (0, 0, *self.size)
        a = self.pixels[top:bottom, left:right].astype(np.int16)
        b = other.pixels[top:bottom, left:right].astype(np.int16)
        differs = np.abs(a - b).max(axis=2) > tolerance
        rows = np.nonzero(differs.sum(axis=1) >= min_run)[0]
        columns = np.nonzero(differs.sum(axis=0) >= min_run)[0]
        if not len(rows) or not len(columns):
            return None
        return int(columns[0]) + left, int(rows[0]) + top, int(columns[-1]) + left + 1, int(rows[-1]) + top + 1

    def save_crop(self, box: Box, path: Path) -> Path:
        left, top, right, bottom = box
        Image.fromarray(self.pixels[top:bottom, left:right]).save(path)
        return path

    def find_colour(self, rgb: tuple[int, int, int], tolerance: int = 6, box: Box | None = None) -> Box | None:
        """The bounding box of pixels near `rgb`, or None."""
        region = self.pixels if box is None else self.region(box)
        close = (np.abs(region.astype(np.int16) - np.array(rgb, dtype=np.int16)).max(axis=2)) <= tolerance
        ys, xs = np.nonzero(close)
        if not len(xs):
            return None
        offset_x, offset_y = (box[0], box[1]) if box else (0, 0)
        return (
            int(xs.min()) + offset_x,
            int(ys.min()) + offset_y,
            int(xs.max()) + offset_x + 1,
            int(ys.max()) + offset_y + 1,
        )

    # -- reading text --------------------------------------------------------

    def content_box(self, box: Box | None = None, pad: int = 6) -> Box | None:
        """The part of `box` that is not the background (its most common colour), or None when it is all background.

        Tesseract loses small text on a large empty region, so a search reads this part first.
        """
        left, top, right, bottom = box or (0, 0, *self.size)
        region = self.pixels[top:bottom, left:right].astype(np.int16)
        packed = (region[..., 0] << 16) | (region[..., 1] << 8) | region[..., 2]
        values, counts = np.unique(packed, return_counts=True)
        background = region.reshape(-1, 3)[np.flatnonzero(packed.ravel() == values[counts.argmax()])[0]]
        ys, xs = np.nonzero(np.abs(region - background).max(axis=2) > 6)
        if not len(xs):
            return None
        return (
            max(left, left + int(xs.min()) - pad),
            max(top, top + int(ys.min()) - pad),
            min(right, left + int(xs.max()) + 1 + pad),
            min(bottom, top + int(ys.max()) + 1 + pad),
        )

    def words(
        self,
        box: Box | None = None,
        scale: int = 2,
        min_confidence: float = 40.0,
        invert: bool = False,
        psm: int = 11,
    ) -> list[Word]:
        """The words Tesseract reads in a region, with their boxes in screenshot coordinates.

        The region is enlarged first: Tesseract reads 11 px interface text poorly at 1x. It also reads a region well only when
        the region is about the text: crop to a card or a line of text, not to a screen that is mostly one flat colour.
        `invert` swaps light and dark, which Tesseract reads better for light text on a dark card. `psm` is Tesseract's page
        segmentation mode: 11 finds words scattered over the region, 7 reads the region as one line.
        """
        tesseract = shutil.which("tesseract")
        if tesseract is None:
            raise OcrUnavailable("tesseract is not installed")
        left, top, right, bottom = box or (0, 0, *self.size)
        crop = Image.fromarray(self.pixels[top:bottom, left:right])
        crop = crop.resize((crop.width * scale, crop.height * scale), Image.LANCZOS)
        if invert:
            crop = ImageOps.invert(crop)
        with tempfile.TemporaryDirectory(prefix="bxocr-") as directory:
            source = Path(directory) / "crop.png"
            crop.save(source)
            done = subprocess.run(
                [tesseract, str(source), "stdout", "--psm", str(psm), "tsv"],
                capture_output=True,
                text=True,
                check=False,
            )
        found = []
        for row in csv.DictReader(io.StringIO(done.stdout), delimiter="\t", quoting=csv.QUOTE_NONE):
            text = (row.get("text") or "").strip()
            if not text or float(row.get("conf") or -1) < min_confidence:
                continue
            x, y, w, h = (int(row[key]) // scale for key in ("left", "top", "width", "height"))
            found.append(Word(text, (left + x, top + y, left + x + w, top + y + h)))
        return found

    def text(self, box: Box | None = None, scale: int = 2) -> str:
        return " ".join(word.text for word in self.words(box, scale))

    def find_text(self, phrase: str, box: Box | None = None, scale: int = 2) -> Box | None:
        """The box of the first run of words that spells `phrase` (case-insensitive), or None.

        The part of the region that is not background is read first, then the region as it is, then each with light and dark
        swapped: Tesseract finds small light text on a dark card only when it is not lost in a large empty area.
        """
        wanted = [t.strip(".,:;") for t in phrase.lower().split()]
        tight = self.content_box(box)
        regions = [tight, box] if tight is not None and tight != box else [box]
        for region, invert in [(r, i) for r in regions for i in (False, True)]:
            found = self.words(region, scale, invert=invert)
            for start in range(len(found)):
                if [w.text.lower().strip(".,:;") for w in found[start : start + len(wanted)]] == wanted:
                    run = found[start : start + len(wanted)]
                    return (
                        min(w.box[0] for w in run),
                        min(w.box[1] for w in run),
                        max(w.box[2] for w in run),
                        max(w.box[3] for w in run),
                    )
        return None


class OcrUnavailable(RuntimeError):
    pass


def ocr_available() -> bool:
    return shutil.which("tesseract") is not None


@dataclass(frozen=True)
class Word:
    text: str
    box: Box

    @property
    def centre(self) -> tuple[int, int]:
        return (self.box[0] + self.box[2]) // 2, (self.box[1] + self.box[3]) // 2


def centre(box: Box) -> tuple[int, int]:
    return (box[0] + box[2]) // 2, (box[1] + box[3]) // 2
