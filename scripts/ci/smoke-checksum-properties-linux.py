#!/usr/bin/env python3
"""Explicit indexed file checksum in a private synthetic Properties scope."""
import argparse
import hashlib
import importlib.util
import os
from pathlib import Path
import re
import signal
import stat
import subprocess
import sys
import tempfile
import time


SHA256 = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
BLAKE3 = "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
STALE = "The current file no longer matches the scan or is not an eligible single-link file. Scan again."


def fixture():
    return b"abc"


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
    assert stamp(path) == before[0], "Checksum file metadata changed"
    if final:
        assert hashlib.sha256(path.read_bytes()).hexdigest() == before[1], "Checksum bytes changed"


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
    if (os.environ.get("PIRA_TEST_CHECKSUM_PROPERTIES_ROOT") != str(stage)
            or os.environ.get("HOME") != str(stage / "home")
            or os.environ.get("XDG_CONFIG_HOME") != str(stage / "config")
            or os.environ.get("XDG_RUNTIME_DIR") != str(stage / "runtime")
            or not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS")
            or os.environ.get("WAYLAND_DISPLAY")):
        raise RuntimeError("Checksum Properties smoke requires its isolated X11/D-Bus session")
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    info = stage.lstat()
    assert stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
    assert stat.S_IMODE(info.st_mode) == 0o700
    selected = stage / "files/sample.bin"
    before = prepare(selected)
    run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
        "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
        "org.a11y.Status", "IsEnabled", "<true>")
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    with read_watcher()([selected]) as reads, (stage / "app.log").open("w+") as log:
        app = subprocess.Popen([str(binary), str(selected.parent)], stdout=log, stderr=subprocess.STDOUT)
        try:
            def wait(fn, description):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    if app.poll() is not None:
                        raise RuntimeError("Pira exited during Checksum Properties smoke")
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

            expected = {
                "SHA-256": SHA256,
                "BLAKE3": BLAKE3,
            }

            def digest_absent():
                return not any(n.startswith(("SHA-256 checksum:", "BLAKE3 checksum:"))
                               for n in names())

            def idle():
                node = dialog()
                return (node and len(find("Calculate SHA-256", Atspi.Role.PUSH_BUTTON, node)) == 1
                        and len(find("Calculate BLAKE3", Atspi.Role.PUSH_BUTTON, node)) == 1
                        and not find("Copy checksum", Atspi.Role.PUSH_BUTTON, node)
                        and not find("Copied checksum", Atspi.Role.PUSH_BUTTON, node)
                        and STALE not in names() and digest_absent())

            def result(algorithm):
                node = dialog()
                if not node:
                    return False
                current = names()
                digest = f"{algorithm} checksum: {expected[algorithm]}"
                return (current.count(f"{algorithm} · 3 bytes read") == 1
                        and current.count(digest) == 1
                        and all(f"{other} checksum: {value}" not in current
                                for other, value in expected.items() if other != algorithm))

            def clipboard():
                result = subprocess.run(["xclip", "-selection", "clipboard", "-out"],
                                        capture_output=True, timeout=3)
                return result.stdout if result.returncode == 0 else None

            wait(lambda: find("Rescan", Atspi.Role.PUSH_BUTTON), "completed indexed scan")
            click("Files")
            click("File properties")
            wait(idle, "Properties without automatic checksum or content read")
            assert reads.drain() == set(), "Scan/Properties opened content before explicit action"
            unchanged(selected, before)

            for algorithm, digest in expected.items():
                click("Calculate " + algorithm, modal=True)
                wait(lambda: result(algorithm), "exact " + algorithm + " digest")
                assert reads.drain() == {selected}, "Explicit checksum did not open the selected file"
                unchanged(selected, before)
                wait(lambda: focused("Close"), "Close retains focus after explicit calculation")
                click("Copy checksum", modal=True)
                wait(lambda: clipboard() == digest.encode("ascii"), "exact checksum clipboard bytes")
                wait(lambda: find("Copied checksum", Atspi.Role.PUSH_BUTTON, dialog()), "copy receipt")
                assert reads.drain() == set(), "Copying a digest reread the file"
                unchanged(selected, before)

            run("xdotool", "key", "Escape")
            wait(lambda: not dialog(), "dismissed checksum Properties")
            click("File properties")
            wait(idle, "new Properties discards previous digest")
            assert reads.drain() == set(), "Reopening Properties reread the file"
            unchanged(selected, before, final=True)

            # Our own fixture-only replacement deliberately matches size and mtime.
            # The original inode watch is no longer meaningful after this action.
            replacement = stage / "replacement.bin"
            replacement.write_bytes(b"xyz")
            os.chmod(replacement, stat.S_IMODE(before[0][2]))
            os.utime(replacement, ns=(before[0][5], before[0][6]))
            os.replace(replacement, selected)
            stale_before = (stamp(selected), hashlib.sha256(b"xyz").hexdigest())
            assert stale_before[0][1] != before[0][1]
            assert stale_before[0][4:7] == before[0][4:7]
            with read_watcher()([selected]) as stale_reads:
                click("Calculate SHA-256", modal=True)
                wait(lambda: STALE in names() and digest_absent(), "stale scan refuses replacement")
                assert stale_reads.drain() == set(), "Stale replacement content was opened"
                assert not find("Copy checksum", Atspi.Role.PUSH_BUTTON, dialog())
                assert not find("Copied checksum", Atspi.Role.PUSH_BUTTON, dialog())
                unchanged(selected, stale_before, final=True)
                run("xdotool", "key", "Escape")
                wait(lambda: not dialog(), "dismissed stale result")
            print("Native checksum Properties: explicit-only reads, exact SHA-256 and BLAKE3, "
                  "clipboard bytes and Close focus, Escape/reopen without reread, same-size "
                  "same-mtime replacement refused before content access, fixture metadata unchanged.")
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
    with tempfile.TemporaryDirectory(prefix="pira-checksum-properties-smoke-", dir=os.getcwd()) as scratch:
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
        (stage/"files/sample.bin").write_bytes(fixture())
        env.update(GSETTINGS_BACKEND="memory",LIBGL_ALWAYS_SOFTWARE="1",PIRA_TEST_CHECKSUM_PROPERTIES_ROOT=str(stage))
        command=["dbus-run-session","--","xvfb-run","-a","-s","-screen 0 1280x960x24 -nolisten tcp",
                 sys.executable,str(Path(__file__).resolve()),str(binary),"--inside",str(stage)]
        with subprocess.Popen(command,env=env,start_new_session=True) as process:
            try:
                code=process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid,signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError("Private Checksum Properties smoke exceeded 120 seconds") from None
            if code:
                raise subprocess.CalledProcessError(code,command)


if __name__=="__main__":
    main()
