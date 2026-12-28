"""Public command routing onto Gnoblin plugin exports, and what binguxctl refuses before it calls anything."""

import contextlib
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

spec = importlib.util.spec_from_file_location(
    "binguxctl", Path(__file__).resolve().parents[1] / "tools/binguxctl/binguxctl.py"
)
ctl = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ctl)

EXPORTS = """running
exports: {names}
"""


class FakeGnoblinctl:
    """A `gnoblinctl` that lists some exports, answers calls from a table, and records every command line."""

    def __init__(self, answers=None, exports=None, failing=()):
        self.answers = answers or {}
        self.exports = exports if exports is not None else list(self.answers)
        self.failing = set(failing)
        self.lines = []

    def __call__(self, argv, **_):
        words = argv[1:]
        self.lines.append(words)
        if words[:3] == ["--json", "plugin", "list"]:
            rows = [
                {
                    "name": "all",
                    "state": "running",
                    "status": "generation 1\nexports: " + ", ".join(self.exports) + "\n",
                }
            ]
            return subprocess.CompletedProcess(argv, 0, json.dumps(rows), "")
        if words[:3] == ["--json", "plugin", "call"]:
            name, arguments = words[4], words[5:]
            if name in self.failing:
                return subprocess.CompletedProcess(
                    argv, 1, json.dumps({"error": {"code": "x", "message": "it broke"}}), ""
                )
            answer = self.answers[name]
            answer = answer(arguments) if callable(answer) else answer
            return subprocess.CompletedProcess(argv, 0, json.dumps({"name": name, "answer": answer}), "")
        return subprocess.CompletedProcess(argv, 0, self.answers.get(" ".join(words), ""), "")

    def calls(self):
        """The export calls made, as `(name, arguments)`."""
        return [(words[4], words[5:]) for words in self.lines if words[:3] == ["--json", "plugin", "call"]]


def run(words, fake):
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        try:
            status = ctl.main(words, session=ctl.Session("gnoblinctl", run=fake))
        except SystemExit as error:
            status = error.code
    return status, out.getvalue(), err.getvalue()


class Routing(unittest.TestCase):
    def test_panels_open_and_close_by_the_state_the_export_reports(self):
        fake = FakeGnoblinctl(
            {
                "search::status": '{"open":false}',
                "search::open": "ok",
                "search::close": "ok",
                "top-bar::panel": '{"ok":true,"open":true}',
                "notifications::history": '{"count":0,"open":false,"doNotDisturb":false}',
            }
        )
        self.assertEqual(run(["search", "toggle"], fake)[:2], (0, '{"ok":true,"open":true}\n'))
        self.assertEqual(fake.calls()[-1], ("search::open", []))
        self.assertEqual(run(["search", "status"], fake)[:2], (0, '{"open":false}\n'))
        self.assertEqual(run(["search", "close"], fake)[:2], (0, '{"ok":true,"open":false}\n'))
        fake = FakeGnoblinctl(
            {
                "top-bar::panel": lambda arguments: (
                    '{"open":false}' if arguments[1] == "status" else '{"ok":true,"open":true}'
                )
            }
        )
        self.assertEqual(run(["metrics", "open"], fake)[:2], (0, '{"ok":true,"open":true}\n'))
        self.assertEqual(fake.calls()[-1], ("top-bar::panel", ["metrics", "open"]))
        fake = FakeGnoblinctl({"top-bar::panel": '{"ok":false,"error":"The metrics panel could not be opened here"}'})
        status, out, _ = run(["metrics", "open"], fake)
        self.assertEqual(status, 1)
        self.assertIn("could not be opened", out)

    def test_search_status_prints_what_the_export_answers_with_the_query(self):
        fake = FakeGnoblinctl({"search::status": '{"open":true,"query":"mail"}'})
        self.assertEqual(run(["search", "status"], fake)[:2], (0, '{"open":true,"query":"mail"}\n'))

    def test_search_query_is_one_text_argument_and_a_number_goes_as_typed(self):
        fake = FakeGnoblinctl({"search::query": "ok"})
        text = 'notes; $(touch /tmp/never) "quoted"'
        self.assertEqual(run(["search", "query", text], fake)[0], 0)
        self.assertEqual(fake.calls()[-1], ("search::query", [text]))
        run(["search", "query", "2024"], fake)
        self.assertEqual(fake.calls()[-1], ("search::query", ["2024"]), "the export reads a number as its digits")

    def test_the_sidebar_is_its_exports(self):
        fake = FakeGnoblinctl(
            {
                "sidebar::open": "ok",
                "sidebar::hide": "ok",
                "sidebar::select": "ok",
                "sidebar::edge": "ok",
                "sidebar::popout": "the sidebar does not pop out into a window",
                "sidebar::status": '{"open":true}',
            }
        )
        self.assertEqual(run(["sidebar", "open"], fake)[:2], (0, ""))
        run(["sidebar", "close"], fake)
        self.assertEqual(fake.calls()[-1], ("sidebar::hide", []))
        run(["sidebar", "select", "notes"], fake)
        self.assertEqual(fake.calls()[-1], ("sidebar::select", ["notes"]))
        run(["sidebar", "edge", "right"], fake)
        self.assertEqual(fake.calls()[-1], ("sidebar::edge", ["right"]))
        self.assertEqual(run(["sidebar", "status"], fake)[:2], (0, '{"open":true}\n'))
        status, _, err = run(["sidebar", "popout"], fake)
        self.assertEqual(status, 1)
        self.assertIn("does not pop out", err)

    def test_identify_sends_ordered_connectors_and_hide(self):
        fake = FakeGnoblinctl(
            {
                "window-tools::identify": '{"ok":true,"labelled":["DP-1","HDMI-A-1"]}',
                "window-tools::identify-hide": '{"ok":true}',
            }
        )
        self.assertEqual(run(["identify", "show", "DP-1", "HDMI-A-1"], fake)[0], 0)
        self.assertEqual(fake.calls()[-1], ("window-tools::identify", ['["DP-1", "HDMI-A-1"]']))
        self.assertEqual(run(["identify", "hide"], fake)[:2], (0, '{"ok":true}\n'))
        for words in (
            ["identify", "show"],
            ["identify", "show", "DP-1", "DP-1"],
            ["identify", "show", "bad name"],
            ["identify", "show", *[f"O-{number}" for number in range(17)]],
        ):
            with self.subTest(words=words):
                self.assertEqual(run(words, fake)[0], 2)

    def test_the_introduction_the_settings_app_reopens_is_the_window_tools_export(self):
        fake = FakeGnoblinctl({"window-tools::intro": '{"open":true}'})
        self.assertEqual(run(["ipc", "introduction", "show"], fake)[:2], (0, ""))
        self.assertEqual(fake.calls()[-1], ("window-tools::intro", ["show"]))
        self.assertEqual(run(["ipc", "introduction", "status"], fake)[1], '{"open":true}\n')

    def test_privacy_status_prints_the_bars_answer(self):
        fake = FakeGnoblinctl(
            {
                "top-bar::privacy": '{"available":true,"microphoneCaptures":false,"cameraInUse":false,"microphoneApps":[]}'
            }
        )
        status, out, _ = run(["privacy", "status"], fake)
        self.assertEqual((status, json.loads(out)["available"]), (0, True))
        self.assertEqual(fake.calls()[-1], ("top-bar::privacy", []))

    def test_the_portals_shortcut_requests_are_the_window_tools_export(self):
        fake = FakeGnoblinctl({"window-tools::shortcuts": '{"ok":true}'})
        request = '{"mode":"bind","request":{"name":"A","shortcuts":[]}}'
        self.assertEqual(run(["ipc", "shortcuts", "requestShortcuts", "a1", request], fake)[:2], (0, '{"ok":true}\n'))
        self.assertEqual(fake.calls()[-1], ("window-tools::shortcuts", ["request", "a1", request]))
        run(["ipc", "shortcuts", "requestResult", "42"], fake)
        self.assertEqual(
            fake.calls()[-1], ("window-tools::shortcuts", ["result", "42"]), "the export reads a number as text"
        )
        run(["ipc", "shortcuts", "cancelRequest", "a1"], fake)
        self.assertEqual(fake.calls()[-1], ("window-tools::shortcuts", ["cancel", "a1"]))

    def test_ipc_calls_the_export_it_names(self):
        fake = FakeGnoblinctl({"osd::show": "ok"})
        run(["ipc", "osd", "show", "audio-volume-high", "Volume", "0.5"], fake)
        self.assertEqual(fake.calls()[-1], ("osd::show", ["audio-volume-high", "Volume", "0.5"]))

    def test_the_layout_snapshot_the_old_shell_answered_is_the_control_centre_export(self):
        fake = FakeGnoblinctl({"controls::layout-snapshot": '{"version":1,"controlCentreReady":true}'})
        status, out, _ = run(["ipc", "shell", "layoutSnapshot"], fake)
        self.assertEqual((status, json.loads(out)["version"]), (0, 1))
        self.assertEqual(fake.calls()[-1], ("controls::layout-snapshot", []))

    def test_windows_menu_sends_the_payload_the_window_menu_request_has(self):
        listing = {"objects": [{"id": 42, "properties": {"app_id": "files", "title": "Files", "focused": True}}]}
        fake = FakeGnoblinctl(
            {
                "window-tools::menu": '{"ok":true}',
                "dock::windows": '{"windows":[{"id":"9223372036854775812","appId":"files","title":"Files","active":true,"minimized":false}]}',
                "--json window list": json.dumps(listing),
            }
        )
        status, out, _ = run(["windows", "menu", "42", "120", "80.5"], fake)
        self.assertEqual((status, out), (0, '{"ok":true}\n'))
        name, arguments = fake.calls()[-1]
        self.assertEqual(name, "window-tools::menu")
        self.assertEqual(
            json.loads(arguments[0]),
            {"menu_type": "wm", "window_id": "9223372036854775812", "x": 120.0, "y": 80.5},
            "the compositor's own id of the window, found through the dock",
        )
        status, out, _ = run(["windows", "menu", "43", "1", "2"], fake)
        self.assertEqual(json.loads(out)["ok"], False, "a window the list does not have")
        self.assertEqual(run(["windows", "menu", "42"], fake)[0], 2)
        self.assertEqual(run(["windows", "close", "42", "1", "2"], fake)[0], 2)

    def test_the_old_shells_window_menu_ipc_is_the_window_tools_export(self):
        fake = FakeGnoblinctl({"window-tools::menu": '{"ok":true}'})
        payload = '{"menu_type":"wm","window_id":"7","x":1,"y":2}'
        self.assertEqual(run(["ipc", "shell", "windowMenu", payload], fake)[:2], (0, '{"ok":true}\n'))
        self.assertEqual(fake.calls()[-1], ("window-tools::menu", [payload]))

    def test_dnd_reports_and_sets_through_the_notifications_export(self):
        fake = FakeGnoblinctl(
            {
                "notifications::dnd": lambda arguments: json.dumps(
                    {"count": 0, "open": False, "doNotDisturb": arguments[0] != "off"}
                )
            }
        )
        self.assertEqual(run(["dnd", "status"], fake)[1], '{"enabled":true}\n')
        self.assertEqual(run(["dnd", "off"], fake)[1], '{"ok":true,"requested":false}\n')

    def test_notifications_use_the_history_exports(self):
        listing = '{"notifications":[{"id":3,"app":"Mail","summary":"s","body":"b","actions":[]}]}'
        fake = FakeGnoblinctl(
            {
                "notifications::list": listing,
                "notifications::clear": '{"count":0,"open":false,"doNotDisturb":false}',
                "bingux.notifications.dismiss": "ok",
                "bingux.notifications.invoke": lambda arguments: (
                    "ok" if arguments == ["3", "reply"] else "card 3 cannot do open"
                ),
            }
        )
        self.assertEqual(run(["notifications", "list"], fake)[1], listing + "\n")
        self.assertEqual(run(["notifications", "clear"], fake)[1], '{"ok":true}\n')
        self.assertEqual(run(["notifications", "dismiss", "3"], fake)[1], '{"ok":true}\n')
        self.assertEqual(fake.calls()[-1], ("bingux.notifications.dismiss", ["3"]))
        self.assertEqual(run(["notifications", "invoke", "3", "reply"], fake)[1], '{"ok":true}\n')
        status, out, _ = run(["notifications", "invoke", "3", "open"], fake)
        self.assertEqual((status, json.loads(out)["ok"]), (1, False))

    def test_dock_commands_are_the_docks_exports(self):
        fake = FakeGnoblinctl(
            {
                name: '{"ok":true}'
                for name in ("dock::pin", "dock::unpin", "dock::move", "dock::launch", "dock::activate")
            }
            | {"dock::list": '{"apps":[]}'}
        )
        self.assertEqual(run(["dock", "list"], fake)[1], '{"apps":[]}\n')
        run(["dock", "move", "app", "2"], fake)
        self.assertEqual(fake.calls()[-1], ("dock::move", ["app", "2"]))
        run(["dock", "pin", "files"], fake)
        self.assertEqual(fake.calls()[-1], ("dock::pin", ["files"]))

    def test_keyboard_lists_selects_and_cycles_through_the_bars_exports(self):
        def source(identity, name):
            return {"type": "xkb", "id": identity, "shortName": identity.upper(), "displayName": name}

        layouts = [source("gb", "English (UK)"), source("de", "German"), source("fr", "French")]

        def listing(current, ready=True):
            return json.dumps(
                {
                    "desktopStateAvailable": ready,
                    "inputSources": layouts if ready else [],
                    "currentInputSource": layouts[current] if ready else None,
                }
            )

        fake = FakeGnoblinctl({"top-bar::keyboard": listing(1), "top-bar::keyboard-select": '{"ok":true}'})
        _, out, _ = run(["keyboard", "list"], fake)
        self.assertEqual(
            json.loads(out),
            {
                "ready": True,
                "busy": False,
                "error": None,
                "sources": [
                    {"type": "xkb", "id": "gb", "name": "English (UK)", "selected": False},
                    {"type": "xkb", "id": "de", "name": "German", "selected": True},
                    {"type": "xkb", "id": "fr", "name": "French", "selected": False},
                ],
            },
        )
        self.assertEqual(fake.calls(), [("top-bar::keyboard", [])])
        status, out, _ = run(["keyboard", "select", "xkb", "fr"], fake)
        self.assertEqual((status, json.loads(out)), (0, {"ok": True, "pending": True}))
        self.assertEqual(fake.calls()[-1], ("top-bar::keyboard-select", ["xkb", "fr"]))
        run(["keyboard", "next"], fake)
        self.assertEqual(fake.calls()[-1], ("top-bar::keyboard-select", ["xkb", "fr"]))
        run(["keyboard", "previous"], fake)
        self.assertEqual(fake.calls()[-1], ("top-bar::keyboard-select", ["xkb", "gb"]))
        wrapping = FakeGnoblinctl({"top-bar::keyboard": listing(2), "top-bar::keyboard-select": '{"ok":true}'})
        run(["keyboard", "next"], wrapping)
        self.assertEqual(wrapping.calls()[-1], ("top-bar::keyboard-select", ["xkb", "gb"]))

    def test_keyboard_refuses_what_the_seat_cannot_take_and_says_why(self):
        layouts = [{"type": "xkb", "id": "gb", "shortName": "GB", "displayName": "English (UK)"}]
        ready = json.dumps({"desktopStateAvailable": True, "inputSources": layouts, "currentInputSource": layouts[0]})
        fake = FakeGnoblinctl({"top-bar::keyboard": ready, "top-bar::keyboard-select": '{"ok":true}'})
        status, out, _ = run(["keyboard", "select", "xkb", "zz"], fake)
        self.assertEqual((status, json.loads(out)["error"]), (1, "Keyboard source not found; use keyboard list"))
        self.assertNotIn("top-bar::keyboard-select", [name for name, _ in fake.calls()])
        unreadable = FakeGnoblinctl(
            {
                "top-bar::keyboard": '{"desktopStateAvailable":false,"inputSources":[],"currentInputSource":null}',
                "top-bar::keyboard-select": '{"ok":true}',
            }
        )
        status, out, _ = run(["keyboard", "next"], unreadable)
        self.assertEqual((status, json.loads(out)["error"]), (1, "Keyboard controls are unavailable or busy"))
        self.assertEqual(run(["keyboard", "list"], unreadable)[0], 0)
        refusing = FakeGnoblinctl(
            {
                "top-bar::keyboard": ready,
                "top-bar::keyboard-select": '{"ok":false,"error":"the seat lists no keyboard layout"}',
            }
        )
        status, out, _ = run(["keyboard", "select", "xkb", "gb"], refusing)
        self.assertEqual((status, json.loads(out)["error"]), (1, "the seat lists no keyboard layout"))
        status, _, err = run(["keyboard", "list"], FakeGnoblinctl({}))
        self.assertEqual(status, 1)
        self.assertIn("top-bar::keyboard is not exported", err)

    def test_a_command_whose_plugin_is_not_running_says_so(self):
        status, _, err = run(["search", "open"], FakeGnoblinctl({"sidebar::open": "ok"}))
        self.assertEqual(status, 1)
        self.assertIn("search::open is not exported", err)

    def test_status_names_every_panel_and_leaves_a_plugin_that_is_off_null(self):
        fake = FakeGnoblinctl(
            {
                "search::status": '{"open":true}',
                "top-bar::panel": '{"open":false}',
                "notifications::history": '{"count":2,"open":true,"doNotDisturb":false}',
                "notifications::dnd": '{"count":2,"open":true,"doNotDisturb":true}',
                "sidebar::status": '{"open":false}',
            }
        )
        status, out, _ = run(["status"], fake)
        state = json.loads(out)
        self.assertEqual(status, 0)
        self.assertEqual(
            state,
            {
                "search": True,
                "calendar": False,
                "controls": None,
                "metrics": False,
                "keyboard": False,
                "notifications": True,
                "capture": None,
                "sidebar": False,
                "doNotDisturb": True,
            },
        )

    def test_a_failing_export_prints_what_gnoblinctl_said(self):
        status, _, err = run(
            ["switcher", "close"], FakeGnoblinctl({"switcher::close": "true"}, failing=["switcher::close"])
        )
        self.assertEqual((status, err), (1, "binguxctl: it broke\n"))

    def test_commands_with_no_plugin_form_name_the_export_they_lack(self):
        for words, export in (
            (["network", "list"], "controls::network"),
            (["bluetooth", "scan", "on"], "controls::bluetooth"),
            (["power", "set", "balanced"], "controls::power"),
            (["night-light", "on"], "controls::night_light"),
            (["awake", "toggle"], "controls::awake"),
            (["vpn", "list"], "controls::vpn"),
            (["controls", "list"], "controls::visibility"),
        ):
            with self.subTest(words=words):
                status, _, err = run(words, FakeGnoblinctl({}))
                self.assertEqual(status, 1)
                self.assertIn(export, err)

    def test_capture_commands_map_to_the_capture_exports(self):
        names = [
            "capture::open",
            "capture::show",
            "capture::configure",
            "capture::status",
            "capture::options",
            "capture::stop",
            "capture::close",
        ]
        fake = FakeGnoblinctl({name: '{"state":"idle","opened":false}' for name in names})
        run(["capture"], fake)
        self.assertEqual(fake.calls()[-1], ("capture::open", []))
        run(["capture", "open", "--mode", "recording", "--target", "screen"], fake)
        self.assertEqual(fake.calls()[-1], ("capture::show", ["recording", "screen"]))
        run(["capture", "open", "--delay", "3", "--no-copy"], fake)
        self.assertEqual(fake.calls()[-2][0], "capture::configure")
        self.assertEqual(json.loads(fake.calls()[-2][1][0]), {"delay": 3, "copy": False})
        self.assertEqual(fake.calls()[-1], ("capture::open", []))
        run(["capture", "toggle"], fake)
        self.assertEqual(fake.calls()[-1], ("capture::open", []))
        run(["capture", "stop"], fake)
        self.assertEqual(fake.calls()[-1], ("capture::stop", []))
        status, _, err = run(["capture", "take"], fake)
        self.assertEqual(status, 1)
        self.assertIn("capture take is not available", err)

    def test_capture_toggle_does_what_the_shortcut_does(self):
        def toggled(state):
            fake = FakeGnoblinctl(
                {
                    name: json.dumps(state)
                    for name in ("capture::status", "capture::open", "capture::close", "capture::stop")
                }
            )
            run(["capture", "toggle"], fake)
            return fake.calls()[-1][0]

        self.assertEqual(toggled({"state": "recording", "opened": False}), "capture::stop")
        self.assertEqual(toggled({"state": "countdown", "opened": True}), "capture::stop")
        self.assertEqual(toggled({"state": "idle", "opened": True}), "capture::close")
        self.assertEqual(toggled({"state": "idle", "opened": False}), "capture::open")

    def test_capture_requests_are_the_exports_the_portal_reads(self):
        fake = FakeGnoblinctl(
            {
                name: '{"ok":true}'
                for name in (
                    "capture::request_interactive",
                    "capture::request_desktop",
                    "capture::request_result",
                    "capture::request_cancel",
                )
            }
        )
        self.assertEqual(
            run(["capture", "request", "photo-1", "--interactive", "--mode", "screenshot"], fake)[:2],
            (0, '{"ok":true}\n'),
        )
        self.assertEqual(fake.calls()[-1], ("capture::request_interactive", ["photo-1"]))
        run(["capture", "request", "photo-2", "--desktop"], fake)
        self.assertEqual(fake.calls()[-1], ("capture::request_desktop", ["photo-2"]))
        run(["capture", "result", "photo-1"], fake)
        self.assertEqual(fake.calls()[-1], ("capture::request_result", ["photo-1"]))
        run(["capture", "cancel-request", "photo-1"], fake)
        self.assertEqual(fake.calls()[-1], ("capture::request_cancel", ["photo-1"]))
        refused = FakeGnoblinctl(
            {"capture::request_desktop": '{"ok":false,"error":"A capture is already in progress"}'}
        )
        status, out, _ = run(["capture", "request", "photo-3", "--desktop"], refused)
        self.assertEqual((status, json.loads(out)["error"]), (1, "A capture is already in progress"))

    def test_capture_options_preserve_false_and_zero(self):
        options = ctl.capture_options(
            ctl.parser().parse_args(
                ["capture", "configure", "--no-copy", "--delay", "0", "--region", "0", "0", "20", "30"]
            ),
            ctl.parser(),
        )
        self.assertEqual(options, {"copy": False, "delay": 0, "region": {"x": 0, "y": 0, "width": 20, "height": 30}})

    def test_invalid_options_fail_before_any_call(self):
        fake = FakeGnoblinctl({})
        for words in (
            ["capture", "take", "--mode", "recording"],
            ["sidebar", "edge", "bottom"],
            ["sidebar", "open", "notes"],
            ["search", "query"],
            ["search", "open", "text"],
            ["audio", "volume", "nan"],
            ["media", "seek", "inf"],
            ["notifications", "clear", "1"],
            ["notifications", "invoke", "1"],
            ["windows", "close"],
            ["dock", "move", "app", "-1"],
            ["capture", "configure"],
            ["controls", "page"],
            ["controls", "open", "audio"],
            ["controls", "page", "network", "--input"],
            ["audio", "select"],
            ["audio", "volume", "bad"],
            ["bluetooth", "scan", "toggle"],
            ["bluetooth", "connect", "other"],
            ["network", "connect", "bad"],
            ["power", "set"],
            ["night-light", "on", "bad"],
            ["apps", "launch"],
            ["apps", "list", "--new-window"],
            ["keyboard", "select", "xkb"],
            ["keyboard", "next", "xkb", "gb"],
            ["controls", "hide"],
            ["controls", "show", "dnd", "--input"],
            ["vpn", "connect"],
            ["vpn", "list", "tailscale"],
            ["capture", "request", "bad id", "--interactive"],
            ["capture", "request", "photo-1"],
            ["capture", "request", "photo-1", "--interactive", "--desktop"],
            ["capture", "request", "photo-1", "--interactive", "--mode", "recording"],
            ["capture", "request", "photo-1", "--desktop", "--target", "screen"],
            ["capture", "result"],
            ["capture", "cancel-request", "photo-1", "--desktop"],
            ["capture", "open", "photo-1"],
        ):
            with self.subTest(words=words):
                self.assertEqual(run(words, fake)[0], 2)
        self.assertEqual(fake.calls(), [])


class Arguments(unittest.TestCase):
    def test_exports_are_read_from_each_running_plugins_status(self):
        rows = [
            {"name": "a", "state": "running", "status": "generation 1\nexports: a::x, a::y (dormant)\n"},
            {"name": "b", "state": "failed", "status": "exports: b::x\n"},
            {"name": "c", "state": "running", "status": "no exports here"},
        ]

        def fake(argv, **_):
            return subprocess.CompletedProcess(argv, 0, json.dumps(rows), "")

        self.assertEqual(ctl.Session("gnoblinctl", run=fake).exports(), {"a::x", "a::y"})

    def test_gnoblinctl_not_found_and_timeouts_are_failures(self):
        def missing(argv, **_):
            raise FileNotFoundError(2, "No such file or directory")

        status, _, err = run(["reload"], missing)
        self.assertEqual(status, 1)
        self.assertIn("cannot run gnoblinctl", err)

        def slow(argv, **_):
            raise subprocess.TimeoutExpired(argv, 10)

        status, _, err = run(["reload"], slow)
        self.assertEqual(status, 1)
        self.assertIn("timed out", err)


class Applications(unittest.TestCase):
    def entry(self, directory, name, text):
        (directory / name).write_text("[Desktop Entry]\nType=Application\n" + text)

    def test_the_list_is_what_a_menu_shows_with_the_users_file_first(self):
        with tempfile.TemporaryDirectory() as root:
            user, system = Path(root, "user"), Path(root, "system")
            user.mkdir()
            system.mkdir()
            self.entry(system, "org.example.Edit.desktop", "Name=Edit\nGenericName=Text Editor\nExec=edit\nIcon=edit\n")
            self.entry(system, "hidden.desktop", "Name=Hidden\nNoDisplay=true\nExec=x\n")
            self.entry(system, "other.desktop", "Name=Other\nOnlyShowIn=KDE;\nExec=x\n")
            self.entry(system, "term.desktop", "Name=Zed\nTerminal=true\nExec=x\n")
            self.entry(system, "needs.desktop", "Name=Needs\nTryExec=/no/such/program\nExec=x\n")
            self.entry(user, "term.desktop", "Name=Alpha\nTerminal=true\nExec=x\n")
            found = ctl.installed_applications([user, system], "Gnoblin")
            self.assertEqual(sorted(app["id"] for app in found), ["org.example.Edit.desktop", "term.desktop"])
            self.assertEqual(next(app["name"] for app in found if app["id"] == "term.desktop"), "Alpha")
            edit = next(app for app in found if app["id"] == "org.example.Edit.desktop")
            self.assertEqual((edit["genericName"], edit["icon"], edit["terminal"]), ("Text Editor", "edit", False))


class Settings(unittest.TestCase):
    def test_settings_addresses_name_a_panel(self):
        self.assertEqual(ctl.settings_address_panel("wifi/saved"), "wifi")
        self.assertEqual(ctl.settings_address_panel("bingux-settings://display/0"), "display")
        self.assertIsNone(ctl.settings_address_panel("other://display/0"))
        self.assertIsNone(ctl.settings_address_panel("nothing"))

    def test_settings_starts_the_app_detached(self):
        started = []
        cli = ctl.parser()
        self.assertEqual(
            ctl.open_settings("sound", cli, spawn=lambda command, **options: started.append((command, options))), 0
        )
        self.assertEqual(started[0][0][1:], ["sound"])
        self.assertTrue(started[0][1]["start_new_session"])


if __name__ == "__main__":
    unittest.main()
