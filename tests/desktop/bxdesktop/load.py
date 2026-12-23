"""A cold, busy machine for a test: what a session is about to read is out of the page cache, and the disk and the CPUs are busy.

A desktop that has just booted, or is building something, reads its libraries and fonts from a disk that other processes are
reading and writing, with every CPU in use. The plugin thread of the compositor serves every plugin of the shell, so a wait for the
disk there is a stall of the whole shell. A test that needs this machine wraps its session in [`ColdBusyMachine`]:

    with ColdBusyMachine(scratch, cold=[plugin_library, "/usr/share/fonts"]):
        session = start()
        ...

On entry it drops the clean pages of each file under `cold` from the page cache, then starts the load: busy loops, readers that
bypass the cache (so every read is a disk read) and writers that bypass it. On exit it stops them and removes what they wrote.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import time
from collections.abc import Iterable
from pathlib import Path

READ_FILE_MB = 512
WRITE_FILE_MB = 256


def drop_from_cache(paths: Iterable[str | os.PathLike[str]]) -> int:
    """Drops the clean cached pages of each file in `paths` (a directory is walked) and returns how many files it touched.

    A page that a process has mapped stays: a file nothing has open (a library of a session that has not started) goes cold."""
    touched = 0
    for path in map(Path, paths):
        files = [path] if path.is_file() else sorted(p for p in path.rglob("*") if p.is_file()) if path.is_dir() else []
        for file in files:
            try:
                fd = os.open(file, os.O_RDONLY)
            except OSError:
                continue
            try:
                os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
                touched += 1
            except OSError:
                pass
            finally:
                os.close(fd)
    return touched


def fontconfig_files() -> list[Path]:
    """What a session reads to find the interface font: fontconfig's tools, libraries, caches and configuration, and the fonts."""
    paths = [Path(p) for p in ("/usr/share/fonts", "/usr/local/share/fonts", "/var/cache/fontconfig", "/etc/fonts")]
    paths.append(Path.home() / ".cache" / "fontconfig")
    for tool in ("fc-list", "fc-match"):
        found = shutil.which(tool)
        if found:
            paths.append(Path(found).resolve())
    for libdir in ("/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu"):
        base = Path(libdir)
        if base.is_dir():
            paths += [p for pattern in ("libfontconfig*", "libfreetype*", "libexpat*") for p in base.glob(pattern)]
    return paths


class ColdBusyMachine:
    """See the module's documentation. `scratch` is a directory this owns for the length of the context."""

    def __init__(
        self,
        scratch: Path,
        cold: Iterable[str | os.PathLike[str]] = (),
        burners: int | None = None,
        readers: int = 3,
        writers: int = 2,
    ) -> None:
        self.scratch = Path(scratch)
        self.cold = list(cold)
        self.burners = burners if burners is not None else max(2, min(4, (os.cpu_count() or 4) // 2))
        self.readers = readers
        self.writers = writers
        self._processes: list[subprocess.Popen] = []

    def __enter__(self) -> ColdBusyMachine:
        self.scratch.mkdir(parents=True, exist_ok=True)
        data = self.scratch / "read.bin"
        subprocess.run(
            ["dd", "if=/dev/zero", f"of={data}", "bs=1M", f"count={READ_FILE_MB}", "oflag=direct"],
            check=True,
            capture_output=True,
        )
        drop_from_cache(self.cold)
        for _ in range(self.burners):
            self._start("while :; do :; done")
        for _ in range(self.readers):
            self._start(f"while :; do dd if={data} of=/dev/null bs=1M iflag=direct 2>/dev/null; done")
        for index in range(self.writers):
            target = self.scratch / f"write{index}.bin"
            self._start(
                f"while :; do dd if=/dev/zero of={target} bs=1M count={WRITE_FILE_MB} oflag=direct 2>/dev/null; done"
            )
        # The load is at full strength before the test starts what it measures.
        time.sleep(1.5)
        return self

    def _start(self, script: str) -> None:
        self._processes.append(
            subprocess.Popen(
                ["sh", "-c", script], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True
            )
        )

    def __exit__(self, *_exc) -> None:
        for process in self._processes:
            try:
                os.killpg(process.pid, 15)
            except OSError:
                pass
        for process in self._processes:
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(process.pid, 9)
                except OSError:
                    pass
        self._processes.clear()
        shutil.rmtree(self.scratch, ignore_errors=True)
