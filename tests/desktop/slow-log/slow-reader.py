#!/usr/bin/env python3
"""A deliberately slow reader of Gnoblin's standard error, to see which code waits for the log (docs/desktop-testing.md, "A slow log").

The session test writes the guardian's standard error straight to a file, so the compositor's log never waits there. The compositor's
own standard error is a pipe the guardian reads and passes on (the journal, in a login), and a slow reader of that makes every write
to it wait once the pipe is full. `gnoblin-slow` puts this program on the guardian's standard error: it reads at most RATE bytes a
second (`rate`, beside this file) and appends what it read to `/logs/gnoblin.log`, where the tests read it. It also shrinks the pipes
of the other `gnoblin` processes to one page, so a session fills them in the time of a test instead of a few minutes of logging.
It ends with the pipe, which is the end of the session.
"""

import fcntl
import os
import threading
import time
from pathlib import Path

F_SETPIPE_SZ = 1031
PAGE = 4096
RATE = int((Path(__file__).resolve().parent / "rate").read_text().split()[0])
LOG = "/logs/gnoblin.log"


def is_pipe(path: str) -> int | None:
    """The inode of `path` when it is a pipe, else None."""
    status = os.stat(path)
    return status.st_ino if (status.st_mode & 0o170000) == 0o010000 else None


def shrink(own: int) -> None:
    """Gives every pipe on a descriptor 1 or 2 of a `gnoblin` process, but ours, one page, for the first minute."""
    for _ in range(120):
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                if b"gnoblin" not in Path(f"/proc/{pid}/cmdline").read_bytes():
                    continue
                for number in ("1", "2"):
                    path = f"/proc/{pid}/fd/{number}"
                    inode = is_pipe(path)
                    if inode is None or inode == own:
                        continue
                    handle = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
                    try:
                        fcntl.fcntl(handle, F_SETPIPE_SZ, PAGE)
                    finally:
                        os.close(handle)
            except OSError:
                continue
        time.sleep(0.5)


def main() -> None:
    threading.Thread(target=shrink, args=(os.fstat(0).st_ino,), daemon=True).start()
    try:
        fcntl.fcntl(0, F_SETPIPE_SZ, PAGE)
    except OSError:
        pass
    log = os.open(LOG, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
    while data := os.read(0, PAGE):
        os.write(log, data)
        time.sleep(len(data) / RATE)


main()
