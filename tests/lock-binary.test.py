#!/usr/bin/env python3
"""scripts/check-lock-binary.py: what the installed `bingux-lock` must and must not be."""

import importlib.util
import os
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("check_lock_binary", ROOT / "scripts/check-lock-binary.py")
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)

ELF = b"\x7fELF\x02\x01\x01" + b"\0" * 9
PROGRAM = ELF + b"ext_session_lock_manager_v1\0" + b"BINGUX_SOFTWARE_RENDERING\0"


class CheckLockBinaryTest(unittest.TestCase):
    def check(self, content=None, link=None):
        with tempfile.TemporaryDirectory() as name:
            path = Path(name) / "bingux-lock"
            if link is not None:
                os.symlink(link, path)
            elif content is not None:
                path.write_bytes(content)
            return check.problems(path)

    def test_the_lock_program_passes(self):
        self.assertEqual(self.check(PROGRAM), [])

    def test_a_test_build_is_refused_for_its_pam_directory(self):
        found = self.check(PROGRAM + b"BINGUX_LOCK_TEST_PAM_DIR\0")
        self.assertEqual(len(found), 1)
        self.assertIn("test-pam-dir", found[0])

    def test_a_test_build_is_refused_for_its_frame_directory(self):
        found = self.check(PROGRAM + b"BINGUX_LOCK_TEST_FRAME_DIR\0")
        self.assertEqual(len(found), 1)
        self.assertIn("test-pam-dir", found[0])

    def test_the_quickshell_runtime_is_refused(self):
        self.assertTrue(self.check(os.fsencode("bingux-shell"), link="bingux-shell"))
        runtime = ELF + b"QML_IMPORT_PATH\0LockShell.qml\0"
        found = self.check(runtime)
        self.assertTrue(any("not the lock program" in sentence for sentence in found), found)

    def test_a_program_that_does_not_speak_the_lock_protocol_is_refused(self):
        self.assertTrue(self.check(ELF + b"hello\0"))

    def test_a_script_or_a_missing_file_is_refused(self):
        self.assertTrue(self.check(b"#!/bin/sh\nexec bingux-shell lock\n"))
        self.assertTrue(self.check(None))


if __name__ == "__main__":
    unittest.main()
