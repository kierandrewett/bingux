"""A grim loop inside the session that stamps every capture with the time it started and the time it ended.

`Session.capture()` comes back 0.1 to 0.5 s after the frame it holds on a busy machine (and latest for the first capture of a frame
that changed), so a time taken between two of its returns is wrong by that much in either direction. A `Watch` captures a small
region back to back from inside the session, so a capture is the wait for the compositor's frame and little else, and what it has
was on screen at some moment between its two stamps. A test of how long something is on show, or how soon it comes up, reasons
with the bounds the stamps give (`docs/desktop-testing.md`).
"""

from __future__ import annotations

import shutil
from typing import NamedTuple

import numpy as np
from PIL import Image

from .session import Session


class WatchFrame(NamedTuple):
    """One capture of a [`Watch`]: when it started and ended (seconds since the epoch) and what it has."""

    started: float
    ended: float
    pixels: np.ndarray


class Watch:
    """A grim loop inside the session that captures one region of the output again and again, back to back, and stamps each
    capture with the time it started and the time it ended. A capture is written raw (PPM) and is of a region the size of the card,
    so it is the wait for the compositor's frame and little else; what it has was in the compositor's frame at some moment between
    the two stamps."""

    def __init__(self, session: Session, region: tuple[int, int, int, int]) -> None:
        self.region = region
        x, y, width, height = region
        self.directory = session.root / "tmp" / "watch"
        shutil.rmtree(self.directory, ignore_errors=True)
        self.directory.mkdir(parents=True)
        script = (
            "i=0; while [ ! -e /tmp/watch/stop ]; do i=$((i+1)); s=$(date +%s%N); "
            f"grim -t ppm -g '{x},{y} {width}x{height}' /tmp/watch/$i.ppm; "
            "e=$(date +%s%N); echo $i $s $e >> /tmp/watch/times; done"
        )
        self.loop = session.spawn(["sh", "-c", script], name="watch")
        self.frames: list[WatchFrame] = []
        self._lines = 0

    def read(self) -> list[WatchFrame]:
        """The captures made so far."""
        try:
            lines = (self.directory / "times").read_text().splitlines()
        except FileNotFoundError:
            return self.frames
        for line in lines[self._lines :]:
            fields = line.split()
            if len(fields) != 3:
                break  # a line still being written
            self._lines += 1
            index, started, ended = fields
            picture = self.directory / f"{index}.ppm"
            if not picture.exists():
                continue  # a capture grim did not make
            with Image.open(picture) as image:
                pixels = np.asarray(image.convert("RGB")).copy()
            picture.unlink()
            self.frames.append(WatchFrame(int(started) / 1e9, int(ended) / 1e9, pixels))
        return self.frames

    def stop(self) -> list[WatchFrame]:
        """Ends the loop after its capture in progress and returns every capture."""
        (self.directory / "stop").touch()
        self.loop.process.wait(timeout=60)
        return self.read()
