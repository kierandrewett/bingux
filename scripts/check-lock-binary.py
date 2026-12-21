#!/usr/bin/env python3
"""Check that an installed `bingux-lock` is the lock screen program and not a test build of it.

    scripts/check-lock-binary.py PATH

The lock screen is `shell/lock` (a Rust program that draws with bingux-ui and runs the PAM conversation in process). The
installed `bingux-lock` must be that program: a regular ELF file that speaks `ext-session-lock-v1`, not a symlink to the Quickshell
runtime that used to start the QML lock. And it must not be the program built for the session tests: that build reads its PAM
services from the directory named by `BINGUX_LOCK_TEST_PAM_DIR`, which would let the environment choose the stack that decides who
may unlock. The path of that variable is compiled in only with the `test-pam-dir` feature, so an installed binary that holds its
name was built with the feature on.
"""

import sys
from pathlib import Path

# Both are read only in a build with `test-pam-dir`: the stack that decides who unlocks, and the directory the lock screen's
# frames are written to (the one place its pixels can be read, since the compositor refuses capture while locked).
TEST_VARIABLES = (b"BINGUX_LOCK_TEST_PAM_DIR", b"BINGUX_LOCK_TEST_FRAME_DIR")
# The protocol's interface name is in every client that binds it: the generated code names the interface it speaks.
PROTOCOL = b"ext_session_lock_manager_v1"
# What the Quickshell runtime that started the QML lock carries and the lock program does not.
RUNTIME_MARKERS = (b"QML_IMPORT_PATH", b"LockShell.qml")


def problems(path):
    """What is wrong with `path` as the installed lock screen: a list of sentences, empty when it is right."""
    path = Path(path)
    if path.is_symlink():
        return [f"{path} is a symlink to {path.readlink()}: it must be the lock program itself"]
    if not path.is_file():
        return [f"{path} is not a file"]
    data = path.read_bytes()
    found = []
    if not data.startswith(b"\x7fELF"):
        found.append(f"{path} is not an ELF program")
    if not data.strip():
        found.append(f"{path} is empty")
    for variable in TEST_VARIABLES:
        if variable in data:
            found.append(
                f"{path} holds the name {variable.decode()}: it was built with the test-pam-dir feature, "
                "which lets the environment choose the PAM services that decide who unlocks and write the lock screen's frames"
            )
    if PROTOCOL not in data:
        found.append(f"{path} does not speak ext-session-lock-v1: it is not the lock program")
    for marker in RUNTIME_MARKERS:
        if marker in data:
            found.append(f"{path} holds {marker.decode()}: it is the Quickshell runtime, not the lock program")
    return found


def main(arguments):
    if len(arguments) != 2:
        print(__doc__.strip().splitlines()[2].strip(), file=sys.stderr)
        return 2
    found = problems(arguments[1])
    for sentence in found:
        print(f"check-lock-binary: {sentence}", file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
