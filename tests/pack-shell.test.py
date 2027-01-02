#!/usr/bin/env python3
"""scripts/pack-shell.py: the manifest, what is packed, the checks on the tree and determinism.

Runs the packer as a subprocess on a small fixture tree and on the real shell/bingux.
"""

import hashlib
import io
import json
import lzma
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[1]
PACKER = REPO / "scripts/pack-shell.py"
ENTRY_FILES = {
    "desktop": "shell.qml",
    "popouts": "PopoutsShell.qml",
    "search": "SearchShell.qml",
    "switcher": "SwitcherShell.qml",
}


def write(root, relative, text, executable=False):
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    if executable:
        path.chmod(0o755)
    return path


def base_tree(root):
    """A tree with every entry point, a Theme singleton and a qmldir."""
    source = root / "base"
    for name in sorted(ENTRY_FILES.values()):
        write(source, name, f"import QtQuick\n// {name}\n")
    write(source, "Theme.qml", "pragma Singleton\nimport QtQuick\nQtObject {}\n")
    lines = ["singleton Theme 1.0 Theme.qml"]
    lines += [f"{Path(name).stem} 1.0 {name}" for name in sorted(ENTRY_FILES.values())]
    write(source, "qmldir", "\n".join(lines) + "\n")
    write(source, "helpers/run.py", "print('not packed')\n", executable=True)
    write(source, "data/schema.js", "var schema = {};\n")
    return source


def pack(*arguments, expect_ok=True):
    result = subprocess.run([sys.executable, str(PACKER), *map(str, arguments)], capture_output=True, text=True)
    if expect_ok and result.returncode != 0:
        raise AssertionError(f"packer failed: {result.stderr}")
    if not expect_ok and result.returncode == 0:
        raise AssertionError("packer succeeded but a failure was expected")
    return result


def members(archive):
    with lzma.open(archive) as stream:
        data = stream.read()
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        out = {}
        for member in tar.getmembers():
            if member.isfile():
                out[member.name] = tar.extractfile(member).read()
            else:
                out[member.name] = None
        return out


class PackShell(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="pack-shell-test-"))
        self.source = base_tree(self.root)

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def test_the_manifest_names_the_four_modes_and_helpers_are_not_packed(self):
        out = self.root / "shell.sxa"
        pack("--source", self.source, "--version", "1.2.3", out)
        entries = members(out)
        manifest = json.loads(entries["manifest.json"])
        self.assertEqual(manifest, {"format": "bingux-shell", "version": "1.2.3", "entries": ENTRY_FILES})
        self.assertIn("shell/shell.qml", entries)
        self.assertIn("shell/data/schema.js", entries)
        self.assertNotIn("shell/helpers/run.py", entries)

    def test_the_real_tree_packs_with_every_entry_point(self):
        out = self.root / "real.sxa"
        pack("--source", REPO / "shell/bingux", out)
        entries = members(out)
        for name in ENTRY_FILES.values():
            self.assertIn(f"shell/{name}", entries)

    def test_an_entry_file_must_exist(self):
        (self.source / "SearchShell.qml").unlink()
        result = pack("--source", self.source, self.root / "x.sxa", expect_ok=False)
        self.assertIn("has no SearchShell.qml for mode search", result.stderr)

    def test_qml_without_qmldir_fails(self):
        write(self.source, "newdir/Loose.qml", "import QtQuick\nItem {}\n")
        result = pack("--source", self.source, self.root / "x.sxa", expect_ok=False)
        self.assertIn("no qmldir", result.stderr)

    def test_symlinks_are_refused(self):
        (self.source / "link.qml").symlink_to("Theme.qml")
        result = pack("--source", self.source, self.root / "x.sxa", expect_ok=False)
        self.assertIn("symlinks are not packed", result.stderr)

    def test_repack_is_byte_identical(self):
        first = self.root / "one.sxa"
        second = self.root / "two.sxa"
        pack("--source", self.source, first)
        pack("--source", self.source, second)
        self.assertEqual(
            hashlib.sha256(first.read_bytes()).hexdigest(), hashlib.sha256(second.read_bytes()).hexdigest()
        )


if __name__ == "__main__":
    unittest.main()
