#!/usr/bin/env python3
"""Build a local, unsigned Pira Transfer .service; never install or register it."""
import argparse
import os
import plistlib
import subprocess
import sys
from pathlib import Path

SOURCE = Path(__file__).resolve().parent
SERVICE_ID = "io.github.sudosz.pira.transfer-service"
SERVICE_NAME = "Pira Transfer.service"
EXECUTABLE = "pira-transfer-service"


def metadata(desktop):
    return {
        "CFBundleIdentifier": SERVICE_ID,
        "CFBundleName": "Pira Transfer",
        "CFBundleExecutable": EXECUTABLE,
        "CFBundlePackageType": "APPL",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleVersion": "1",
        "LSBackgroundOnly": True,
        "PiraDesktopPath": str(desktop),
        "NSServices": [{
            "NSMenuItem": {"default": "Copy with Pira…"},
            "NSMessage": "reviewFiles",
            "NSPortName": SERVICE_ID,
            "NSSendFileTypes": ["public.item"],
            "NSRequiredContext": {"NSApplicationIdentifier": "com.apple.finder"},
        }],
    }


def desktop_path(app):
    resolved = app.resolve(strict=True)
    desktop = resolved / "Contents" / "MacOS" / "pira-desktop"
    for part in (resolved / "Contents", desktop.parent, desktop):
        if part.is_symlink():
            raise ValueError("Pira.app must use regular bundle components")
    if resolved.suffix != ".app" or not desktop.is_file() or not os.access(desktop, os.X_OK):
        raise ValueError("choose the Pira.app bundle containing an executable pira-desktop")
    with (resolved / "Contents" / "Info.plist").open("rb") as stream:
        app_info = plistlib.load(stream)
    if app_info.get("CFBundleIdentifier") != "io.github.sudosz.pira" or app_info.get(
        "CFBundleExecutable"
    ) != "pira-desktop":
        raise ValueError("this is not the expected Pira.app bundle")
    return desktop


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path, help="trusted installed Pira.app")
    parser.add_argument("--out", required=True, type=Path, help="existing scratch directory, not Library/Services")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("build this service on macOS with the Xcode Command Line Tools")
    try:
        desktop = desktop_path(args.app)
        out = args.out.resolve(strict=True)
        if not out.is_dir() or any(path.name == "Services" for path in (out, *out.parents)):
            raise ValueError("choose an existing scratch directory, not the Services directory")
        service = out / SERVICE_NAME
        service.mkdir(mode=0o700, exist_ok=False)  # Never replace an existing bundle.
        contents = service / "Contents"
        binary = contents / "MacOS" / EXECUTABLE
        binary.parent.mkdir(parents=True)
        subprocess.run(
            [
                "/usr/bin/xcrun", "clang", "-Wall", "-Wextra", "-Werror",
                "-fobjc-arc", "-framework", "AppKit",
                str(SOURCE / "main.m"), str(SOURCE / "launch.c"), "-o", str(binary),
            ],
            check=True,
        )
        with (contents / "Info.plist").open("xb") as stream:
            plistlib.dump(metadata(desktop), stream)
        subprocess.run(["/usr/bin/plutil", "-lint", str(contents / "Info.plist")], check=True)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Service was not registered: {error}\n")
    print(f"Built an unsigned, unregistered local bundle: {service}")


if __name__ == "__main__":
    main()
