#!/usr/bin/env python3
"""Verify explicit Linux Apps inventory using only two synthetic XDG roots."""
import argparse
import ctypes
import hashlib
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


IN_ACCESS = 0x00000001
IN_OPEN = 0x00000020
IN_MODIFY = 0x00000002
IN_ATTRIB = 0x00000004
IN_DELETE_SELF = 0x00000400
IN_MOVE_SELF = 0x00000800
IN_Q_OVERFLOW = 0x00004000
WATCH_MASK = IN_ACCESS | IN_OPEN | IN_MODIFY | IN_ATTRIB | IN_DELETE_SELF | IN_MOVE_SELF
READ_MASK = IN_ACCESS | IN_OPEN
EVENT = struct.Struct("iIII")


def payloads(stage):
    sentinel = stage / "launcher-executed"
    return {
        stage / "data/applications/same.desktop":
            ("[Desktop Entry]\nType=Application\nName=گزارش\n"
             f"Exec=/usr/bin/touch {sentinel}\nIcon=/dev/zero\nTryExec=/dev/zero\n").encode(),
        stage / "shared/applications/same.desktop":
            b"[Desktop Entry]\nType=Application\nName=Shared duplicate\nExec=not-run\nHidden=true\n",
        stage / "shared/applications/aux.desktop":
            b"[Desktop Entry]\nType=Application\nName=Auxiliary\nDBusActivatable=true\nNoDisplay=true\n",
        stage / "shared/applications/bad.desktop":
            b"[Desktop Entry]\nType=Application\nName=Malformed\nName=Duplicate\nExec=not-run\n",
        stage / "shared/applications/nested/not-seen.desktop":
            b"[Desktop Entry]\nType=Application\nName=Nested must not be read\nExec=not-run\n",
        stage / "private-decoy.desktop":
            b"[Desktop Entry]\nType=Application\nName=Linked must not be read\nExec=not-run\n",
    }


def create_fixture(stage):
    for relative in ("data/applications", "shared/applications/nested"):
        (stage / relative).mkdir(mode=0o700, parents=True, exist_ok=True)
    for path, data in payloads(stage).items():
        path.write_bytes(data)
    (stage / "shared/applications/linked.desktop").symlink_to(stage / "private-decoy.desktop")


def stamp(path):
    info = path.lstat()
    return (info.st_dev, info.st_ino, info.st_mode, info.st_nlink, info.st_size,
            info.st_atime_ns, info.st_mtime_ns, info.st_ctime_ns)


def check_fixture(stage, before=None, final=False):
    assert not (stage / "launcher-executed").exists(), "Pira executed a launcher"
    data_root = stage / "data/applications"
    shared_root = stage / "shared/applications"
    assert {p.name for p in data_root.iterdir()} == {"same.desktop"}
    assert {p.name for p in shared_root.iterdir()} == {
        "same.desktop", "aux.desktop", "bad.desktop", "nested", "linked.desktop"}
    assert {p.name for p in (shared_root / "nested").iterdir()} == {"not-seen.desktop"}
    assert (shared_root / "linked.desktop").is_symlink()
    assert (shared_root / "linked.desktop").readlink() == stage / "private-decoy.desktop"
    result = {}
    for path, data in payloads(stage).items():
        info = path.lstat()
        assert stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and info.st_nlink == 1
        if before is None:
            assert path.read_bytes() == data
            os.utime(path, ns=(978307200000000000, info.st_mtime_ns))
            result[path] = stamp(path), hashlib.sha256(data).hexdigest()
        else:
            assert stamp(path) == before[path][0], f"Descriptor metadata changed: {path.name}"
            if final:
                assert hashlib.sha256(path.read_bytes()).hexdigest() == before[path][1]
    return result


class Reads:
    """Observe file-opening reads in our private fixture, not other processes/files."""
    def __init__(self, paths):
        self.libc = ctypes.CDLL(None, use_errno=True)
        self.fd = self.libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
        if self.fd < 0:
            raise OSError(ctypes.get_errno(), "inotify_init1")
        self.paths = {}
        try:
            for path in paths:
                wd = self.libc.inotify_add_watch(self.fd, os.fsencode(path), WATCH_MASK)
                if wd < 0:
                    raise OSError(ctypes.get_errno(), "inotify_add_watch")
                self.paths[wd] = path
        except BaseException:
            os.close(self.fd)
            raise

    def __enter__(self):
        return self

    def __exit__(self, *_):
        os.close(self.fd)

    def drain(self):
        result = set()
        while True:
            try:
                data = os.read(self.fd, 65536)
            except BlockingIOError:
                break
            offset = 0
            while offset < len(data):
                wd, mask, _, name_length = EVENT.unpack_from(data, offset)
                offset += EVENT.size + name_length
                assert not mask & IN_Q_OVERFLOW, "Fixture event queue overflowed"
                assert wd in self.paths, "Unexpected or invalidated fixture watch"
                assert not mask & (IN_MODIFY | IN_ATTRIB | IN_DELETE_SELF | IN_MOVE_SELF), (
                    f"Pira changed a watched descriptor: {self.paths[wd]}")
                if mask & READ_MASK:
                    result.add(self.paths[wd])
        return result


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=8, **kwargs)


def drive(binary, stage):
    if (os.environ.get("PIRA_TEST_APP_INVENTORY_ROOT") != str(stage)
            or os.environ.get("HOME") != str(stage / "home")
            or os.environ.get("XDG_CONFIG_HOME") != str(stage / "config")
            or os.environ.get("XDG_DATA_HOME") != str(stage / "data")
            or os.environ.get("XDG_RUNTIME_DIR") != str(stage / "runtime")
            or not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS")
            or os.environ.get("WAYLAND_DISPLAY")):
        raise RuntimeError("Apps smoke requires its isolated X11/D-Bus session")
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    info = stage.lstat()
    assert stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
    assert stat.S_IMODE(info.st_mode) == 0o700
    before = check_fixture(stage)
    direct = {p for p in before if p.parent in
              (stage / "data/applications", stage / "shared/applications")}
    run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
        "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
        "org.a11y.Status", "IsEnabled", "<true>")
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    # Only the app receives the restricted XDG shared data roots. The private
    # D-Bus session itself needs distro service metadata to provide AT-SPI.
    app_env = os.environ.copy()
    app_env["XDG_DATA_HOME"] = str(stage / "data")
    app_env["XDG_DATA_DIRS"] = str(stage / "shared")
    candidate_dir = stage / "candidate-bin"
    candidate_dir.mkdir(mode=0o700)
    candidate = candidate_dir / "restic"
    sentinel = stage / "tool-executed"
    candidate.write_text(f"#!/bin/sh\ntouch '{sentinel}'\n")
    candidate.chmod(0o700)
    app_env["PATH"] = str(candidate_dir) + os.pathsep + app_env.get("PATH", "")
    with Reads(before) as reads, (stage / "app.log").open("w+") as log:
        app = subprocess.Popen([str(binary)], env=app_env, stdout=log, stderr=subprocess.STDOUT)
        try:
            def wait(fn, description):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    if app.poll() is not None:
                        raise RuntimeError("Pira exited during Apps smoke")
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
                return [n for n in tree(appnode()) if n.get_name() == name and n.get_role() == role]

            def names():
                return [(n.get_name() or "").translate({0x2066: None, 0x2069: None})
                        for n in tree(appnode())]

            wait(appnode, "accessible Pira")
            def windows():
                return subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(app.pid)],
                                      capture_output=True, text=True, timeout=5).stdout.splitlines()
            window, = wait(lambda: windows() if len(windows()) == 1 else None, "one private window")
            run("xdotool", "windowfocus", "--sync", window)
            geo = dict(line.split("=", 1) for line in run("xdotool", "getwindowgeometry", "--shell",
                       window, capture_output=True, text=True).stdout.splitlines() if "=" in line)
            width, height = int(geo["WIDTH"]), int(geo["HEIGHT"])

            def click(name):
                def unique():
                    nodes = find(name, Atspi.Role.PUSH_BUTTON)
                    return nodes[0] if len(nodes) == 1 else None
                node = wait(unique, name)
                for _ in range(34):
                    rect = node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    if rect.height > 0 and 65 <= rect.y and rect.y + rect.height <= height - 35:
                        break
                    direction = "5" if rect.y + rect.height > height - 35 else "4"
                    run("xdotool", "mousemove", "--window", window, str(width - 8),
                        str(height // 2), "click", direction)
                    time.sleep(.12)
                    node = wait(unique, name)
                else:
                    raise RuntimeError("Cannot scroll into view: " + name)
                run("xdotool", "mousemove", "--window", window, str(rect.x + rect.width // 2),
                    str(rect.y + rect.height // 2), "click", "1")
                time.sleep(.3)

            def navigate(query, title):
                run("xdotool", "key", "ctrl+k")
                wait(lambda: find("Find a section", Atspi.Role.ENTRY), "command palette")
                run("xdotool", "type", "--clearmodifiers", query)
                wait(lambda: [n for n in tree(appnode()) if n.get_name() == title
                              and n.get_state_set().contains(Atspi.StateType.SELECTED)], title)
                run("xdotool", "key", "Return")

            observed = "3 observed app descriptors · 2 skipped · 1 nested folders not opened"
            user_root = str(stage / "data/applications")
            shared_root = str(stage / "shared/applications")
            expected = [
                f"گزارش · User · same.desktop · {user_root} · ID repeated · Size unknown",
                f"Shared duplicate · Shared · same.desktop · {shared_root} · Hidden marker · ID repeated · Size unknown",
                f"Auxiliary · Shared · aux.desktop · {shared_root} · NoDisplay · Size unknown",
                f"{user_root} · User · Read · 1 observed · 0 skipped",
                f"{shared_root} · Shared · Read · 2 observed · 2 skipped",
                observed,
            ]

            def complete():
                current = names()
                return all(current.count(value) == 1 for value in expected)

            def compact():
                current = names()
                return (current.count(expected[0]) == 1 and current.count(observed) == 1
                        and not any(value in current for value in expected[1:5])
                        and len(find("Show all descriptors", Atspi.Role.PUSH_BUTTON)) == 1
                        and len(find("Show metadata sources", Atspi.Role.PUSH_BUTTON)) == 1)

            def reveal_all():
                click("Show all descriptors")
                click("Show metadata sources")
                wait(complete, "exact three descriptor rows and disclosed source details")

            def test_search():
                query = wait(lambda: find("Search desktop apps", Atspi.Role.ENTRY), "app search field")
                assert len(query) == 1
                # A GUI search is local filtering only; no descriptor reopen.
                assert query[0].get_component_iface().grab_focus()
                run("xdotool", "type", "--clearmodifiers", "aux.desktop")
                wait(lambda: expected[2] in names() and expected[0] not in names()
                     and expected[1] not in names(), "app search filters by desktop ID")
                run("xdotool", "key", "ctrl+a", "BackSpace")
                wait(complete, "clearing search restores all disclosed entries")
                assert reads.drain() == set(), "App search reopened descriptor metadata"

            def idle():
                return (len(find("List desktop apps", Atspi.Role.PUSH_BUTTON)) == 1
                        and len(find("List installed packages", Atspi.Role.PUSH_BUTTON)) == 1
                        and not find("Refresh app list", Atspi.Role.PUSH_BUTTON)
                        and not any(value in names() for value in expected))

            navigate("Apps", "Tools")
            wait(idle, "explicit Apps and Packages controls with no automatic inventory")
            wait(lambda: find("Check optional tools", Atspi.Role.PUSH_BUTTON), "explicit optional tool check")
            assert not find("PATH candidate: restic", Atspi.Role.PANEL), "PATH candidates surfaced before request"
            time.sleep(.35)
            assert reads.drain() == set(), "Launcher metadata opened before explicit request"
            check_fixture(stage, before)

            click("List desktop apps")
            wait(compact, "compact app list hides hidden entries and advanced sources")
            assert reads.drain() == direct, "Explicit query did not read exactly the direct descriptor fixtures"
            reveal_all()
            test_search()
            assert find("List installed packages", Atspi.Role.PUSH_BUTTON)
            check_fixture(stage, before)

            click("Refresh app list")
            wait(compact, "refreshed compact inventory")
            assert reads.drain() == direct, "Refresh did not repeat only the direct metadata reads"
            reveal_all()
            check_fixture(stage, before)

            click("Check optional tools")
            wait(lambda: find("Refresh tool check", Atspi.Role.PUSH_BUTTON), "metadata check completed")
            observed = wait(lambda: find("PATH candidate: restic", Atspi.Role.PANEL), "synthetic PATH candidate")
            assert len(observed) == 1 and str(candidate) in observed[0].get_description()
            assert not sentinel.exists(), "Pira executed the optional tool"
            assert reads.drain() == set(), "Tool metadata check opened app descriptors"
            navigate("Overview", "Overview")
            wait(lambda: find("Scan a folder", Atspi.Role.PUSH_BUTTON), "Overview without a scan")
            navigate("Apps", "Tools")
            wait(idle, "leaving Tools clears inventory; package action preserved")
            wait(lambda: find("Check optional tools", Atspi.Role.PUSH_BUTTON), "optional tool results cleared on leave")
            assert not find("PATH candidate: restic", Atspi.Role.PANEL)
            assert not sentinel.exists()
            time.sleep(.35)
            assert reads.drain() == set(), "Leaving/reopening Tools automatically opened descriptors"
            # Accessibility activation must not depend on a pointer at the
            # sidebar's clipped row center (e.g. a compact desktop session).
            navigate("Overview", "Overview")
            wait(lambda: find("Scan a folder", Atspi.Role.PUSH_BUTTON), "Overview before compact navigation")
            run("xdotool", "windowsize", "--sync", window, "880", "550")
            def tools_node():
                nodes = find("Tools", Atspi.Role.PUSH_BUTTON)
                return nodes[0] if len(nodes) == 1 else None
            tools = wait(tools_node, "compact Tools sidebar action")
            action = tools.get_action_iface()
            indexes = [i for i in range(action.get_n_actions())
                       if action.get_action_name(i).lower() in ("click", "press", "activate")]
            assert len(indexes) == 1, "Expected one accessible Tools activation action"
            assert action.do_action(indexes[0]), "AT-SPI Tools activation failed"
            wait(idle, "compact accessibility activation reaches Tools without reading apps")
            time.sleep(.35)
            assert reads.drain() == set(), "Accessible navigation opened metadata without request"
            check_fixture(stage, before, final=True)

            # Explicitly grow our disposable fixture only after the original
            # exact-read/unchanged-byte checks. Exercise a genuinely overflowing
            # inner list while the outer Tools page can also scroll.
            for i in range(24):
                (stage / "data/applications" / f"scroll-{i:02d}.desktop").write_text(
                    f"[Desktop Entry]\nType=Application\nName=Scroll sample {i:02d}\nExec=not-run\n"
                )
            run("xdotool", "windowsize", "--sync", window, "1120", "820")
            geo = dict(line.split("=", 1) for line in run(
                "xdotool", "getwindowgeometry", "--shell", window,
                capture_output=True, text=True).stdout.splitlines() if "=" in line)
            width, height = int(geo["WIDTH"]), int(geo["HEIGHT"])
            click("List desktop apps")

            def row_labels():
                return {n.get_name() for n in tree(appnode())
                        if (n.get_name() or "").startswith("Scroll sample ")
                        and n.get_role() == Atspi.Role.PANEL}

            def anchor_y():
                nodes = find("Search desktop apps", Atspi.Role.ENTRY)
                if len(nodes) != 1:
                    return None
                return nodes[0].get_component_iface().get_extents(Atspi.CoordType.SCREEN).y

            def visible_row():
                for n in tree(appnode()):
                    if not (n.get_name() or "").startswith("Scroll sample "):
                        continue
                    if n.get_role() != Atspi.Role.PANEL:
                        continue
                    r = n.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    if r.width > 10 and r.height > 10 and 100 <= r.y and r.y + r.height < height - 35:
                        return r
                return None

            r = wait(visible_row, "overflowing app list")
            initial = row_labels()
            y = anchor_y()
            assert y is not None, "Missing outer-page anchor"
            x, mouse_y = r.x + min(100, r.width // 2), r.y + r.height // 2
            # GPUI's AT-SPI extents are window-relative on this X11
            # backend even when SCREEN is requested. Match click() above,
            # so the first wheel event really lands inside the list.
            run("xdotool", "mousemove", "--window", window, str(x), str(mouse_y),
                "click", "--repeat", "5", "--delay", "75", "5")
            wait(lambda: row_labels() != initial and row_labels(), "inner list scrolls")
            assert anchor_y() == y, "Wheel inside Apps also moved the outer Tools page"
            run("xdotool", "click", "--repeat", "36", "--delay", "30", "5")
            wait(lambda: any(v.startswith("Scroll sample 23") for v in row_labels()),
                 "last row is reachable by inner scrolling")
            assert anchor_y() == y, "Wheel at Apps list bottom also moved the outer Tools page"
            run("xdotool", "click", "--repeat", "36", "--delay", "30", "4")
            wait(lambda: any(v.startswith("Scroll sample 00") for v in row_labels()),
                 "first row is reachable by inner scrolling")
            assert anchor_y() == y, "Wheel at Apps list top also moved the outer Tools page"
            run("xdotool", "mousemove", "--window", window, str(width - 8), str(height // 2),
                "click", "--repeat", "4", "--delay", "75", "5")
            wait(lambda: anchor_y() is not None and anchor_y() != y,
                 "outer page still scrolls outside the list")
            assert not (stage / "launcher-executed").exists()
            print("Native Apps nested scrolling: rows move independently; page stays fixed at the list boundary and scrolls outside it.")
            print("Native Apps inventory: no reads at launch/entry; explicit query and refresh "
                  "read exact direct descriptors only, duplicate IDs scoped, Hidden/NoDisplay "
                  "shown, unknown sizes, skip counts, navigation clears results, package action "
                  "retained and fixture metadata/bytes unchanged; no launcher executed.")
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
    with tempfile.TemporaryDirectory(prefix="pira-app-inventory-smoke-", dir=os.getcwd()) as scratch:
        stage = Path(scratch).resolve()
        env = os.environ.copy()
        for key in ("DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS",
                    "AT_SPI_BUS_ADDRESS", "XDG_DATA_DIRS"):
            env.pop(key, None)
        for key, folder in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"),
                            ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"),
                            ("XDG_STATE_HOME", "state"), ("XDG_RUNTIME_DIR", "runtime")):
            (stage / folder).mkdir(mode=0o700)
            env[key] = str(stage / folder)
        config = stage / "config/pira"
        config.mkdir(mode=0o700)
        (config / "appearance.json").write_text('{"theme_mode":"light","motion":false}')
        (config / "skip-intro").touch()
        create_fixture(stage)
        env.update(GSETTINGS_BACKEND="memory", LIBGL_ALWAYS_SOFTWARE="1",
                   PIRA_TEST_APP_INVENTORY_ROOT=str(stage))
        command = ["dbus-run-session", "--", "xvfb-run", "-a", "-s",
                   "-screen 0 1280x960x24 -nolisten tcp", sys.executable,
                   str(Path(__file__).resolve()), str(binary), "--inside", str(stage)]
        with subprocess.Popen(command, env=env, start_new_session=True) as process:
            try:
                code = process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError("Private Apps smoke exceeded 120 seconds") from None
            if code:
                raise subprocess.CalledProcessError(code, command)


if __name__ == "__main__":
    main()
