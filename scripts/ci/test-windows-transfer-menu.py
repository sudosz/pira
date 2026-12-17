#!/usr/bin/env python3
"""Exercise a single-file Explorer handoff without importing a registry key."""
import ctypes
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
MODULE = ROOT / "packaging/windows/export-transfer-menu.py"
spec = importlib.util.spec_from_file_location("pira_explorer_export", MODULE)
export = importlib.util.module_from_spec(spec)
spec.loader.exec_module(export)
EXE = r"C:\درایو & ابزار (local)\pira-desktop.exe"
NAMES = (
    "گزارش فارسی.txt",
    "literal %1 & $ ; (notes).txt",
    "spaces-and-a-signed-looking -name.txt",
)
DESKTOP = sys.argv.pop(1) if len(sys.argv) == 2 else None


class ExplorerTransfer(unittest.TestCase):
    def test_exact_static_verb(self):
        key = r"HKEY_CURRENT_USER\Software\Classes\*\shell\io.github.sudosz.pira.transfer"
        self.assertEqual(
            export.build_reg(EXE).decode("utf-16").splitlines(),
            [
                "Windows Registry Editor Version 5.00",
                "",
                f"[{key}]",
                '"MUIVerb"="Copy with Pira…"',
                '"MultiSelectModel"="Single"',
                "",
                f"[{key}\\command]",
                '@="\\"C:\\\\درایو & ابزار (local)\\\\pira-desktop.exe\\" --transfer-explorer-file \\"%1\\""',
            ],
        )
        self.assertEqual(export.command_line(EXE).count("%1"), 1)

    def test_rejects_ambiguous_executable_paths(self):
        for executable in (
            r"..\pira-desktop.exe",
            r"C:pira-desktop.exe",
            r"\\server\share\pira-desktop.exe",
            r"\\?\C:\pira-desktop.exe",
            r"C:\bad %1 path\pira-desktop.exe",
            'C:\\bad" path\\pira-desktop.exe',
            'C:\\bad\r\npath\\pira-desktop.exe',
            r"C:\foo\..\pira-desktop.exe",
            r"C:\foo.\pira-desktop.exe",
            r"C:\pira.exe",
        ):
            with self.subTest(executable=executable):
                with self.assertRaises(ValueError):
                    export.build_reg(executable)

    @unittest.skipUnless(os.name == "nt", "uses the native Windows command-line parser")
    def test_windows_parser_preserves_literal_native_selection(self):
        parse = ctypes.WinDLL("shell32", use_last_error=True).CommandLineToArgvW
        parse.argtypes = [ctypes.c_wchar_p, ctypes.POINTER(ctypes.c_int)]
        parse.restype = ctypes.POINTER(ctypes.c_wchar_p)
        free = ctypes.WinDLL("kernel32", use_last_error=True).LocalFree
        free.argtypes = [ctypes.c_void_p]
        free.restype = ctypes.c_void_p
        for name in NAMES:
            selected = "D:\\Source folder\\" + name
            # Substitute the single quoted Explorer slot, not a command shell.
            command = export.command_line(EXE).replace("%1", selected, 1)
            argc = ctypes.c_int()
            argv = parse(command, ctypes.byref(argc))
            self.assertTrue(argv, f"CommandLineToArgvW: {ctypes.get_last_error()}")
            try:
                self.assertEqual(argv[:argc.value], [EXE, export.HANDOFF, selected])
            finally:
                free(argv)

    @unittest.skipUnless(os.name == "nt" and DESKTOP, "needs an extracted Windows desktop binary")
    def test_export_does_not_register_or_overwrite(self):
        import winreg

        with self.assertRaises(FileNotFoundError):
            winreg.OpenKey(winreg.HKEY_CURRENT_USER, export.MENU_KEY)
        with tempfile.TemporaryDirectory(prefix="pira-menu-fixture-") as directory:
            output = Path(directory) / "unregistered-pira.reg"
            argv = [sys.executable, "-B", str(MODULE), "--exe", DESKTOP, "--output", str(output)]
            subprocess.run(argv, check=True, capture_output=True, timeout=10)
            self.assertEqual(output.read_bytes(), export.build_reg(DESKTOP))
            output.write_bytes(b"original")
            result = subprocess.run(argv, check=False, capture_output=True, timeout=10)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertEqual(output.read_bytes(), b"original")
        with self.assertRaises(FileNotFoundError):
            winreg.OpenKey(winreg.HKEY_CURRENT_USER, export.MENU_KEY)

    @unittest.skipUnless(os.name == "nt" and DESKTOP, "needs an extracted Windows desktop binary")
    def test_packaged_entrypoint_rejects_unsafe_or_ambiguous_argv(self):
        for sources in ([], ["relative.txt"], [r"\\invalid\share\file.txt"], ["one", "two"]):
            result = subprocess.run(
                [DESKTOP, export.HANDOFF, *sources],
                capture_output=True,
                timeout=10,
                check=False,
            )
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn(b"requires a single existing Explorer file", result.stderr)


if __name__ == "__main__":
    unittest.main()
