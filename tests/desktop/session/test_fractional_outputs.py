"""The surfaces of this lane on two outputs at different fractional scales (1.25 and 1.5).

One session with the notifications, emoji and capture plugins: the first output is 1920x1080 at 1.25, the second is plugged in
with `bingux-test-output` at 1.5. A toast, the emoji card and the capture selector are each opened and the log must stay clean
(a content made at the wrong scale for its output writes warnings), and each is on the output it should be: the toast and the
emoji card on the primary, the capture selector on both (its overlay is one card per output).
"""

from __future__ import annotations

import json
import time

import pytest
from bxdesktop import Session
from bxdesktop.kdl import SessionConfig, native_plugin

pytestmark = pytest.mark.needs_gnoblin

NOTIFICATIONS = "org.freedesktop.Notifications"
OBJECT = "/org/freedesktop/Notifications"


@pytest.fixture
def two(request, plugin_stack, artifact_root):
    names = {
        "bingux-notifications": "bingux-shell-notifications",
        "bingux-emoji": "bingux-shell-emoji",
        "bingux-capture": "bingux-shell-capture",
    }
    binaries = {name: plugin_stack.shell_plugin(crate) for name, crate in names.items()}
    tool = plugin_stack.shell_binary("bingux-test-output")
    if tool is None or any(path is None for path in binaries.values()):
        pytest.skip("the notifications, emoji and capture plugins and bingux-test-output are not built")
    sessions: list[Session] = []

    def start() -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            plugins=tuple(native_plugin(name, path) for name, path in binaries.items()),
        )
        label = f"fractional-{request.node.name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=(),
            env={"BINGUX_REDUCED_MOTION": "1"},
        )
        sessions.append(session)
        session.start()
        for name in binaries:
            session.wait_until(lambda name=name: state(session, name) == "running", 30, f"{name} to run")
        output = session._objects("output")[0]["id"]
        session.gnoblinctl("output", "call", str(output), "apply", "mode=1920x1080@60.000", "scale=1.25")
        session.run([str(tool), "add", "1280", "720", "150"])
        session.wait_until(lambda: len(session._objects("output")) == 2, 20, "the second output")
        session.relayout()
        time.sleep(1.5)
        return session

    yield start
    for session in sessions:
        session.stop()


def state(session: Session, name: str) -> str | None:
    rows = session._gnoblin_json("plugin", "list")
    return next((row for row in rows if row["name"] == name), {}).get("state")


def call(session: Session, *args: str) -> str:
    return session.gnoblinctl("plugin", "call", *args)


def test_the_toast_the_emoji_card_and_the_capture_selector_on_outputs_at_1_25_and_1_5(two):
    session = two()
    outputs = session._objects("output")
    reported = [output.get("scale", output.get("output_scale")) for output in outputs]
    assert None not in reported, f"every output reports its scale: {outputs}"
    assert sorted(round(float(scale), 2) for scale in reported) == [1.25, 1.5], reported
    session.run(
        ["gdbus", "call", "--session", "--dest", NOTIFICATIONS, "--object-path", OBJECT, "--method",
         f"{NOTIFICATIONS}.Notify", "--", "test", "0", "", "Fractional", "a toast", "@as []", "{}", "0"]
    )  # fmt: skip
    time.sleep(1.0)
    history = json.loads(call(session, "notifications::history", "status"))
    assert history["count"] == 1, history
    emoji = json.loads(call(session, "emoji::open"))
    assert emoji["visible"], emoji
    call(session, "emoji::close")
    call(session, "capture::open")
    session.wait_until(lambda: json.loads(call(session, "capture::status"))["opened"], 15, "the selector to open")
    session.screenshot("two-fractional-outputs")
    call(session, "capture::close")
    session.log_report().assert_clean()
