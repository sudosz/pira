#!/usr/bin/env python3
"""Check optional launcher transport without installing or starting Pira."""

import configparser
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
MENUS = ROOT / "packaging/linux/file-managers"

# Exercise argv boundaries, not a shell evaluation. Linux paths need not be UTF-8.
NAMES = (
    b"two words",
    b'quotes \'" and slash \\',
    b"-flag-like",
    b"literal $ & ; % name",
    b"line\nbreak",
    "گزارش فارسی".encode(),
    b"not-utf8-\xff",
)


class TransferMenus(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory(prefix="pira-transfer-menu-test-")
        self.addCleanup(directory.cleanup)
        self.root = pathlib.Path(directory.name)
        launcher = self.root / "pira-desktop"
        launcher.write_text(
            f"#!{sys.executable}\n"
            "import json, os, sys\n"
            "with open(os.environ['PIRA_ARGV_CAPTURE'], 'x') as out:\n"
            "    json.dump([os.fsencode(arg).hex() for arg in sys.argv[1:]], out)\n",
            encoding="utf-8",
        )
        launcher.chmod(0o700)
        self.record = self.root / "argv.json"
        self.env = {
            **{
                key: value
                for key, value in os.environ.items()
                if key not in {"DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR"}
            },
            "PATH": str(self.root),
            "HOME": str(self.root),
            "PIRA_ARGV_CAPTURE": str(self.record),
            "DBUS_SESSION_BUS_ADDRESS": "unix:path=" + str(self.root / "no-session-bus"),
        }

    def assert_argv(self, sources):
        with self.record.open(encoding="utf-8") as stream:
            actual = [bytes.fromhex(arg) for arg in json.load(stream)]
        self.assertEqual(actual, [b"--transfer", *sources])

    def dolphin_action(self):
        menu = configparser.ConfigParser(interpolation=None)
        menu.optionxform = str
        with (MENUS / "io.github.sudosz.pira.transfer.desktop").open(encoding="utf-8") as stream:
            menu.read_file(stream)

        entry = menu["Desktop Entry"]
        self.assertEqual(entry["Type"], "Service")
        self.assertEqual(entry["X-KDE-Protocol"], "file")
        self.assertEqual(entry["MimeType"], "application/octet-stream;inode/directory;")
        self.assertEqual(entry["Actions"], "PiraTransfer;")
        action = menu["Desktop Action PiraTransfer"]
        self.assertEqual(action["Exec"], "pira-desktop --transfer %F")
        return action["Exec"]

    def test_dolphin_service_contract(self):
        self.dolphin_action()

    @unittest.skipUnless(shutil.which("gio"), "GIO not installed")
    def test_freedesktop_expansion_passes_one_argument_per_file(self):
        # GIO can exercise the same freedesktop Exec syntax, not Dolphin's
        # service-menu registration; convert only the fixture to Application.
        fixture = self.root / "pira-argv-fixture.desktop"
        fixture.write_text(
            "[Desktop Entry]\nType=Application\nName=Pira fake launcher\n"
            f"Exec={self.dolphin_action()}\n",
            encoding="utf-8",
        )
        sources = [os.fsencode(self.root) + b"/" + name for name in NAMES]
        for source in sources:
            with open(source, "xb"):
                pass
        folder = os.fsencode(self.root) + b"/mixed folder"
        os.mkdir(folder)
        sources.append(folder)
        subprocess.run(
            [shutil.which("gio"), "launch", str(fixture), *sources],
            env=self.env,
            check=True,
            timeout=10,
        )
        # The desktop launcher starts the child asynchronously.
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            if self.record.exists() and self.record.read_bytes().endswith(b"]"):
                break
            time.sleep(0.01)
        self.assert_argv(sources)

    def test_nautilus_preserves_local_selection_bytes(self):
        script = MENUS / "nautilus-copy-with-pira"
        absolute = os.fsencode(self.root) + b"/an absolute file"
        subprocess.run(
            ["/bin/sh", str(script), *NAMES, absolute],
            cwd=self.root,
            env={**self.env, "NAUTILUS_SCRIPT_SELECTED_FILE_PATHS": "/ignored\n"},
            check=True,
            timeout=10,
        )
        self.assert_argv([os.fsencode(self.root) + b"/" + name for name in NAMES] + [absolute])

    def test_nautilus_does_not_launch_for_empty_selection(self):
        subprocess.run(
            ["/bin/sh", str(MENUS / "nautilus-copy-with-pira")],
            cwd=self.root,
            env={**self.env, "NAUTILUS_SCRIPT_SELECTED_FILE_PATHS": "/ignored\n"},
            check=True,
            timeout=10,
        )
        self.assertFalse(self.record.exists())


if __name__ == "__main__":
    unittest.main()
