#!/usr/bin/env python3
"""Keep the security-critical Bingux-to-Gnoblin lock contract explicit."""

from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[1]


class LockContractTest(unittest.TestCase):
    def test_control_centre_starts_bingux_lock_not_the_gnome_lock_path(self):
        control_centre = (ROOT / "shell/bingux/ControlCentre.qml").read_text()

        self.assertIn('Quickshell.execDetached(["bingux-lock"])', control_centre)
        self.assertNotIn('loginctl", "lock-session', control_centre)

    def test_the_lock_is_the_rust_program_that_keeps_authority_in_the_compositor(self):
        """The lock is `shell/lock`: a client of `ext-session-lock-v1` whose PAM conversation runs in its own process.

        The behaviour is proved by `tests/desktop/session/test_lock.py` against a real compositor; this keeps the files that
        define it (and the absence of the old broker) explicit.
        """
        main = (ROOT / "shell/lock/src/main.rs").read_text()
        self.assertIn("run_following", main)
        self.assertIn("bingux_ui::session_lock", main)
        client = (ROOT / "crates/ui/src/session_lock.rs").read_text()
        self.assertIn("unlock_and_destroy", client)
        self.assertIn("wl_display.sync", client)
        pam = (ROOT / "shell/lock/src/app.rs").read_text()
        self.assertIn("bingux-lock", pam)
        for name in ("LockBroker.qml", "lock-broker.py", "lock-start-gate.py", "LockTheme.qml"):
            self.assertFalse((ROOT / "shell/bingux" / name).exists(), name)
        self.assertFalse((ROOT / "tests/lock-start-gate.test.py").exists())
        for name in ("LockShell.qml", "LockAuthentication.qml", "SessionScreen.qml", "SessionOsd.qml"):
            self.assertFalse(
                (ROOT / "shell/bingux" / name).exists(), f"{name} is the QML lock, which the Rust program replaced"
            )

    def test_hypridle_example_is_explicitly_opt_in(self):
        example = (ROOT / "docs/hypridle-bingux.conf.example").read_text()
        docs = (ROOT / "docs/locking.md").read_text()
        self.assertIn("ext-idle-notify-v1", docs)
        self.assertIn("ext-session-lock-v1", docs)
        self.assertIn("on-timeout = bingux-lock", example)
        self.assertNotIn("pgrep -x bingux-lock", example)
        self.assertNotIn("before_sleep_cmd =", example)
        self.assertNotIn("inhibit_sleep =", example)
        self.assertIn("hyprland-lock-notify-v1", docs)
        self.assertIn("rejects that request with `finished`", docs)
        self.assertIn("not installed, enabled", docs)

    def test_pam_and_unit_are_packaged_but_not_enabled(self):
        pam = (ROOT / "data/pam/bingux-lock").read_text()
        unit = (ROOT / "data/systemd/bingux-lock.service").read_text()
        target = (ROOT / "data/systemd/bingux.target").read_text()
        self.assertIn("auth include system-auth", pam)
        self.assertIn("account include system-auth", pam)
        self.assertIn("ExecStart=/usr/bin/bingux-lock", unit)
        self.assertNotIn("[Install]", unit)
        self.assertNotIn("bingux-lock.service", target)


if __name__ == "__main__":
    unittest.main()
