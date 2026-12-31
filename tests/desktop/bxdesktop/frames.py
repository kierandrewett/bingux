"""Every frame the compositor presents while something happens, with a bracket of when each was on the screen.

A `grim` screenshot takes half a second or more on a loaded machine, so it can miss a motion of a few hundred milliseconds
altogether, and says nothing exact about when in it the screen was read. `tests/lib/frame-recorder.c` is a client in the session that
asks the compositor for the output's latest frame again and again (ext-image-copy-capture-v1) and keeps each frame that differs from the
one before. A frame the compositor presented is kept whatever else the machine is doing; a frame the recorder is too slow to ask for is
missing, but is never wrong about when it was.

When a frame was on the screen is a bracket (`Frame.begin`, `Frame.end`, on the clock of `time.monotonic()`): after the request before
the one that returned it was sent, and before the recorder saw it. Gnoblin's `presentation_time` is not usable as a time (it is a loop
iteration counter sent as milliseconds, docs/desktop-testing.md, "Gnoblin gaps found"), so it only tells the frames apart.
"""

from __future__ import annotations

import subprocess
from dataclasses import dataclass
from pathlib import Path

import numpy as np

from . import procguard
from .imaging import Screenshot

REPO = Path(__file__).resolve().parents[3]
PROTOCOLS = ("ext-foreign-toplevel-list-v1", "ext-image-capture-source-v1", "ext-image-copy-capture-v1")
ARGB8888, XRGB8888 = 0, 1


def build_frame_recorder(directory: Path) -> Path:
    """Compile `tests/lib/frame-recorder.c` into `directory` and return the program."""
    directory.mkdir(parents=True, exist_ok=True)
    sources = [str(REPO / "tests" / "lib" / "frame-recorder.c")]
    for name in PROTOCOLS:
        protocol = REPO / "tests" / "protocols" / f"{name}.xml"
        header = directory / f"{name}-client-protocol.h"
        code = directory / f"{name}-protocol.c"
        for kind, output in (("client-header", header), ("private-code", code)):
            subprocess.run(["wayland-scanner", kind, str(protocol), str(output)], check=True, capture_output=True)
        sources.append(str(code))
    program = directory / "frame-recorder"
    flags = subprocess.run(
        ["pkg-config", "--cflags", "--libs", "wayland-client"], check=True, capture_output=True, text=True
    ).stdout.split()
    subprocess.run(
        ["cc", "-std=gnu11", "-O2", "-Wall", "-Wextra", "-Werror", "-I", str(directory), *sources, "-o", str(program), *flags],
        check=True,
    )  # fmt: skip
    return program


@dataclass
class Frame:
    """One presented frame: what the output showed, and the bracket (`time.monotonic()` clock) it was presented in."""

    id: int
    begin: float
    end: float
    shot: Screenshot


class Frames:
    """The frames of one recording, in the order they were presented."""

    def __init__(self, items: list[Frame]) -> None:
        self.items = items

    def __iter__(self):
        return iter(self.items)

    def __len__(self) -> int:
        return len(self.items)

    def __getitem__(self, index: int) -> Frame:
        return self.items[index]


class FrameRecorder:
    """A recorder started in the session: `start()`, make something happen, `stop()` returns the frames presented in between.

    `limit` is a ceiling: the recorder keeps its frames in 2 GiB at most, so on a large output (2x of a 1440p screen) it keeps fewer
    (`tests/lib/frame-recorder.c`). A recording that reaches the ceiling stops asking for frames, the same as one that reaches `limit`."""

    def __init__(self, session, limit: int = 240) -> None:
        self.session = session
        self.limit = limit
        self._process: subprocess.Popen | None = None
        self._program: Path | None = None

    def _start(self) -> subprocess.Popen:
        if self._program is None:
            self._program = build_frame_recorder(self.session.root / "tmp")
        process = procguard.popen(
            self.session._nsenter([f"/tmp/{self._program.name}", str(self.limit)]),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=(self.session.artefacts / "frame-recorder.log").open("ab"),
            env=self.session.client_env(),
            own_group=False,
        )
        return process

    def _send(self, command: str) -> None:
        if self._process is None or self._process.poll() is not None:
            self._process = self._start()
        assert self._process.stdin
        self._process.stdin.write((command + "\n").encode())
        self._process.stdin.flush()

    def _line(self) -> str:
        assert self._process and self._process.stdout
        line = self._process.stdout.readline().decode().strip()
        if not line:
            raise RuntimeError("the frame recorder ended: see frame-recorder.log in the artefacts")
        return line

    def start(self) -> None:
        self._send("start")
        answer = self._line()
        if answer != "ok":
            raise RuntimeError(f"the frame recorder answered {answer!r} to 'start'")

    def stop(self) -> Frames:
        self._send("stop")
        rows: list[tuple[int, int, int, int]] = []  # index, id, from_ns, to_ns
        while True:
            parts = self._line().split()
            if parts[0] == "frame":
                rows.append((int(parts[1]), int(parts[2]), int(parts[3]), int(parts[4])))
            elif parts[0] == "done":
                width, height, stride, pixel_format, count = (int(part) for part in parts[1:])
                break
            else:
                raise RuntimeError(f"the frame recorder said {' '.join(parts)!r}")
        if pixel_format not in (ARGB8888, XRGB8888):
            raise RuntimeError(f"the frame recorder's pixel format {pixel_format} is not 32-bit RGB")
        assert count == len(rows)
        if not rows:
            return Frames([])
        assert self._process and self._process.stdout
        size = height * stride
        frames = []
        for index, frame_id, begin, end in rows:
            data = self._process.stdout.read(size)
            if len(data) != size:
                raise RuntimeError(f"the frame recorder sent {len(data)} bytes of frame {index}, not {size}")
            bgra = np.frombuffer(data, dtype=np.uint8).reshape(height, stride // 4, 4)[:, :width]
            frames.append(
                Frame(
                    frame_id,
                    begin / 1e9,
                    end / 1e9,
                    Screenshot(Path("frame-recorder"), np.ascontiguousarray(bgra[..., 2::-1])),
                )
            )
        return Frames(frames)

    def close(self) -> None:
        process, self._process = self._process, None
        if process is None:
            return
        try:
            assert process.stdin
            process.stdin.close()
            process.wait(3)
        except (OSError, subprocess.TimeoutExpired):
            process.kill()
