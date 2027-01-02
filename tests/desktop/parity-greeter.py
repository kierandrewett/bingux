#!/usr/bin/env python3
"""Captures the greetd greeter in the states the QML reference set shows, for a side-by-side look (design/shell.md, "Testing").

    BINGUX_SHELL_TARGET=... GNOBLIN_PREFIX=... python3 parity-greeter.py OUT_DIR [--renderer software|gles]

It starts the greeter session of `session/test_greetd_greeter.py` (the same stand-ins for greetd and `bingux-session`) on a 1920x1080
output and drives it with the virtual pointer and keyboard. The shots go to OUT_DIR/<renderer>/ under the names of
`reference/greeter/legacy/<gpu|flat>/`: `00-idle`, `01-typing`, `02-wrong-password`, `03-switch-user-list`, `06-back-to-luna`,
`07-session-list`, `08-control-centre-from-bar` and `09-after-escape-control-centre`. The reference's other states (an account
locked by PAM, a second prompt, the biometric hint, two outputs) need a greetd that says so, which the stand-in does not.

The reference gave the first account a picture: its generated test wallpaper (four soft colour blobs on dark navy). `--wallpaper` names a picture of your own;
without it the script draws that look (`blobs_picture`), so the backdrop under the card is a picture here too and not the tint
the greeter shows for an account that has none. The accounts are the stand-in's four (`luna`, `ada`, `mallory`, `rex`).
"""

from __future__ import annotations

import argparse
import importlib.util
import io
import shutil
from pathlib import Path

import numpy as np
from bxdesktop import Session, Stack
from bxdesktop.kdl import SessionConfig, native_plugin
from PIL import Image, ImageFilter

HERE = Path(__file__).resolve().parent


def load_session_test():
    spec = importlib.util.spec_from_file_location("greeter_session_test", HERE / "session" / "test_greetd_greeter.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def blobs_picture(width: int = 1920, height: int = 1080) -> Image.Image:
    """The reference session's test wallpaper: soft blue, violet, teal and orange blobs on dark navy, blurred 2 px. The
    reference greeter showed the picture of the first account, and this is the picture it had."""
    ys, xs = np.mgrid[0:height, 0:width].astype(np.float32)
    base = np.array([18, 22, 44], np.float32)
    pixels = np.empty((height, width, 3), np.float32)
    pixels[:] = base
    for x, y, radius, colour in (
        (0.18, 0.25, 0.55, (70, 90, 200)),
        (0.82, 0.30, 0.50, (150, 70, 190)),
        (0.55, 0.85, 0.60, (30, 140, 150)),
        (0.90, 0.90, 0.35, (210, 110, 90)),
    ):
        distance = np.sqrt(((xs / width - x) * (width / height)) ** 2 + (ys / height - y) ** 2) / radius
        weight = np.clip(1 - distance, 0, 1) ** 1.6
        pixels += weight[..., None] * (np.array(colour, np.float32) - base) * 0.9
    picture = Image.fromarray(np.clip(pixels, 0, 255).astype(np.uint8), "RGB")
    return picture.filter(ImageFilter.GaussianBlur(2))


def start(stack: Stack, out: Path, renderer: str, shared, wallpaper: Path | None) -> Session:
    config = SessionConfig(
        renderer=renderer,
        plugins=(
            native_plugin("top-bar", stack.shell_plugin("bingux-shell-top-bar"), context="greeter", metrics=False),
            native_plugin("control-centre", stack.shell_plugin("bingux-shell-control-centre"), context="greeter"),
            native_plugin(
                "greetd-greeter",
                stack.shell_plugin("bingux-shell-greetd-greeter"),
                socket="/tmp/greetd.sock",
                session_program="/tmp/bin/bingux-session",
            ),
        ),
    )
    accounts = shared.FAKE_SESSION
    # The first account has a picture and the blurred copy the greeter keeps beside it.
    picture = Image.open(wallpaper).convert("RGB") if wallpaper is not None else blobs_picture()
    blurred = io.BytesIO()
    picture.filter(ImageFilter.GaussianBlur(24)).save(blurred, format="PNG")
    plain = io.BytesIO()
    picture.save(plain, format="PNG")
    home_files: dict[str, bytes | str] = {
        "greeter-art/luna.png": plain.getvalue(),
        "greeter-art/wallpaper-blur": blurred.getvalue(),
    }
    was = '"displayName":"Luna Lovegood","icon":"","wallpaper":""'
    assert was in accounts
    accounts = accounts.replace(
        was, '"displayName":"Luna Lovegood","icon":"","wallpaper":"/home/node/greeter-art/luna.png"'
    )
    session = Session(
        stack,
        out / "session",
        name="greeter-parity",
        desktop="plugins",
        config=config,
        services=(),
        env={"PATH": f"/tmp/bin:{stack.gnoblin_prefix}/bin:/usr/local/bin:/usr/bin:/bin"}
        | ({"BINGUX_SOFTWARE_RENDERING": "1"} if renderer == "software" else {}),
        programs={"bingux-session": accounts, "fake-greetd": "#!/usr/bin/python3\n" + shared.FAKE_GREETD},
        home_files=home_files,
        before_compositor=(
            "mkdir -p /tmp/greetd\n"
            f"echo {shared.PASSWORD} > /tmp/greetd/password\n"
            "/tmp/bin/fake-greetd >/logs/greetd.log 2>&1 &\n"
            "for _ in $(seq 1 100); do [ -S /tmp/greetd.sock ] && break; sleep 0.1; done\n"
        ),
    )
    session.start()
    session.wait_until(lambda: shared.plugin_state(session, "greetd-greeter") == "running", 30, "the greeter")
    session.wait_until(lambda: shared.plugin_state(session, "top-bar") == "running", 30, "the bar")
    output = session._objects("output")[0]["id"]
    session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1")
    session.relayout()
    session.wait_until(
        lambda: shared.drawn(session), 90, "the bar and the card to draw their first frame", interval=0.5
    )
    return session


def save(session: Session, directory: Path, name: str) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    Image.fromarray(session.settled().pixels).save(directory / f"{name}.png")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--renderer", default="gles")
    parser.add_argument("--wallpaper", type=Path, help="the picture of the first account, as the reference gave it")
    args = parser.parse_args()
    stack = Stack.discover(desktop="plugins")
    shared = load_session_test()
    out = args.out / args.renderer
    shutil.rmtree(out, ignore_errors=True)
    shots = out / "shots"
    session = start(stack, out, args.renderer, shared, args.wallpaper)
    try:
        shared.wait_heard(session, "create_session", 1, "the conversation to begin")
        save(session, shots, "00-idle")
        session.type("hunter2")
        save(session, shots, "01-typing")
        session.key("Return", settle=1.0)
        session.wait_until(
            lambda: any(
                r.get("response") == "hunter2"
                for r in shared.heard(session)
                if r["type"] == "post_auth_message_response"
            ),
            10,
            "greetd to hear the wrong password",
        )
        save(session, shots, "02-wrong-password")
        session.click(*shared.secondary_spot(session), settle=0.8)
        save(session, shots, "03-switch-user-list")
        # The reference chose the first account again from the list.
        session.click(*shared.list_row(session, 0), settle=0.8)
        save(session, shots, "06-back-to-luna")
        session.click(*shared.session_link_spot(session), settle=0.8)
        save(session, shots, "07-session-list")
        session.key("Escape", settle=0.8)
        session.click(1920 - 78, 16, settle=1.2)
        save(session, shots, "08-control-centre-from-bar")
        session.key("Escape", settle=0.8)
        save(session, shots, "09-after-escape-control-centre")
    finally:
        session.stop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
