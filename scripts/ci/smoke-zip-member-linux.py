#!/usr/bin/env python3
"""Explicit two-step selected ZIP member CRC32 check on a private synthetic archive."""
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


MEMBERS = [
    ("stored.txt", 0, b"abc", None),
    ("deflate.txt", 8, b"native deflate fixture" * 15, None),
    ("mismatch.txt", 0, b"xyz", zlib.crc32(b"abc")),
    ("cancel.txt", 0, b"cancel", None),
    ("stale.txt", 0, b"stale", None),
]


def fixture():
    body = bytearray()
    central = bytearray()
    for name, method, payload, override in MEMBERS:
        name = name.encode()
        flags = 1 << 11
        offset = len(body)
        crc = zlib.crc32(payload) if override is None else override
        if method == 8:
            encoder = zlib.compressobj(wbits=-15)
            compressed = encoder.compress(payload) + encoder.flush()
        else:
            compressed = payload
        c, n = len(compressed), len(payload)
        body += struct.pack("<4s5H3I2H", b"PK\x03\x04", 20, flags, method, 0, 0,
                            crc, c, n, len(name), 0)
        body += name + compressed
        central += struct.pack("<4s6H3I5H2I", b"PK\x01\x02", 0x0314, 20, flags, method, 0, 0,
                               crc, c, n, len(name), 0, 0, 0, 0,
                               (stat.S_IFREG | 0o644) << 16, offset)
        central += name
    end = struct.pack("<4s4H2IH", b"PK\x05\x06", 0, 0, len(MEMBERS), len(MEMBERS),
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
    if (os.environ.get("PIRA_TEST_ZIP_MEMBER_ROOT") != str(stage)
            or os.environ.get("HOME") != str(stage / "home")
            or os.environ.get("XDG_CONFIG_HOME") != str(stage / "config")
            or os.environ.get("XDG_RUNTIME_DIR") != str(stage / "runtime")
            or not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS")
            or os.environ.get("WAYLAND_DISPLAY")):
        raise RuntimeError("ZIP member smoke requires its isolated X11/D-Bus session")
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
                        raise RuntimeError("Pira exited during ZIP member smoke")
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

            def review_name(index):
                return f"Review CRC32 for member {index+1}: {MEMBERS[index][0]}"

            def expected_crc(index):
                _, _, payload, override = MEMBERS[index]
                return f"{zlib.crc32(payload) if override is None else override:08x}"

            def ready(index):
                node = dialog()
                if not node:
                    return False
                return (f"Review ready · expected CRC32 {expected_crc(index)}" in names()
                        and len(find("Verify selected member", Atspi.Role.PUSH_BUTTON, node)) == 1
                        and not any(n.startswith("Expected CRC32:") for n in names()))

            def review_member(index):
                click(review_name(index), modal=True)
                wait(lambda: ready(index), "exact selected member review")
                assert reads.drain() == {archive}, "Explicit review did not read archive metadata"
                unchanged(archive, before)

            def verify_member(index, matches):
                click("Verify selected member", modal=True)
                expected = expected_crc(index)
                actual = f"{zlib.crc32(MEMBERS[index][2]):08x}"
                result = ("Selected member CRC32 and length match" if matches else
                          "Selected member CRC32 or length does not match")
                wait(lambda: result in names()
                     and f"Expected CRC32: {expected} · computed CRC32: {actual}" in names()
                     and f"Expected {len(MEMBERS[index][2])} bytes · checked {len(MEMBERS[index][2])} uncompressed bytes" in names(),
                     "exact verification result")
                assert reads.drain() == {archive}, "Approved verification did not read selected archive"
                unchanged(archive, before)
                assert "Verify selected member" not in names()
                click("Dismiss member check", modal=True)
                wait(lambda: review_name(index) in names(), "dismissed exact selected-member result")
                assert reads.drain() == set(), "Dismissing reread archive"

            wait(lambda: find("Rescan", Atspi.Role.PUSH_BUTTON), "completed indexed scan")
            click("Files")
            click("File properties")
            wait(lambda: dialog() and "Inspect ZIP metadata" in names(), "idle ZIP Properties")
            assert reads.drain() == set(), "Scan or Properties opened archive automatically"
            click("Inspect ZIP metadata", modal=True)
            wait(lambda: review_name(0) in names() and review_name(3) in names(), "clean first archive page")
            assert reads.drain() == {archive}
            unchanged(archive, before)

            review_member(0)
            wait(lambda: focused("Cancel member review"), "safe review focus")
            run("xdotool", "key", "shift+Tab")
            wait(lambda: focused("Verify selected member"), "keyboard reaches explicit approval")
            click("Cancel member review", modal=True)
            wait(lambda: review_name(0) in names() and "Verify selected member" not in names(), "cancelled review")
            assert reads.drain() == set(), "Cancelling review reread archive"

            review_member(0)
            verify_member(0, True)
            review_member(1)
            verify_member(1, True)
            review_member(2)
            verify_member(2, False)

            review_member(3)
            click("Next members", modal=True)
            wait(lambda: review_name(4) in names() and "Verify selected member" not in names(),
                 "changing page cancels review and shows member five")
            assert reads.drain() == set(), "Page navigation reread archive"
            review_member(4)
            unchanged(archive, before, final=True)

            # Test-controlled replacement retains identical length, mtime and
            # bytes but changes the inode; the old scan and review must refuse.
            replacement = stage / "replacement.zip"
            replacement.write_bytes(fixture())
            os.chmod(replacement, stat.S_IMODE(before[0][2]))
            os.utime(replacement, ns=(before[0][5], before[0][6]))
            os.replace(replacement, archive)
            stale_before = (stamp(archive), hashlib.sha256(fixture()).hexdigest())
            assert stale_before[0][1] != before[0][1]
            assert stale_before[0][4:7] == before[0][4:7]
            with read_watcher()([archive]) as replaced:
                click("Verify selected member", modal=True)
                wait(lambda: "Archive no longer matches the live scan or review. Scan again." in names(),
                     "stale indexed approval refused")
                assert replaced.drain() == set(), "Stale replacement was opened for content read"
                assert not any(n.startswith("Expected CRC32:") for n in names())
                unchanged(archive, stale_before)
                run("xdotool", "key", "Escape")
                wait(lambda: not dialog(), "dismissed stale review")
                click("File properties")
                wait(lambda: "Inspect ZIP metadata" in names(), "reopened metadata-only Properties")
                assert replaced.drain() == set(), "Reopened Properties read archive"
                unchanged(archive, stale_before, final=True)
            print("Native ZIP member check: explicit review/approval, exact stored+deflate CRCs and mismatch, "
                  "keyboard approval and cancel, page/close reset and stale indexed replacement refused "
                  "before content read; fixture metadata and bytes unchanged. "
                  "Core guarded-reader tests independently prove selected-only byte ranges.")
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
    with tempfile.TemporaryDirectory(prefix="pira-zip-member-smoke-", dir=os.getcwd()) as scratch:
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
        env.update(GSETTINGS_BACKEND="memory",LIBGL_ALWAYS_SOFTWARE="1",PIRA_TEST_ZIP_MEMBER_ROOT=str(stage))
        command=["dbus-run-session","--","xvfb-run","-a","-s","-screen 0 1280x960x24 -nolisten tcp",
                 sys.executable,str(Path(__file__).resolve()),str(binary),"--inside",str(stage)]
        with subprocess.Popen(command,env=env,start_new_session=True) as process:
            try:
                code=process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid,signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError("Private ZIP member smoke exceeded 120 seconds") from None
            if code:
                raise subprocess.CalledProcessError(code,command)


if __name__=="__main__":
    main()
