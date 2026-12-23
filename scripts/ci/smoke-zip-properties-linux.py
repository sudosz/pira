#!/usr/bin/env python3
"""Explicit indexed ZIP Properties preview on a private synthetic archive."""
import argparse
import hashlib
import importlib.util
import os
from pathlib import Path
import re
import signal
import stat
import struct
import subprocess
import sys
import tempfile
import time
import zlib


def fixture():
    members = [
        ("گزارش.txt".encode(), 1 << 11, b"abcd"),
        (b"../escape", 0, b"abc"),
        (b"same", 0, b"ab"),
        (b"same", 0, b"ab"),
        (b"legacy-\xff", 0, b"xyz"),
        (b"last.txt", 0, b"z"),
    ]
    body = bytearray()
    central = bytearray()
    for name, flags, payload in members:
        offset = len(body)
        crc = zlib.crc32(payload)
        n = len(payload)
        body += struct.pack("<4s5H3I2H", b"PK\x03\x04", 20, flags, 0, 0, 0,
                            crc, n, n, len(name), 0)
        body += name + payload
        central += struct.pack("<4s6H3I5H2I", b"PK\x01\x02", 0x0314, 20, flags, 0, 0, 0,
                               crc, n, n, len(name), 0, 0, 0, 0,
                               (stat.S_IFREG | 0o644) << 16, offset)
        central += name
    end = struct.pack("<4s4H2IH", b"PK\x05\x06", 0, 0, len(members), len(members),
                      len(central), len(body), 0)
    return bytes(body + central + end)


def stamp(path):
    info = path.lstat()
    return (info.st_dev, info.st_ino, info.st_mode, info.st_nlink, info.st_size,
            info.st_atime_ns, info.st_mtime_ns, info.st_ctime_ns)


def prepare(path):
    assert path.read_bytes() == fixture()
    assert path.is_file() and not path.is_symlink()
    os.utime(path, ns=(978307200000000000, path.stat().st_mtime_ns))
    return stamp(path), hashlib.sha256(fixture()).hexdigest()


def unchanged(path, before, final=False):
    assert {p.name for p in path.parent.iterdir()} == {path.name}
    assert stamp(path) == before[0], "ZIP file metadata changed"
    if final:
        assert hashlib.sha256(path.read_bytes()).hexdigest() == before[1], "ZIP bytes changed"


def read_watcher():
    # Exact existing private fixture watcher; importing it does not run that smoke.
    sys.dont_write_bytecode = True
    source = Path(__file__).with_name("smoke-app-inventory-linux.py")
    spec = importlib.util.spec_from_file_location("private_fixture_watch", source)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.Reads


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=8, **kwargs)


def drive(binary, stage):
    if (os.environ.get("PIRA_TEST_ZIP_PROPERTIES_ROOT") != str(stage)
            or os.environ.get("HOME") != str(stage / "home")
            or os.environ.get("XDG_CONFIG_HOME") != str(stage / "config")
            or os.environ.get("XDG_RUNTIME_DIR") != str(stage / "runtime")
            or not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS")
            or os.environ.get("WAYLAND_DISPLAY")):
        raise RuntimeError("ZIP Properties smoke requires its isolated X11/D-Bus session")
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    info = stage.lstat()
    assert stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
    assert stat.S_IMODE(info.st_mode) == 0o700
    archive = stage / "files/sample.zip"
    before = prepare(archive)
    run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
        "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
        "org.a11y.Status", "IsEnabled", "<true>")
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    with read_watcher()([archive]) as reads, (stage / "app.log").open("w+") as log:
        app = subprocess.Popen([str(binary), str(archive.parent)], stdout=log, stderr=subprocess.STDOUT)
        try:
            def wait(fn, description):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    if app.poll() is not None:
                        raise RuntimeError("Pira exited during ZIP Properties smoke")
                    try:
                        if value := fn():
                            return value
                    except (GLib.Error, FileNotFoundError):
                        pass
                    time.sleep(.15)
                raise RuntimeError("Missing " + description)

            def appnode():
                for i in range(desktop.get_child_count()):
                    node = desktop.get_child_at_index(i)
                    if node and node.get_process_id() == app.pid:
                        return node
                return None

            def tree(node, depth=0):
                if node is None or depth >= 20:
                    return
                yield node
                for i in range(min(node.get_child_count(), 120)):
                    yield from tree(node.get_child_at_index(i), depth + 1)

            def find(name, role=None, under=None):
                return [n for n in tree(under if under is not None else appnode())
                        if n.get_name() == name and (role is None or n.get_role() == role)]

            def dialog():
                nodes = find("File properties", Atspi.Role.DIALOG)
                return nodes[0] if len(nodes) == 1 else None

            def names():
                node = dialog()
                return [(n.get_name() or "").translate({0x2066: None, 0x2069: None})
                        for n in tree(node)] if node else []

            wait(appnode, "accessible Pira")
            def windows():
                return subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(app.pid)],
                                      capture_output=True, text=True, timeout=5).stdout.splitlines()
            window, = wait(lambda: windows() if len(windows()) == 1 else None, "one private mapped window")
            run("xdotool", "windowfocus", "--sync", window)
            run("xdotool", "windowsize", "--sync", window, "1160", "850")
            geo = dict(line.split("=", 1) for line in run("xdotool", "getwindowgeometry", "--shell",
                       window, capture_output=True, text=True).stdout.splitlines() if "=" in line)
            width, height = int(geo["WIDTH"]), int(geo["HEIGHT"])

            def click(name, *, modal=False):
                def unique():
                    root = dialog() if modal else None
                    if modal and root is None:
                        return None
                    nodes = find(name, Atspi.Role.PUSH_BUTTON, root)
                    if len(nodes) != 1:
                        return None
                    rect = nodes[0].get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    return rect
                rect = wait(unique, name)
                for _ in range(36):
                    if rect.width > 0 and rect.height > 0 and 36 <= rect.y and rect.y + rect.height <= height - 20:
                        break
                    direction = "5" if rect.y + rect.height > height - 20 else "4"
                    x = width // 2 if modal else width - 100
                    run("xdotool", "mousemove", "--window", window, str(x), str(height // 2),
                        "click", direction)
                    time.sleep(.12)
                    rect = wait(unique, name)
                else:
                    raise RuntimeError("Cannot bring control into view: " + name)
                run("xdotool", "mousemove", "--window", window, str(rect.x + rect.width // 2),
                    str(rect.y + rect.height // 2), "click", "1")
                time.sleep(.25)

            def focused(name):
                node = dialog()
                if not node:
                    return False
                return any(n.get_state_set().contains(Atspi.StateType.FOCUSED)
                           for n in find(name, Atspi.Role.PUSH_BUTTON, node))

            def expected_row(index, name, n, concerns):
                return (f"Member {index} · {name} · Regular-file hint · {n} compressed bytes · "
                        f"{n} uncompressed bytes · method 0 · Encryption flag not set · {concerns}")

            first = [
                expected_row(1, "گزارش.txt", 4, "No flags in this metadata"),
                expected_row(2, "../escape", 3, "Parent traversal · Unsafe portable path"),
                expected_row(3, "same", 2, "Duplicate exact name · Possible portable name collision"),
                expected_row(4, "same", 2, "Duplicate exact name · Possible portable name collision"),
            ]
            second = [
                expected_row(5, "Raw name hex: 6c65676163792dff", 3, "Unknown name encoding"),
                expected_row(6, "last.txt", 1, "No flags in this metadata"),
            ]
            summary = "6 declared members · 15 compressed bytes · 15 uncompressed bytes · 4 with metadata flags"

            def page(page_names, not_names, page_status):
                current = names()
                return (current.count(summary) == 1 and current.count(page_status) == 1
                        and all(current.count(n) == 1 for n in page_names)
                        and all(n not in current for n in not_names))

            def idle():
                node = dialog()
                return (node and len(find("Inspect ZIP metadata", Atspi.Role.PUSH_BUTTON, node)) == 1
                        and all(n not in names() for n in [summary,*first,*second]))

            wait(lambda: find("Rescan", Atspi.Role.PUSH_BUTTON), "completed indexed scan")
            click("Files")
            click("File properties")
            wait(idle, "ZIP Properties without automatic archive metadata read")
            assert reads.drain() == set(), "Scan/Properties opened ZIP member content or metadata before explicit action"
            unchanged(archive, before)

            click("Inspect ZIP metadata", modal=True)
            wait(lambda: page(first,second,"Members 1–4 of 6"), "exact first page of archive metadata")
            assert reads.drain() == {archive}, "Explicit archive inspection did not read selected archive"
            unchanged(archive, before)
            # Inspect returns focus to Close; reverse-tab traverses the two
            # checksum controls and then the archive page action. Then real
            # pointer activation proves pagination.
            wait(lambda: focused("Close"), "Close retains focus after explicit inspection")
            for name in ("Calculate BLAKE3", "Calculate SHA-256", "Next members"):
                run("xdotool", "key", "shift+Tab")
                wait(lambda: focused(name), "keyboard reaches " + name)
            click("Next members", modal=True)
            wait(lambda: page(second,first,"Members 5–6 of 6"), "exact second page including raw hex")
            wait(lambda: focused("Previous members"), "focus moves to available page action")
            assert reads.drain() == set(), "Changing page reread the archive"
            click("Previous members", modal=True)
            wait(lambda: page(first,second,"Members 1–4 of 6"), "return to first page")
            assert reads.drain() == set()
            run("xdotool", "key", "Escape")
            wait(lambda: not dialog(), "dismissed ZIP Properties")
            click("File properties")
            wait(idle, "new Properties discards previous archive results")
            assert reads.drain() == set(), "Reopening Properties reread the archive"
            unchanged(archive, before, final=True)
            print("Native ZIP Properties: explicit-only archive read, exact declared bytes and flags, "
                  "two pages including raw hex, keyboard focus cycle, no reread on page/reopen, "
                  "archive metadata and bytes unchanged.")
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
    with tempfile.TemporaryDirectory(prefix="pira-zip-properties-smoke-", dir=os.getcwd()) as scratch:
        stage = Path(scratch).resolve()
        env = os.environ.copy()
        for key in ("DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS"):
            env.pop(key,None)
        for key,folder in (("HOME","home"),("XDG_CONFIG_HOME","config"),("XDG_DATA_HOME","data"),
                           ("XDG_CACHE_HOME","cache"),("XDG_STATE_HOME","state"),("XDG_RUNTIME_DIR","runtime")):
            (stage/folder).mkdir(mode=0o700)
            env[key]=str(stage/folder)
        config=stage/"config/pira"
        config.mkdir(mode=0o700)
        (config/"appearance.json").write_text('{"theme_mode":"light","motion":false}')
        (config/"skip-intro").touch()
        (stage/"files").mkdir(mode=0o700)
        (stage/"files/sample.zip").write_bytes(fixture())
        env.update(GSETTINGS_BACKEND="memory",LIBGL_ALWAYS_SOFTWARE="1",PIRA_TEST_ZIP_PROPERTIES_ROOT=str(stage))
        command=["dbus-run-session","--","xvfb-run","-a","-s","-screen 0 1280x960x24 -nolisten tcp",
                 sys.executable,str(Path(__file__).resolve()),str(binary),"--inside",str(stage)]
        with subprocess.Popen(command,env=env,start_new_session=True) as process:
            try:
                code=process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid,signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError("Private ZIP Properties smoke exceeded 120 seconds") from None
            if code:
                raise subprocess.CalledProcessError(code,command)


if __name__=="__main__":
    main()
