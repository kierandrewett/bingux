"""pytest wiring for the desktop tests: options, the stack, and the shared desktop session."""

from __future__ import annotations

import os
import time
from pathlib import Path

import pytest

from bxdesktop import Session, Stack, StackUnavailable
from bxdesktop.hostguard import HostSnapshot
from bxdesktop.kdl import Block, SessionConfig, native_plugin
from bxdesktop.logs import PAINT_MISMATCHES
from bxdesktop.session import RENDERERS

REPO = Path(__file__).resolve().parents[2]


def pytest_addoption(parser):
    group = parser.getgroup("desktop")
    group.addoption(
        "--artifacts", default=os.environ.get("BINGUX_TEST_ARTIFACTS"), help="where logs and screenshots go"
    )
    group.addoption("--gpu", action="store_true", help="give the session /dev/dri instead of software rendering")
    group.addoption("--hardware", action="store_true", help="run tests marked needs_hardware")
    group.addoption(
        "--require-desktop",
        action="store_true",
        default=os.environ.get("BINGUX_TEST_REQUIRE") == "1",
        help="fail, instead of skip, when a piece of the stack is missing (CI sets this)",
    )
    group.addoption(
        "--renderer",
        default=os.environ.get("BINGUX_TEST_RENDERER", "software"),
        choices=RENDERERS,
        help="what the compositor draws with: software (default), gles (Mesa's llvmpipe without a GPU) or vulkan",
    )


# The stack a session test needs is its marker, and the default run leaves out the markers that name another stack (pytest.ini). A test
# that takes one of these fixtures without the marker would run by default and skip, or fail, on a machine without that stack.
STACK_FIXTURES = {
    "needs_quickshell": {"desktop", "desktop_session", "stack"},
    "needs_lock_build": {"lock_desktop", "start_lock"},
}


def pytest_collection_modifyitems(config, items):
    unmarked = sorted(
        f"{item.nodeid} takes {sorted(fixtures & set(item.fixturenames))} and is not marked {marker}"
        for item in items
        if item.path.parent.name == "session"
        for marker, fixtures in STACK_FIXTURES.items()
        if fixtures & set(item.fixturenames) and marker not in item.keywords
    )
    if unmarked:
        raise pytest.UsageError("session tests with no marker for their stack:\n  " + "\n  ".join(unmarked))
    if config.getoption("--hardware"):
        return
    skip = pytest.mark.skip(reason="needs real hardware: run with --hardware on a machine that has it")
    for item in items:
        if "needs_hardware" in item.keywords:
            item.add_marker(skip)


@pytest.hookimpl(wrapper=True)
def pytest_runtest_makereport(item, call):
    report = yield
    setattr(item, f"report_{report.when}", report)
    return report


# How many lines of the paint check a failed fixture has reported already.
_PAINT_MISMATCHES_REPORTED = [0]


def _fail_on_paint_mismatches(since: int) -> None:
    found = PAINT_MISMATCHES[since:]
    _PAINT_MISMATCHES_REPORTED[0] = len(PAINT_MISMATCHES)
    if found:
        shown = "\n".join(f"  {line}" for line in found[:10])
        more = f"\n  ... and {len(found) - 10} more" if len(found) > 10 else ""
        pytest.fail(
            f"{len(found)} frame(s) that a bingux-ui root painted in parts differ from a paint of all of its tree "
            f"(the damage missed a node):\n{shown}{more}",
            pytrace=False,
        )


@pytest.fixture(autouse=True)
def no_paint_mismatch():
    """Fails the test when a session that ended during it logged a line of the paint check (`logs.PAINT_MISMATCH`).

    The fixtures that stop a session do it before this one ends, so the lines of the session are in by then.
    """
    before = len(PAINT_MISMATCHES)
    yield
    _fail_on_paint_mismatches(before)


@pytest.fixture(autouse=True, scope="session")
def no_paint_mismatch_in_a_shared_session():
    """The same for a session that outlives its test (the shared desktops): it ends with the run."""
    yield
    _fail_on_paint_mismatches(_PAINT_MISMATCHES_REPORTED[0])


@pytest.fixture(scope="session")
def artifact_root(request) -> Path:
    configured = request.config.getoption("--artifacts")
    base = Path(configured) if configured else REPO / "build" / "desktop-test"
    root = base / f"{time.strftime('%Y%m%d-%H%M%S')}-{os.getpid()}"
    root.mkdir(parents=True, exist_ok=True)
    return root


@pytest.fixture(scope="session")
def stack(request) -> Stack:
    try:
        return Stack.discover()
    except StackUnavailable as error:
        if request.config.getoption("--require-desktop"):
            pytest.fail(str(error), pytrace=False)
        pytest.skip(str(error))


@pytest.fixture(scope="session")
def host_before() -> HostSnapshot:
    """The host as it was before any session started (compared at the end by test_isolation)."""
    return HostSnapshot.take()


@pytest.fixture(scope="session")
def desktop_session(request, stack, artifact_root, host_before):
    """One isolated desktop for the whole run. Starting it takes a few seconds; every test shares it."""
    session = Session(stack, artifact_root / "desktop", gpu=request.config.getoption("--gpu"))
    # The stack is complete (the `stack` fixture would have skipped otherwise), so a session that does
    # not start is a failure of the desktop, not a missing prerequisite.
    session.start()
    # What the desktop looked like the moment it was ready, before any test touched it.
    session.boot = {
        "log": session.log_report(),
        "introduction": session.shell_json("introduction", "status"),
        "layers": session.layers(),
        "screenshot": session.screenshot("boot"),
    }
    yield session
    session.stop()
    session.assert_ended()


def finish_idle(session: Session, request, cursor) -> None:
    """The end of a test on an idle desktop: a screenshot of a failure, then the check that it left no error line in the logs."""
    failed = getattr(request.node, "report_call", None) is not None and request.node.report_call.failed
    if failed:
        try:
            session.screenshot(f"FAILED-{request.node.name}")
        except Exception:  # a screenshot of a failure must never hide the failure
            pass
    session.log_report(cursor).assert_clean()


@pytest.fixture
def desktop(desktop_session: Session, request):
    """The shared desktop, idle: no client windows, shell panels closed, first-run card dismissed.

    A test that leaves error lines in the session logs fails at teardown, with the lines.
    """
    session = desktop_session
    session.reset()
    if session.shell_json("introduction", "status").get("open"):
        session.shell_ipc("introduction", "dismiss")
    cursor = session.log_cursor()
    yield session
    finish_idle(session, request, cursor)


@pytest.fixture(scope="session")
def plugin_stack(request) -> Stack:
    """The pieces of a desktop made of Gnoblin plugins: Gnoblin, the built `shell/` workspace, and the input tools."""
    try:
        return Stack.discover(desktop="plugins")
    except StackUnavailable as error:
        if request.config.getoption("--require-desktop"):
            pytest.fail(str(error), pytrace=False)
        pytest.skip(str(error))


@pytest.fixture(scope="session")
def plugin_desktop(request, plugin_stack, artifact_root, host_before):
    """One isolated Gnoblin session running the `hello` plugin of `shell/plugins/hello`, `safe-areas` and `blur`.

    Its menu has the plugin's default eight rows (about 220x310 logical pixels). `blur` is a bundled plugin that is on without
    a block; `safe-areas` is opt-in and makes windows keep clear of the room the bar reserves.
    """
    hello = plugin_stack.shell_plugin("bingux-shell-hello")
    if hello is None:
        pytest.skip(
            "bingux-shell-hello is not built: `cargo build --manifest-path shell/Cargo.toml` and set BINGUX_SHELL_TARGET"
        )
    config = SessionConfig(
        renderer=request.config.getoption("--renderer"),
        plugins=(Block("safe-areas", switch=True), native_plugin("hello", hello)),
    )
    session = Session(
        plugin_stack,
        artifact_root / "plugins",
        name="plugins",
        gpu=request.config.getoption("--gpu"),
        desktop="plugins",
        config=config,
        services=(),
    )
    session.start()
    yield session
    session.stop()
    session.assert_ended()


@pytest.fixture
def plugin_idle(plugin_desktop: Session, request):
    """The shared plugins desktop, idle: no client windows and the pointer over bare ground.

    A test that leaves error lines in the session's logs fails at teardown, with the lines.
    """
    session = plugin_desktop
    session.reset()
    cursor = session.log_cursor()
    yield session
    finish_idle(session, request, cursor)


@pytest.fixture
def start_lock(request, plugin_stack, artifact_root, host_before):
    """Starts an isolated Gnoblin session for the lock screen, as many as a test asks for; each ends with the test.

    The shipped `gnoblin/bingux.kdl` turns Gnoblin's own lock screen off, so the lock program is the one that draws. A scenario
    never shares a session with another: a lock outlives the test that took it (the compositor keeps a session locked when
    its locker dies, and only the locker's password check unlocks it), so a test that failed halfway would hand the next one a
    locked session. Ending the session is the one teardown that cannot depend on what the test did.

    The program is `bingux-lock` built with `test-pam-dir`, so it reads its PAM services from a directory of the test's own
    (never the system's), and the stack is `pam_bxtest.so` of `tests/desktop/lock`: no real account or password is involved.
    `BINGUX_LOCK_TEST_BIN` and `BINGUX_LOCK_PAM_MODULE` name them (`tests/desktop/lock-session.sh` builds both).
    """
    binary = os.environ.get("BINGUX_LOCK_TEST_BIN")
    module = os.environ.get("BINGUX_LOCK_PAM_MODULE")
    if not binary or not module or not Path(binary).is_file() or not Path(module).is_file():
        pytest.skip("the lock test build is missing: run tests/desktop/lock-session.sh")
    sessions: list[Session] = []

    def start(*, plugins=(), services=(), name="", home_files=None) -> Session:
        config = SessionConfig(
            renderer=request.config.getoption("--renderer"),
            drop_ins=(REPO / "gnoblin" / "bingux.kdl",),
            plugins=plugins,
            # The wayland component's debug records say what the compositor did with each lock surface (made, configured,
            # mapped), which a failing scenario needs and the lock program cannot know.
            blocks=(Block("logging", (("level", "wayland:debug,*:info"),)),),
        )
        label = f"lock-{request.node.name}{name}"
        session = Session(
            plugin_stack,
            artifact_root / label,
            name=label,
            gpu=request.config.getoption("--gpu"),
            desktop="plugins",
            config=config,
            services=services,
            home_files=home_files or {},
        )
        sessions.append(session)
        session.start()
        session.lock_binary = binary
        session.pam_module = module
        return session

    yield start
    for session in sessions:
        session.stop()
        session.assert_ended()


@pytest.fixture
def lock_desktop(start_lock):
    """One fresh Gnoblin session for the lock screen (see `start_lock`)."""
    return start_lock()
