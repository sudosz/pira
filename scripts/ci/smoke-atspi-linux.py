#!/usr/bin/env python3
"""Drive the real accessibility tree in an isolated Linux session."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def die(message):
    raise RuntimeError(message)


def wait(callback, name):
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        if result := callback():
            return result
        time.sleep(0.12)
    die(f"AT-SPI did not report {name}")


def fixture_state(folder):
    return [(p.name, hashlib.sha256(p.read_bytes()).hexdigest())
            for p in sorted(folder.iterdir())]


def drive(pid, stage):
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib

    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    root = Atspi.get_desktop(0)

    def tree(obj, depth=0):
        if obj is None or depth == 16:
            return
        yield obj
        for index in range(min(obj.get_child_count(), 100)):
            yield from tree(obj.get_child_at_index(index), depth + 1)

    def app():
        for i in range(root.get_child_count()):
            node = root.get_child_at_index(i)
            if node and node.get_process_id() == pid:
                return node
        return None

    def find(label, *, under=None):
        try:
            node = under if under is not None else app()
            for item in tree(node):
                if " ".join((item.get_name() or "").split()) == label:
                    return item
        except GLib.Error:
            return None
        return None

    def click(node):
        interface = node.get_action_iface()
        if not interface or not interface.get_n_actions() or not interface.do_action(0):
            die(f"Cannot activate accessible {node.get_name()!r}")

    def current(label):
        node = find(label)
        return node if node and node.get_description() == "Current section" else None

    def theme(mode):
        import json
        path = stage / "config/pira/appearance.json"
        try:
            return path.is_file() and json.loads(path.read_text()).get("theme_mode") == mode
        except (OSError, ValueError):
            return False

    for label, mode in (("Dark appearance", "dark"), ("Light appearance", "light"),
                        ("Follow system appearance", "system")):
        click(wait(lambda: find(label), label))
        wait(lambda: theme(mode), f"{mode} appearance recorded in the isolated profile")
    wait(lambda: current("Overview"), "the current Overview button")
    click(wait(lambda: find("Files"), "the Files button"))
    wait(lambda: current("Files"), "Files becoming the current section")
    click(wait(lambda: find("Go to Ctrl+K"), "the Go to button"))
    dialog = wait(lambda: find("Go to section"), "the Go to dialog")
    click(wait(lambda: find("Overview", under=dialog), "Overview inside the Go to dialog"))
    wait(lambda: current("Overview") if not find("Go to section") else None,
         "return to Overview after choosing from the modal")
    print("AT-SPI actions changed views through Files and Go to, and changed all three appearance modes.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda x: Path(x).resolve(strict=True))
    parser.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.inside:
        env = os.environ.copy()
        for name in ("DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS",
                     "HYPRLAND_INSTANCE_SIGNATURE", "AT_SPI_BUS_ADDRESS"):
            env.pop(name, None)
        with tempfile.TemporaryDirectory(prefix="pira-atspi-") as scratch:
            env["PIRA_ATSPI_SMOKE_ROOT"] = scratch
            env["TMPDIR"] = scratch
            env["XDG_RUNTIME_DIR"] = str(Path(scratch) / "runtime")
            Path(env["XDG_RUNTIME_DIR"]).mkdir(mode=0o700)
            subprocess.run(["dbus-run-session", "--", "xvfb-run", "-a", "-s",
                            "-screen 0 1280x960x24 -nolisten tcp", sys.executable,
                            str(Path(__file__).resolve()), str(args.binary), "--inside"],
                           env=env, check=True, timeout=85)
        return

    import re
    stage = Path(os.environ["PIRA_ATSPI_SMOKE_ROOT"])
    if (not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS", "").startswith(
                ("unix:path=/tmp/dbus-", f"unix:path={stage}/dbus-")
            )
            or os.environ.get("XDG_RUNTIME_DIR") != str(stage / "runtime")
            or os.environ.get("WAYLAND_DISPLAY")):
        die("Refusing to drive accessibility outside a disposable X11 and D-Bus session")
    for var in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"):
        folder = stage / {"HOME": "home", "XDG_CONFIG_HOME": "config"}.get(var, var.lower())
        folder.mkdir(mode=0o700)
        os.environ[var] = str(folder)
    os.environ.update(GSETTINGS_BACKEND="memory", LIBGL_ALWAYS_SOFTWARE="1")
    prefs = stage / "config/pira"
    prefs.mkdir(mode=0o700)
    (prefs / "appearance.json").write_text('{"theme_mode":"light","motion":false}')
    fixture = stage / "fixture"
    fixture.mkdir(mode=0o700)
    (fixture / "read-only.txt").write_bytes(b"not a user file\n")
    expected = fixture_state(fixture)

    # Org setting is set only on the private session bus selected above.
    subprocess.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
                    "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
                    "org.a11y.Status", "IsEnabled", "<true>"], check=True, timeout=10)
    with (stage / "application.log").open("w") as output:
        proc = subprocess.Popen([str(args.binary), str(fixture)],
                                stdout=output, stderr=subprocess.STDOUT)
        try:
            drive(proc.pid, stage)
            if fixture_state(fixture) != expected:
                die("Accessibility actions changed the synthetic source fixture")
        except Exception:
            print((stage / "application.log").read_text(errors="replace")[-2000:], file=sys.stderr)
            print("Synthetic theme state:", (prefs / "appearance.json").read_text(), file=sys.stderr)
            raise
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


if __name__ == "__main__":
    main()
