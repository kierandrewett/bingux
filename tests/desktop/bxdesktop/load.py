"""A cold, busy machine for a test: what a session is about to read is out of the page cache, and the disk and the CPUs are busy.

A desktop that has just booted, or is building something, reads its libraries and fonts from a disk that other processes are
reading and writing, with every CPU in use. The plugin thread of the compositor serves every plugin of the shell, so a wait for the
disk there is a stall of the whole shell. A test that needs this machine wraps its session in [`ColdBusyMachine`]:

    with ColdBusyMachine(scratch, cold=[plugin_library, "/usr/share/fonts"]):
        session = start()
        ...

On entry it drops the clean pages of each file under `cold` from the page cache, then starts the load: busy loops, readers that
bypass the cache (so every read is a disk read) and writers that bypass it. On exit it stops them and removes what they wrote.

The load never outlives the test (`procguard`): each loader leads its own process group, which is ended when the `with` block ends,
when entering it fails half way, and at interpreter exit, and each loader (and each `dd` it runs) is killed by the kernel when the
test process dies, however it dies. `CpuLoad` is the busy loops alone, for a test that needs a loaded CPU and nothing else.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import time
from collections.abc import Iterable
from pathlib import Path

from . import procguard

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


def default_burners() -> int:
    return max(2, min(4, (os.cpu_count() or 4) // 2))


class _Loaders:
    """The loader processes of a context: started through `procguard`, ended with it."""

    def __init__(self) -> None:
        self._processes: list[subprocess.Popen] = []

    def start(self, script: str) -> None:
        self._processes.append(
            procguard.popen(["sh", "-c", script], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        )

    def stop(self) -> None:
        processes, self._processes = self._processes, []
        procguard.terminate_all(processes, grace=10.0)


BURN = "while :; do :; done"


class CpuLoad:
    """`burners` busy loops for the length of the context, and nothing else: `with CpuLoad(16): ...`.

    A loop that is as many as the CPUs and more takes the processor from a program that sleeps and wakes, which is what starves a
    helper between two lines of what it does."""

    def __init__(self, burners: int | None = None, settle: float = 0.5) -> None:
        self.burners = burners if burners is not None else default_burners()
        self.settle = settle
        self._loaders = _Loaders()

    def __enter__(self) -> CpuLoad:
        try:
            for _ in range(self.burners):
                self._loaders.start(BURN)
            time.sleep(self.settle)
        except BaseException:
            self._loaders.stop()
            raise
        return self

    def __exit__(self, *_exc) -> None:
        self._loaders.stop()


class ColdBusyMachine:
    """See the module's documentation. `scratch` is a directory this owns for the length of the context.

    `read_mb` and `write_mb` size the file the readers read and each file a writer writes, `settle` is the seconds the load runs
    before the context's body starts."""

    def __init__(
        self,
        scratch: Path,
        cold: Iterable[str | os.PathLike[str]] = (),
        burners: int | None = None,
        readers: int = 3,
        writers: int = 2,
        read_mb: int = READ_FILE_MB,
        write_mb: int = WRITE_FILE_MB,
        settle: float = 1.5,
    ) -> None:
        self.scratch = Path(scratch)
        self.cold = list(cold)
        self.burners = burners if burners is not None else default_burners()
        self.readers = readers
        self.writers = writers
        self.read_mb = read_mb
        self.write_mb = write_mb
        self.settle = settle
        self._loaders = _Loaders()

    def __enter__(self) -> ColdBusyMachine:
        # A failure part way through must end what has started: `__exit__` does not run for a context that did not open.
        try:
            self._enter()
        except BaseException:
            self.__exit__()
            raise
        return self

    def _enter(self) -> None:
        self.scratch.mkdir(parents=True, exist_ok=True)
        data = self.scratch / "read.bin"
        subprocess.run(
            ["dd", "if=/dev/zero", f"of={data}", "bs=1M", f"count={self.read_mb}", "oflag=direct"],
            check=True,
            capture_output=True,
        )
        drop_from_cache(self.cold)
        for _ in range(self.burners):
            self._loaders.start(BURN)
        # A `dd` of the loop is the child of a shell, and the kernel's parent-death signal is not inherited by a child of a child:
        # the prefix gives each `dd` its own.
        dd = procguard.DIE_WITH_PARENT_PREFIX + "dd"
        for _ in range(self.readers):
            self._loaders.start(f"while :; do {dd} if={data} of=/dev/null bs=1M iflag=direct 2>/dev/null; done")
        for index in range(self.writers):
            target = self.scratch / f"write{index}.bin"
            self._loaders.start(
                f"while :; do {dd} if=/dev/zero of={target} bs=1M count={self.write_mb} oflag=direct 2>/dev/null; done"
            )
        # The load is at full strength before the test starts what it measures.
        time.sleep(self.settle)

    def __exit__(self, *_exc) -> None:
        self._loaders.stop()
        shutil.rmtree(self.scratch, ignore_errors=True)
