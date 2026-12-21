"""Keyboard and pointer input for a session, through the Wayland protocols Gnoblin serves.

* **Keyboard**: `wtype`, which speaks `zwp_virtual_keyboard_v1`. Each call is one short process in the session.
* **Pointer**: `virtual-pointer`, a small client of `zwlr_virtual_pointer_v1` (`tests/lib/virtual-pointer.c`). A headless
  session has no pointer device, so a client sees no `wl_pointer` until a virtual one exists. One process is kept running,
  and told what to do on its standard input: `move X Y`, `press [BUTTON]`, `release [BUTTON]` (`left`, `right` or `middle`), `scroll N`, each answered with `ok`.

Both reach the compositor through its Wayland socket only; no host input device is involved.
"""

from __future__ import annotations

import importlib.util
import subprocess
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]

# The modifier keysyms a chord may hold, as `wtype -M` names them.
MODIFIERS = {
    "Shift_L": "shift",
    "Shift_R": "shift",
    "Control_L": "ctrl",
    "Control_R": "ctrl",
    "Alt_L": "alt",
    "Alt_R": "alt",
    "Super_L": "logo",
    "Super_R": "logo",
}


def wtype_argv(chord: tuple[str, ...]) -> list[str]:
    """The `wtype` command line for a chord: `("Control_L", "a")` is `wtype -M ctrl -k a -m ctrl`.

    Every key but the last that is a modifier is held while the last is pressed; a chord of one key is that key.
    """
    *held, last = chord
    argv = ["wtype"]
    names = [MODIFIERS[key] for key in held if key in MODIFIERS]
    for name in names:
        argv += ["-M", name]
    for key in held:
        if key not in MODIFIERS:
            argv += ["-k", key]
    argv += ["-k", last]
    for name in reversed(names):
        argv += ["-m", name]
    return argv


def build_virtual_pointer(directory: Path) -> Path:
    """Compile `tests/lib/virtual-pointer.c` into `directory` and return the program.

    The compile step is the one `tests/lib/headless_sway.py` has, loaded from its file rather than copied.
    """
    path = REPO / "tests" / "lib" / "headless_sway.py"
    spec = importlib.util.spec_from_file_location("bingux_headless_sway", path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.build_virtual_pointer(directory)


class VirtualPointer:
    """The pointer process, started in the session on first use."""

    def __init__(self, start) -> None:
        self._start = start  # () -> subprocess.Popen, text mode, stdin and stdout pipes
        self._process: subprocess.Popen | None = None

    def send(self, command: str) -> None:
        if self._process is None or self._process.poll() is not None:
            self._process = self._start()
        assert self._process.stdin and self._process.stdout
        self._process.stdin.write(command + "\n")
        self._process.stdin.flush()
        answer = self._process.stdout.readline().strip()
        if answer != "ok":
            raise RuntimeError(f"the virtual pointer answered {answer!r} to {command!r}")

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
