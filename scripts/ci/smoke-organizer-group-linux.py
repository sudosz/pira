#!/usr/bin/env python3
"""Exercise reviewed group rename and one independently reviewed undo on private fixtures."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import signal
import stat
import subprocess
import sys
import tempfile
import time


ORIGINAL = ("گزارش.CSV", "photo.png")
PROPOSED = ("review-001.CSV", "review-002.png")
DATA = (b"alpha,42\n", b"synthetic photo bytes")


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=8, **kwargs)


def snapshot(folder, names):
    return [(path.stat().st_ino, path.stat().st_mode, path.stat().st_size,
             hashlib.sha256(path.read_bytes()).hexdigest()) for path in
            (folder / name for name in names)]


def drive(binary, stage):
    if (os.environ.get("PIRA_TEST_ORGANIZER_ROOT") != str(stage)
            or os.environ.get("XDG_RUNTIME_DIR") != str(stage / "runtime")
            or not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS")
            or os.environ.get("WAYLAND_DISPLAY")):
        raise RuntimeError("Organizer test requires its isolated X11/D-Bus session")
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    files = stage / "files"
    for directory in (stage, files):
        info = directory.lstat()
        assert stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
        assert stat.S_IMODE(info.st_mode) == 0o700
    assert set(p.name for p in files.iterdir()) == set(ORIGINAL)
    for name, data in zip(ORIGINAL, DATA):
        path = files / name
        info = path.lstat()
        assert stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
        assert info.st_nlink == 1 and info.st_size == len(data) and path.read_bytes() == data
    before = snapshot(files, ORIGINAL)
    run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
        "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
        "org.a11y.Status", "IsEnabled", "<true>")
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    with (stage / "app.log").open("w+") as log:
        app = subprocess.Popen([str(binary), "--organize", str(files), *ORIGINAL],
                               stdout=log, stderr=subprocess.STDOUT)
        try:
            def wait(fn, description):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    if app.poll() is not None:
                        raise RuntimeError("Pira exited during group smoke")
                    try:
                        if value := fn():
                            return value
                    except (GLib.Error, FileNotFoundError):
                        pass
                    time.sleep(.15)
                raise RuntimeError("Missing " + description)

            def appnode():
                for index in range(desktop.get_child_count()):
                    n = desktop.get_child_at_index(index)
                    if n and n.get_process_id() == app.pid:
                        return n
                return None

            def tree(node, depth=0):
                if node is None or depth >= 20:
                    return
                yield node
                for index in range(min(node.get_child_count(), 120)):
                    yield from tree(node.get_child_at_index(index), depth + 1)

            def find(name, role):
                return [n for n in tree(appnode())
                        if n.get_name() == name and n.get_role() == role]

            wait(appnode, "accessible Organizer")
            def windows():
                return subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(app.pid)],
                                      capture_output=True, text=True, timeout=5).stdout.splitlines()
            window, = wait(lambda: windows() if len(windows()) == 1 else None, "one private window")
            run("xdotool", "windowfocus", "--sync", window)
            geo = dict(line.split("=", 1) for line in run("xdotool", "getwindowgeometry", "--shell",
                       window, capture_output=True, text=True).stdout.splitlines() if "=" in line)
            width, height = int(geo["WIDTH"]), int(geo["HEIGHT"])

            def click(name, role=Atspi.Role.PUSH_BUTTON):
                def unique():
                    nodes = find(name, role)
                    return nodes[0] if len(nodes) == 1 else None
                n = wait(unique, name)
                # Exact accessible control; scroll only our window, then click
                # the rendered bounds (avoid blind activation of clipped controls).
                for _ in range(34):
                    rect = n.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    if rect.height > 0 and 65 <= rect.y and rect.y + rect.height <= height - 35:
                        break
                    direction = "5" if rect.y + rect.height > height - 35 else "4"
                    run("xdotool", "mousemove", "--window", window, str(width - 100),
                        str(height // 2), "click", direction)
                    time.sleep(.12)
                    n = wait(unique, name)
                else:
                    raise RuntimeError("Cannot scroll into view: " + name)
                run("xdotool", "mousemove", "--window", window, str(rect.x + rect.width // 2),
                    str(rect.y + rect.height // 2), "click", "1")
                time.sleep(.35)

            def unchanged():
                assert set(p.name for p in files.iterdir()) == set(ORIGINAL)
                assert snapshot(files, ORIGINAL) == before

            click("Picked order")
            click("Filename prefix", Atspi.Role.ENTRY)
            run("xdotool", "key", "ctrl+a")
            run("xdotool", "type", "--clearmodifiers", "review")
            click("Preview names")
            click("Review group rename")
            wait(lambda: find("Rename 2 files", Atspi.Role.PUSH_BUTTON), "explicit group approval")
            unchanged()
            click("Cancel group review")
            wait(lambda: not find("Rename 2 files", Atspi.Role.PUSH_BUTTON), "approval cleared")
            unchanged()
            click("Review group rename")
            click("Rename 2 files")
            wait(lambda: all((files / p).is_file() for p in PROPOSED), "two proposed names")
            assert not any((files / name).exists() for name in ORIGINAL)
            assert snapshot(files, PROPOSED) == before
            assert (files / ".pira-organizer").is_dir()
            click("Inspect batch receipt")
            click("Inspect receipt")
            click("Open file 1 receipt")
            click("Inspect receipt")
            click("Review undo")
            assert snapshot(files, PROPOSED) == before
            click("Confirm undo")
            wait(lambda: (files / ORIGINAL[0]).is_file(), "first original name")
            assert not (files / PROPOSED[0]).exists()
            assert not (files / ORIGINAL[1]).exists()
            assert snapshot(files, (ORIGINAL[0], PROPOSED[1])) == before
            print("Native Organizer group: cancel left files unchanged, explicit rename preserved identities and bytes, batch receipt reopened, independently reviewed first-file undo restored only that name.")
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
    with tempfile.TemporaryDirectory(prefix="pira-group-smoke-", dir=os.getcwd()) as scratch:
        stage = Path(scratch).resolve()
        env = os.environ.copy()
        for key in ("DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS"):
            env.pop(key, None)
        for key, folder in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"),
                            ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"),
                            ("XDG_STATE_HOME", "state"), ("XDG_RUNTIME_DIR", "runtime")):
            (stage / folder).mkdir(mode=0o700)
            env[key] = str(stage / folder)
        config = stage / "config" / "pira"
        config.mkdir(mode=0o700)
        (config / "appearance.json").write_text('{"theme_mode":"light","motion":false}')
        (config / "skip-intro").touch()
        files = stage / "files"
        files.mkdir(mode=0o700)
        for name, data in zip(ORIGINAL, DATA):
            (files / name).write_bytes(data)
        env.update(GSETTINGS_BACKEND="memory", LIBGL_ALWAYS_SOFTWARE="1",
                   PIRA_TEST_ORGANIZER_ROOT=str(stage))
        command = ["dbus-run-session", "--", "xvfb-run", "-a", "-s",
                   "-screen 0 1280x960x24 -nolisten tcp", sys.executable,
                   str(Path(__file__).resolve()), str(binary), "--inside", str(stage)]
        with subprocess.Popen(command, env=env, start_new_session=True) as process:
            try:
                code = process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError("Private group smoke exceeded 120 seconds") from None
            if code:
                raise subprocess.CalledProcessError(code, command)


if __name__ == "__main__":
    main()
