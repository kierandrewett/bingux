#!/usr/bin/env python3
"""Run the production bsm greeter from a staged package install.

This is the path a package takes: `install-shell.py --destdir` stages the build
under a scratch root, then the installed `bingux-bsm-greeter` wrapper starts the
greeter inside a headless Sway session, against the fake bsm control server
(`tests/bsm-fake-control.py`). The login screen of an image without bsm is the
`greetd-greeter` plugin and is covered by its session test. The lock screen is a
separate Rust program (`shell/lock`) and is covered by `tests/desktop/lock-session.sh`.

The check is that the greeter stays up, says hello to bsm and paints more than the
plain background. The log, a screenshot and a checks.json are written to
BUILD_DIR/shell-archive/ so a failed run can be inspected.
"""

import argparse
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib

ROOT = Path(__file__).resolve().parent.parent


def png_is_flat(path):
    """True when every pixel of a grim PNG has the same colour (nothing drawn)."""
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        return True
    pos = 8
    width = height = 0
    idat = b""
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind = data[pos + 4 : pos + 8]
        body = data[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            width, height = struct.unpack(">II", body[:8])
            if body[8] != 8 or body[9] not in (2, 6):
                return True
            channels = 3 if body[9] == 2 else 4
        elif kind == b"IDAT":
            idat += body
        pos += 12 + length
    raw = zlib.decompress(idat)
    stride = width * channels
    first = None
    previous = bytearray(stride)
    offset = 0
    for _ in range(height):
        kind = raw[offset]
        line = bytearray(raw[offset + 1 : offset + 1 + stride])
        offset += 1 + stride
        if kind == 1:
            for i in range(channels, stride):
                line[i] = (line[i] + line[i - channels]) & 0xFF
        elif kind == 2:
            for i in range(stride):
                line[i] = (line[i] + previous[i]) & 0xFF
        elif kind == 3:
            for i in range(stride):
                left = line[i - channels] if i >= channels else 0
                line[i] = (line[i] + ((left + previous[i]) >> 1)) & 0xFF
        elif kind == 4:
            for i in range(stride):
                a = line[i - channels] if i >= channels else 0
                b = previous[i]
                c = previous[i - channels] if i >= channels else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if pa <= pb and pa <= pc else b if pb <= pc else c
                line[i] = (line[i] + pred) & 0xFF
        for x in range(0, stride, channels):
            pixel = bytes(line[x : x + 3])
            if first is None:
                first = pixel
            elif pixel != first:
                return False
        previous = line
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build-dir", default="build")
    parser.add_argument("--seconds", type=float, default=6.0, help="how long each shell runs before the screenshot")
    args = parser.parse_args()
    build = Path(args.build_dir).resolve()
    for tool in ("sway", "grim"):
        if shutil.which(tool) is None:
            print("missing tool: " + tool)
            return 1
    binary = build / "bingux-shell/quickshell/src/bingux-shell"
    if not binary.is_file():
        print("build bingux-shell first (make shell); missing " + str(binary))
        return 1
    artifacts = build / "shell-archive"
    shutil.rmtree(artifacts, ignore_errors=True)
    artifacts.mkdir(parents=True)

    home = Path(tempfile.mkdtemp(prefix="bingux-shell-archive-"))
    try:
        stage = home / "stage"
        subprocess.run(
            [
                sys.executable,
                str(ROOT / "scripts/install-shell.py"),
                # The login screens of Bingux OS run from the shell archive.
                "--os-image",
                "--prefix",
                "/usr",
                "--destdir",
                str(stage),
                "--build-dir",
                str(build),
            ],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        prefix = stage / "usr"
        runtime = home / "run"
        runtime.mkdir(mode=0o700)
        state = home / "state"
        (state / "bingux").mkdir(parents=True)
        (home / "sway.conf").write_text("output HEADLESS-1 resolution 1280x800\n")
        environment = os.environ | {
            "HOME": str(home),
            "XDG_RUNTIME_DIR": str(runtime),
            "XDG_STATE_HOME": str(state),
            "XDG_CACHE_HOME": str(home / "cache"),
            "XDG_DATA_DIRS": str(home / "share"),
            "WLR_BACKENDS": "headless",
            "WLR_RENDERER": "pixman",
            "WLR_LIBINPUT_NO_DEVICES": "1",
            "BINGUX_SOFTWARE_RENDERING": os.environ.get("BINGUX_SOFTWARE_RENDERING", "1"),
            "QT_QPA_PLATFORM": "wayland",
        }
        # The binary derives these from its install prefix; a developer shell
        # must not leak its own values into the staged install.
        for name in (
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "BINGUX_CONFIG_PATH",
            "BINGUX_QUICKSHELL",
            "QML_IMPORT_PATH",
            "BINGUX_HELPER_DIR",
            "BINGUX_SHELL_ARCHIVE",
            "BINGUX_SHELL_SOURCE",
        ):
            environment.pop(name, None)
        sway = subprocess.Popen(
            ["sway", "-c", str(home / "sway.conf")],
            env=environment,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        try:
            for _ in range(100):
                sockets = [p for p in runtime.glob("wayland-*") if not p.name.endswith(".lock")]
                if sockets:
                    environment["WAYLAND_DISPLAY"] = sockets[0].name
                    break
                time.sleep(0.1)
            else:
                print("headless sway did not start")
                return 1

            # The bsm greeter talks to bsm's control socket; the fake server
            # (tests/bsm-fake-control.py) answers with the real protocol.
            bsm_assets = home / "bsm-assets"
            bsm_log = home / "bsm-fake.log"
            fake_bsm = subprocess.Popen(
                [
                    sys.executable,
                    str(ROOT / "tests/bsm-fake-control.py"),
                    "--socket",
                    str(runtime / "bsm-control.sock"),
                    "--assets",
                    str(bsm_assets),
                    "--log",
                    str(bsm_log),
                ],
                stdout=subprocess.PIPE,
                text=True,
            )
            fake_bsm.stdout.readline()
            bsm_environment = environment | {
                "BSM_CONTROL_SOCKET": str(runtime / "bsm-control.sock"),
                "BSM_GREETER_CACHE": str(bsm_assets),
            }

            command = prefix / "bin/bingux-bsm-greeter"
            # The installed wrapper names its prefix (/usr here); run a copy
            # that names the staged one instead.
            staged = home / "bingux-bsm-greeter"
            staged.write_text(command.read_text().replace("PREFIX=/usr\n", f"PREFIX={prefix}\n"))
            staged.chmod(0o755)
            shell = subprocess.Popen(
                [str(staged)],
                env=bsm_environment,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
            )
            time.sleep(args.seconds)
            alive = shell.poll() is None
            shot = artifacts / "bingux-bsm-greeter.png"
            subprocess.run(["grim", str(shot)], env=environment, check=False)
            shell.terminate()
            try:
                output, _ = shell.communicate(timeout=5)
            except subprocess.TimeoutExpired:
                shell.kill()
                output, _ = shell.communicate()
            (artifacts / "bingux-bsm-greeter.log").write_text(output)
            checks = {
                "command is an installed wrapper": command.is_file()
                and not command.is_symlink()
                and os.access(command, os.X_OK),
                "alive after start": alive,
                "painted content": shot.is_file() and not png_is_flat(shot),
                "greeter said hello to bsm": bsm_log.is_file() and '"recv": "hello"' in bsm_log.read_text(),
            }
            (artifacts / "bingux-bsm-greeter.checks.json").write_text(
                json.dumps({"checks": checks, "screenshot": str(shot)}, indent=2) + "\n"
            )
            print("bingux-bsm-greeter")
            for label, ok in checks.items():
                print(("  ok   " if ok else "  FAIL ") + label)
            all_ok = all(checks.values())
            print(f"artifacts: {artifacts}")
            return 0 if all_ok else 1
        finally:
            if "fake_bsm" in locals():
                fake_bsm.terminate()
            sway.terminate()
            sway.wait(timeout=5)
    finally:
        shutil.rmtree(home, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
