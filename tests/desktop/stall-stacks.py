#!/usr/bin/env python3
"""Prints what the plugin thread was waiting on, from the `shell: stalled callback` lines of a session log.

    tests/desktop/stall-stacks.py [--libs DIR] [--frames N] LOG_OR_DIR...

With `BINGUX_SHELL_TIMING=1` the shell host starts a watchdog that looks at the plugin thread while a callback still holds it
(`bingux_shell_host::stall`) and logs one `shell: stalled callback` line with the thread's state, the kernel function it sleeps
in, the system call it is inside and the return addresses on its stack as `module+0xfileoffset`; it also logs a
`shell: slept in callback` line, the same facts, each time the thread has been asleep for 8 ms inside a callback. `blocked` names
the other threads that were in uninterruptible sleep, with their stacks. This reads those lines from
the given `gnoblin.log` files (a directory is searched for them) and resolves each address to a function and a source line with
`addr2line`, which needs the modules where the log names them (the build that ran the session). The compositor loads a plugin from
a copy it names `gen-<n>-lib<crate>.so` and removes afterwards: the script then looks for `lib<crate>.so` in the directories of
`--libs` (default `$BINGUX_SHELL_TARGET/release`, then the current directory).

The `slow callback` line that follows when the callback ends says how its wall time split into CPU, run queue and sleep, and with
`slept_in` which kernel functions the watchdog's samples found the thread asleep in.
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
from pathlib import Path

STALL = re.compile(
    r"shell: (?P<kind>stalled|slept in) callback \((?P<held>[^)]*)\): state=(?P<state>\S+) wchan=(?P<wchan>\S+) "
    r"syscall=(?P<syscall>.*?) stack=\[(?P<stack>.*?)\] others=\[(?P<others>.*?)\](?P<rest>(?: blocked=\[.*?\])?.*)$"
)
BLOCKED = re.compile(r" blocked=\[(?P<blocked>.*?)\]")
SLOW = re.compile(
    r"shell: slow callback.*?(wall_us=\d+ cpu_us=\d+ runnable_wait_us=\d+ asleep_us=\d+ voluntary_switches=\d+)(?P<slept>.*slept_in=\[[^\]]*\])?"
)
FRAME = re.compile(r"^(?P<module>.+)\+0x(?P<offset>[0-9a-f]+)$")
PC = re.compile(r"\bpc=(?P<place>\S+\+0x[0-9a-f]+)")


COPY = re.compile(r"^gen-\d+-(lib.+\.so)$")
LIBRARY_DIRS: list[Path] = []


def module_file(module: str) -> str:
    """The file to read for `module`: itself, or for a plugin copy that is gone the library of that name in the library directories."""
    if Path(module).exists():
        return module
    copy = COPY.match(Path(module).name)
    for directory in LIBRARY_DIRS:
        candidate = directory / (copy.group(1) if copy else Path(module).name)
        if candidate.exists():
            return str(candidate)
    return module


def virtual_address(module: str, offset: int) -> int | None:
    """The address `addr2line` wants for a file offset: the load segment that holds the offset maps it to its own address."""
    try:
        text = subprocess.run(["readelf", "-lW", module], capture_output=True, text=True, check=True).stdout
    except (OSError, subprocess.CalledProcessError):
        return None
    for line in text.splitlines():
        fields = line.split()
        if len(fields) >= 6 and fields[0] == "LOAD":
            start, address, size = int(fields[1], 16), int(fields[2], 16), int(fields[4], 16)
            if start <= offset < start + size:
                return address + offset - start
    return None


def resolve(module: str, offset: int) -> str:
    module = module_file(module)
    address = virtual_address(module, offset)
    if address is None:
        return f"{module}+{offset:#x}"
    try:
        out = subprocess.run(
            ["addr2line", "-f", "-C", "-e", module, f"{address:#x}"], capture_output=True, text=True, check=True
        ).stdout.split("\n")
    except (OSError, subprocess.CalledProcessError):
        return f"{module}+{offset:#x}"
    function, where = (out + ["", ""])[:2]
    return (
        f"{function}  {where}"
        if where and not where.startswith("??")
        else f"{function}  ({Path(module).name}+{offset:#x})"
    )


def logs_in(path: Path) -> list[Path]:
    return sorted(path.rglob("gnoblin.log")) if path.is_dir() else [path]


def main() -> int:
    arguments = sys.argv[1:]
    frames = 20
    if "--frames" in arguments:
        at = arguments.index("--frames")
        frames = int(arguments[at + 1])
        del arguments[at : at + 2]
    while "--libs" in arguments:
        at = arguments.index("--libs")
        LIBRARY_DIRS.append(Path(arguments[at + 1]))
        del arguments[at : at + 2]
    target = os.environ.get("BINGUX_SHELL_TARGET")
    LIBRARY_DIRS.extend([*([Path(target) / "release"] if target else []), Path.cwd()])
    if not arguments:
        print(__doc__)
        return 2
    seen = 0
    for argument in arguments:
        for log in logs_in(Path(argument)):
            lines = log.read_text(errors="replace").splitlines()
            for index, line in enumerate(lines):
                match = STALL.search(line)
                if not match:
                    continue
                seen += 1
                plugin = re.search(r'plugin="?([\w-]+)', line)
                print(f"{log}:{index + 1}: {plugin.group(1) if plugin else '?'}: {match['kind']}: {match['held']}")
                print(f"  state={match['state']} wchan={match['wchan']} syscall={match['syscall']}")
                where = PC.search(match["syscall"])
                found = FRAME.match(where["place"]) if where else None
                if found:
                    print("  pc:", resolve(found["module"], int(found["offset"], 16)))
                for frame in match["stack"].replace(" (deleted)+", "+").split()[:frames]:
                    found = FRAME.match(frame)
                    print("   ", resolve(found["module"], int(found["offset"], 16)) if found else frame)
                print(f"  other threads: {match['others']}")
                blocked = BLOCKED.search(match["rest"])
                for thread in blocked["blocked"].split(" | ") if blocked and blocked["blocked"] else []:
                    head, _, rest = thread.partition(": ")
                    print(f"  blocked thread {head}")
                    for frame in rest.split()[:frames]:
                        found = FRAME.match(frame)
                        print("     ", resolve(found["module"], int(found["offset"], 16)) if found else frame)
                later = next((SLOW.search(rest) for rest in lines[index + 1 : index + 60] if SLOW.search(rest)), None)
                if later:
                    print(f"  the callback then ended: {later.group(1)}{later['slept'] or ''}")
    if not seen:
        print(
            "no `shell: stalled callback` or `shell: slept in callback` line: run the session with BINGUX_SHELL_TIMING=1"
        )
    return 0 if seen else 1


if __name__ == "__main__":
    raise SystemExit(main())
