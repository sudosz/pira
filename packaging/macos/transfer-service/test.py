#!/usr/bin/env python3
"""Portable static plist and native argv handoff tests (does not open Finder)."""
import importlib.util
import plistlib
import subprocess
import sys
import tempfile
from pathlib import Path

source = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("finder_service_builder", source / "build.py")
assert spec.loader is not None
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)
with tempfile.TemporaryDirectory() as scratch:
    root = Path(scratch)
    app = root / "Pira and تیم.app"
    desktop = app / "Contents" / "MacOS" / "pira-desktop"
    desktop.parent.mkdir(parents=True)
    desktop.touch(mode=0o700)
    with (app / "Contents" / "Info.plist").open("xb") as stream:
        plistlib.dump({"CFBundleIdentifier": "io.github.sudosz.pira", "CFBundleExecutable": "pira-desktop"}, stream)
    # macOS can expose its temporary directory through /var -> /private/var.
    # The builder records the canonical executable, not the spelling of --app.
    canonical_desktop = desktop.resolve(strict=True)
    assert builder.desktop_path(app) == canonical_desktop
    info = plistlib.loads(plistlib.dumps(builder.metadata(canonical_desktop)))
    assert info["PiraDesktopPath"] == str(canonical_desktop)
    entry, = info["NSServices"]
    assert entry["NSPortName"] == info["CFBundleIdentifier"]
    assert entry["NSMessage"] == "reviewFiles"
    assert entry["NSSendFileTypes"] == ["public.item"]
    assert entry["NSRequiredContext"] == {"NSApplicationIdentifier": "com.apple.finder"}
    assert "NSKeyEquivalent" not in entry and "NSReturnTypes" not in entry
    if sys.platform == "darwin":
        # Compile and plist-lint the actual provider, never register or start it.
        subprocess.run([sys.executable, "-B", source / "build.py", "--app", app, "--out", root], check=True)
        installed = root / builder.SERVICE_NAME / "Contents"
        assert (installed / "MacOS" / builder.EXECUTABLE).stat().st_size > 0
        with (installed / "Info.plist").open("rb") as stream:
            assert plistlib.load(stream) == info
    desktop.unlink()
    desktop.symlink_to("/bin/true")
    try:
        builder.desktop_path(app)
    except ValueError:
        pass
    else:
        raise AssertionError("symlinked app executable was accepted")
    fixture = root / "test-argv"
    subprocess.run(
        ["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", source / "launch.c", source / "test-launch.c", "-o", fixture],
        check=True,
    )
    subprocess.run([fixture, fixture], check=True)
print("Staged Services metadata and configured bundle validation passed.")
