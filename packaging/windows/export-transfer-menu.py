#!/usr/bin/env python3
"""Write a reviewable, per-user Explorer verb; never import it."""
import argparse
import os
from pathlib import Path, PureWindowsPath
import re
import stat

MENU_KEY = r"Software\Classes\*\shell\io.github.sudosz.pira.transfer"
EXE_NAME = "pira-desktop.exe"
HANDOFF = "--transfer-explorer-file"


def executable_path(raw):
    path = PureWindowsPath(raw)
    if (
        not re.fullmatch(r"[a-zA-Z]:", path.drive)
        or not path.is_absolute()
        or path.name.lower() != EXE_NAME
        or any(
            part.endswith((".", " "))
            or any(ord(c) < 32 or c in '"%<>|?*:' for c in part)
            for part in path.parts[1:]
        )
    ):
        raise ValueError(f"Choose an absolute drive-letter path to {EXE_NAME}, without % or path aliases.")
    return path


def command_line(raw):
    return f'"{executable_path(raw)}" {HANDOFF} "%1"'


def quoted_reg_value(value):
    return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'


def build_reg(raw):
    command = quoted_reg_value(command_line(raw))
    key = "HKEY_CURRENT_USER\\" + MENU_KEY
    return (
        "Windows Registry Editor Version 5.00\r\n\r\n"
        f"[{key}]\r\n"
        '"MUIVerb"="Copy with Pira…"\r\n'
        '"MultiSelectModel"="Single"\r\n\r\n'
        f"[{key}\\command]\r\n"
        f"@={command}\r\n"
    ).encode("utf-16")


def check_installed_executable(raw):
    path = Path(executable_path(raw))
    for parent in reversed(path.parents):
        info = parent.lstat()
        if not stat.S_ISDIR(info.st_mode) or info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError("Executable path contains a non-directory or reparse point.")
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise ValueError("Executable is not a regular file.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, help=f"absolute path to the trusted {EXE_NAME}")
    parser.add_argument("--output", type=Path, required=True, help="new .reg file; never overwritten")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("Use Windows to prepare an export for a verified local executable.")
    if args.output.suffix.lower() != ".reg":
        parser.error("Choose a new output filename ending in .reg.")
    import winreg

    try:
        check_installed_executable(args.exe)
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, MENU_KEY):
                raise ValueError("The Pira Explorer verb is already registered; remove it yourself before replacing it.")
        except FileNotFoundError:
            pass
        data = build_reg(args.exe)
        with args.output.open("xb") as stream:
            stream.write(data)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print("Export created. Nothing was registered; inspect the .reg file before deciding whether to import it.")


if __name__ == "__main__":
    main()
