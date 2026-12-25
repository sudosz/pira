#!/usr/bin/env python3
"""Exercise a single explicitly reviewed duplicate Trash operation in a private X11 session."""
import argparse
import os
from pathlib import Path
import re
import signal
import stat
import subprocess
import sys
import tempfile
import time

PAYLOAD = b"pira synthetic duplicate fixture\n" * 128


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=8, **kwargs)


def drive(binary, stage):
    if (os.environ.get("PIRA_DUPLICATE_SMOKE_ROOT") != str(stage)
            or os.environ.get("HOME") != str(stage / "home")
            or os.environ.get("XDG_DATA_HOME") != str(stage / "data")
            or os.environ.get("XDG_RUNTIME_DIR") != str(stage / "runtime")
            or not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS")
            or os.environ.get("WAYLAND_DISPLAY")):
        raise RuntimeError("Duplicate test requires its isolated X11/D-Bus session")
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    files = stage / "files"
    for folder in (stage, files, stage / "home", stage / "data"):
        info = folder.lstat()
        assert stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
        assert stat.S_IMODE(info.st_mode) == 0o700
    keep, remove = (files / name for name in ("keep.txt", "remove.txt"))
    for path in (keep, remove):
        info = path.lstat()
        assert stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
        assert info.st_nlink == 1 and path.read_bytes() == PAYLOAD
    original = (keep.stat().st_ino, remove.stat().st_ino)
    assert original[0] != original[1]
    run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
        "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
        "org.a11y.Status", "IsEnabled", "<true>")
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    with (stage / "app.log").open("w+") as log:
        app = subprocess.Popen([str(binary), str(files)], stdout=log, stderr=subprocess.STDOUT)
        try:
            def wait(fn, description):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    if app.poll() is not None:
                        raise RuntimeError("Pira exited during duplicate smoke")
                    try:
                        if value := fn():
                            return value
                    except (GLib.Error, FileNotFoundError):
                        pass
                    time.sleep(.12)
                raise RuntimeError("Missing " + description)

            def appnode():
                for index in range(desktop.get_child_count()):
                    node = desktop.get_child_at_index(index)
                    if node and node.get_process_id() == app.pid:
                        return node
                return None

            def tree(node, depth=0):
                if node is None or depth >= 20:
                    return
                yield node
                for index in range(min(node.get_child_count(), 120)):
                    yield from tree(node.get_child_at_index(index), depth + 1)

            def find(name, role=None, under=None):
                found = [n for n in tree(under if under is not None else appnode())
                         if (n.get_name() or "") == name and (role is None or n.get_role() == role)]
                return found[0] if len(found) == 1 else None

            def dialog():
                nodes = [n for n in tree(appnode()) if n.get_role() == Atspi.Role.DIALOG
                         and "to Trash?" in (n.get_name() or "")]
                return nodes[0] if len(nodes) == 1 else None

            def windows():
                return subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(app.pid), "--name", "^Pira$"],
                                      capture_output=True, text=True, timeout=5).stdout.splitlines()

            wait(appnode, "accessible Pira")
            window, = wait(lambda: windows() if len(windows()) == 1 else None, "private mapped Pira window")
            run("xdotool", "windowfocus", "--sync", window)
            geometry = dict(line.split("=", 1) for line in run("xdotool", "getwindowgeometry", "--shell",
                           window, capture_output=True, text=True).stdout.splitlines() if "=" in line)
            width, height = int(geometry["WIDTH"]), int(geometry["HEIGHT"])

            def click(name, role=Atspi.Role.PUSH_BUTTON, modal=False):
                def one():
                    return find(name, role, dialog() if modal else None)
                node = wait(one, name)
                for _ in range(35):
                    rect = node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    if rect.width > 0 and rect.height > 0 and 0 <= rect.y and rect.y + rect.height <= height - 25:
                        break
                    direction = "5" if rect.y + rect.height > height - 25 else "4"
                    run("xdotool", "mousemove", "--window", window, str(width - 100),
                        str(height // 2), "click", direction)
                    time.sleep(.12)
                    node = wait(one, name)
                else:
                    raise RuntimeError("Cannot scroll control into view: " + name)
                run("xdotool", "mousemove", "--window", window, str(rect.x + rect.width // 2),
                    str(rect.y + rect.height // 2), "click", "1")
                time.sleep(.25)

            def unchanged():
                assert keep.read_bytes() == remove.read_bytes() == PAYLOAD
                assert (keep.stat().st_ino, remove.stat().st_ino) == original

            # Navigate from the actual folder scan, not a test-only app route.
            click("Duplicates", role=None)
            click("Find duplicate files")
            click("Open candidate group 1")
            # Path-bearing accessible names deliberately isolate bidirectional
            # text. A keeper is a toggled Button in AccessKit, hence a native
            # AT-SPI toggle button, not a push button.
            click("Set keeper: \u2066keep.txt\u2069", role=Atspi.Role.TOGGLE_BUTTON)
            click("Move to Trash: \u2066remove.txt\u2069")
            confirm = wait(dialog, "explicit candidate Trash dialog")
            assert "remove.txt" in confirm.get_name()
            wait(lambda: find(f"Keep this copy: \u2066{keep}\u2069", under=dialog()),
                 "exact full keeper path accessible")
            wait(lambda: find(f"File path: \u2066{remove}\u2069", under=dialog()),
                 "exact full candidate path accessible")
            unchanged()
            click("Cancel", modal=True)
            wait(lambda: not dialog(), "cancel cleared review")
            unchanged()
            click("Move to Trash: \u2066remove.txt\u2069")
            wait(dialog, "second independent review")
            click("Move to Trash", modal=True)
            wait(lambda: not remove.exists(), "only selected candidate moved")
            assert keep.is_file() and keep.stat().st_ino == original[0] and keep.read_bytes() == PAYLOAD
            trash = stage / "data" / "Trash" / "files"
            moved = [p for p in trash.iterdir() if p.is_file()]
            assert len(moved) == 1 and moved[0].stat().st_ino == original[1]
            assert moved[0].read_bytes() == PAYLOAD
            print("Native Duplicate: cancel preserved both; explicit confirm moved only the candidate into private system Trash, preserving keeper and content.")
        except BaseException:
            log.seek(0)
            print(log.read()[-3000:], file=sys.stderr)
            raise
        finally:
            app.terminate()
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app.kill()
                app.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--inside", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    if args.inside:
        drive(binary, args.inside.resolve(strict=True))
        return
    with tempfile.TemporaryDirectory(prefix="pira-dupes-smoke-", dir=os.getcwd()) as scratch:
        stage = Path(scratch).resolve()
        env = os.environ.copy()
        for key in ("DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS", "HYPRLAND_INSTANCE_SIGNATURE"):
            env.pop(key, None)
        for key, folder in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"),
                            ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"),
                            ("XDG_STATE_HOME", "state"), ("XDG_RUNTIME_DIR", "runtime")):
            (stage / folder).mkdir(mode=0o700)
            env[key] = str(stage / folder)
        # Production deliberately requires an existing same-volume Home Trash.
        # Provide only private, empty fixture folders; never initialize real Trash.
        for folder in (stage / "data" / "Trash", stage / "data" / "Trash" / "files", stage / "data" / "Trash" / "info"):
            folder.mkdir(mode=0o700)
        config = stage / "config" / "pira"
        config.mkdir(mode=0o700)
        (config / "appearance.json").write_text('{"theme_mode":"dark","motion":false}')
        (config / "skip-intro").touch()
        files = stage / "files"
        files.mkdir(mode=0o700)
        for name in ("keep.txt", "remove.txt"):
            (files / name).write_bytes(PAYLOAD)
        env.update(GSETTINGS_BACKEND="memory", LIBGL_ALWAYS_SOFTWARE="1", GIO_USE_VFS="local",
                   GVFS_DISABLE_FUSE="1", PIRA_DUPLICATE_SMOKE_ROOT=str(stage))
        command = ["dbus-run-session", "--", "xvfb-run", "-a", "-s",
                   "-screen 0 1280x960x24 -nolisten tcp", sys.executable,
                   str(Path(__file__).resolve()), str(binary), "--inside", str(stage)]
        with subprocess.Popen(command, env=env, start_new_session=True) as process:
            try:
                code = process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError("Private duplicate smoke exceeded 120 seconds") from None
            if code:
                raise subprocess.CalledProcessError(code, command)


if __name__ == "__main__":
    main()
