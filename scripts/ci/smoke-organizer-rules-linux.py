#!/usr/bin/env python3
"""Exercise Organizer rule persistence, scoped classification and indexed impact."""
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
DATA = (b"alpha,42\n", b"synthetic photo bytes")
ONE_RULE = b'{"version":1,"rules":[{"suffix":"csv","category":"source"}]}'
EMPTY_RULES = b'{"version":1,"rules":[]}'


def snapshot_before(folder):
    # Establish old access times for our own tiny fixtures; the name-only
    # classifier should not read even those contents.
    before = {}
    for name, expected in zip(ORIGINAL, DATA):
        path = folder / name
        assert path.read_bytes() == expected
        os.utime(path, ns=(978307200000000000, path.stat().st_mtime_ns))
        st = path.lstat()
        before[name] = (st.st_dev, st.st_ino, st.st_mode, st.st_nlink,
                        st.st_size, st.st_atime_ns, st.st_mtime_ns, st.st_ctime_ns,
                        hashlib.sha256(expected).hexdigest())
    return before


def assert_unchanged(folder, before, *, final=False):
    assert set(p.name for p in folder.iterdir()) == set(ORIGINAL)
    for name, expected in before.items():
        path = folder / name
        st = path.lstat()
        actual = (st.st_dev, st.st_ino, st.st_mode, st.st_nlink,
                  st.st_size, st.st_atime_ns, st.st_mtime_ns, st.st_ctime_ns)
        assert actual == expected[:-1], f"File read or changed during lexical classification: {name}"
        if final:
            assert hashlib.sha256(path.read_bytes()).hexdigest() == expected[-1]


def rule_bytes(path, expected):
    if not path.exists():
        return False
    info = path.lstat()
    assert stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
    assert stat.S_IMODE(info.st_mode) == 0o600 and info.st_nlink == 1
    parent = path.parent.lstat()
    assert stat.S_ISDIR(parent.st_mode) and parent.st_uid == os.getuid()
    assert stat.S_IMODE(parent.st_mode) == 0o700
    return path.read_bytes() == expected



def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=8, **kwargs)


def drive(binary, stage, impact=False):
    if (os.environ.get("PIRA_TEST_RULE_STUDIO_ROOT") != str(stage)
            or os.environ.get("HOME") != str(stage / "home")
            or os.environ.get("XDG_CONFIG_HOME") != str(stage / "config")
            or os.environ.get("XDG_RUNTIME_DIR") != str(stage / "runtime")
            or not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS")
            or os.environ.get("WAYLAND_DISPLAY")):
        raise RuntimeError("Rule studio smoke requires its isolated X11/D-Bus session")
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
    before = snapshot_before(files)
    rule_file = stage / "config/pira/category-rules/rules.json"
    assert not rule_file.exists(), "New private test profile must not already contain rules"
    run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
        "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
        "org.a11y.Status", "IsEnabled", "<true>")
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    with (stage / "app.log").open("w+") as log:
        command = [str(binary), str(files)] if impact else [str(binary), "--organize", str(files), *ORIGINAL]
        app = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT)
        try:
            def wait(fn, description):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    if app.poll() is not None:
                        raise RuntimeError("Pira exited during rule studio smoke")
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

            def fill(name, value):
                click(name, Atspi.Role.ENTRY)
                run("xdotool", "key", "ctrl+a")
                run("xdotool", "type", "--clearmodifiers", value)
                time.sleep(.25)

            # AccessKit's group role varies across AT-SPI versions; the
            # complete names are unique and include exact rule evidence.
            def names():
                return [(n.get_name() or "").translate({0x2066: None, 0x2069: None})
                        for n in tree(appnode()) if n is not None]

            def no_approval():
                return (len(find("Rule extension", Atspi.Role.ENTRY)) == 1
                        and not find("Save category rule", Atspi.Role.PUSH_BUTTON)
                        and not find("Remove saved rule", Atspi.Role.PUSH_BUTTON))

            def classified(assigned):
                csv = f"{ORIGINAL[0]}: Document → {'Source · User-assigned' if assigned else 'Document · Built-in hint'}"
                image = f"{ORIGINAL[1]}: Image → Image · Built-in hint"
                current = names()
                return current.count(csv) == 1 and current.count(image) == 1

            if impact:
                # The positional path launches the existing built-in scan, as
                # used by the standard desktop smoke. Wait for completed scan
                # before leaving Overview; this is not an Organizer scan.
                wait(lambda: find("Rescan", Atspi.Role.PUSH_BUTTON), "completed built-in scan")
                run("xdotool", "key", "ctrl+k")
                wait(lambda: find("Find a section", Atspi.Role.ENTRY), "command palette")
                run("xdotool", "type", "--clearmodifiers", "Organizer")
                wait(lambda: [n for n in tree(appnode()) if n.get_name() == "Organizer"
                              and n.get_state_set().contains(Atspi.StateType.SELECTED)],
                     "selected Organizer match")
                run("xdotool", "key", "Return")
                click("Category rule")
                assert not find("Rule extension", Atspi.Role.ENTRY), "Editor appeared before selection or loading saved rules"
                assert not find("Preview category rule", Atspi.Role.PUSH_BUTTON), "Preview requires selected files"
                click("Load saved rules")
                wait(lambda: len(find("Rule extension", Atspi.Role.ENTRY)) == 1,
                     "saved rule editor without selected files")
                assert not find("Preview category rule", Atspi.Role.PUSH_BUTTON), "Saved rule editing does not select files"

                csv_bytes, png_bytes = map(len, DATA)
                empty = "0 files · 0 bytes"
                csv_total = f"1 files · {csv_bytes} bytes"
                png_total = f"1 files · {png_bytes} bytes"
                source_row = f"Source: built-in {empty}; proposed {csv_total}"
                baseline_doc = f"Document: built-in {csv_total}; proposed {csv_total}"
                changed_doc = f"Document: built-in {csv_total}; proposed {empty}"
                image_row = f"Image: built-in {png_total}; proposed {png_total}"
                csv_row = f".csv → Source: matched {csv_total}; reassigned {csv_total}"
                png_row = f".png → Image: matched {png_total}; reassigned {empty}"

                def report_has(*expected):
                    present = names()
                    return all(present.count(name) == 1 for name in expected)

                def no_impact():
                    return (len(find("Compare indexed scan", Atspi.Role.PUSH_BUTTON)) == 1
                            and not report_has(image_row)
                            and not report_has(changed_doc)
                            and not report_has(baseline_doc)
                            and not report_has(csv_row))

                def save_rule(extension, category, expected):
                    fill("Rule extension", extension)
                    click(category)
                    click("Review saving this rule")
                    click("Save category rule")
                    wait(lambda: rule_bytes(rule_file, expected), "exact persisted rule snapshot")
                    wait(lambda: find("Review removal of " + extension + " rule",
                                      Atspi.Role.PUSH_BUTTON), "saved rule loaded")

                click("Compare indexed scan")
                wait(lambda: report_has(baseline_doc, image_row), "exact original category totals")
                assert not rule_file.exists(), "Comparison created a saved-rule file"
                assert_unchanged(files, before)

                save_rule(".csv", "Source", ONE_RULE)
                two_rules = (b'{"version":1,"rules":[{"suffix":"csv","category":"source"},'
                             b'{"suffix":"png","category":"image"}]}')
                save_rule(".png", "Image", two_rules)
                wait(no_impact, "rule editing clears previous indexed comparison")
                click("Compare indexed scan")
                wait(lambda: report_has(changed_doc, source_row, image_row, csv_row, png_row),
                     "exact built-in and proposed rows plus changed and unchanged matching-rule evidence")
                assert rule_bytes(rule_file, two_rules)
                assert_unchanged(files, before)

                # New field input alone must invalidate the snapshot and path
                # copy controls; it must not modify persisted rules.
                fill("Rule extension", ".txt")
                wait(no_impact, "draft edit invalidates indexed comparison")
                assert not find("Copy indexed example 1 path", Atspi.Role.PUSH_BUTTON)
                assert rule_bytes(rule_file, two_rules)
                click("Compare indexed scan")
                wait(lambda: report_has(changed_doc, source_row, image_row, csv_row, png_row),
                     "comparison still uses only persisted rules")

                click("Review removal of .csv rule")
                click("Remove saved rule")
                image_only = b'{"version":1,"rules":[{"suffix":"png","category":"image"}]}'
                wait(lambda: rule_bytes(rule_file, image_only), "explicit removal persisted")
                click("Reload saved rules")
                wait(no_impact, "reload invalidates prior comparison")
                click("Compare indexed scan")
                wait(lambda: report_has(baseline_doc, image_row, png_row), "same untouched built-in scan")
                assert not report_has(source_row)
                assert not report_has(csv_row)
                assert not find("Copy indexed example 1 path", Atspi.Role.PUSH_BUTTON)
                assert rule_bytes(rule_file, image_only)
                assert_unchanged(files, before, final=True)
                print("Native indexed impact: exact original and proposed file counts/logical bytes, "
                      "matched-but-unchanged rule, stale draft and reload invalidation, "
                      "reviewed removal restores original scan totals, source bytes/metadata unchanged.")
                return

            click("Category rule")
            click("Load saved rules")
            click("Classify selected files")
            wait(lambda: classified(False), "both built-in filename classifications")
            assert not rule_file.exists(), "Loading/classifying without saved rules wrote config"
            assert_unchanged(files, before)

            fill("Rule extension", ".CSV")
            click("Review saving this rule")
            wait(lambda: find("Save category rule", Atspi.Role.PUSH_BUTTON), "separate rule confirmation")
            assert not rule_file.exists(), "Review saved a rule prematurely"
            click("Cancel rule review")
            wait(no_approval, "canceled rule review cleared")
            assert not rule_file.exists(), "Cancel saved a rule"

            click("Review saving this rule")
            wait(lambda: find("Save category rule", Atspi.Role.PUSH_BUTTON), "fresh rule confirmation")
            fill("Rule extension", "txt")
            wait(no_approval, "editing invalidated the reviewed extension")
            assert not rule_file.exists(), "Rule edit wrote a stale review"

            fill("Rule extension", ".CSV")
            click("Review saving this rule")
            click("Save category rule")
            wait(lambda: rule_bytes(rule_file, ONE_RULE), "exact canonical private rule file")
            click("Classify selected files")
            wait(lambda: classified(True), "CSV assigned Source and PNG default Image")
            assert rule_bytes(rule_file, ONE_RULE)
            assert_unchanged(files, before)

            click("Reload saved rules")
            wait(lambda: find("Review removal of .csv rule", Atspi.Role.PUSH_BUTTON), "saved rule reloaded from disk")
            click("Classify selected files")
            wait(lambda: classified(True), "persisted rule used after reload")
            assert rule_bytes(rule_file, ONE_RULE)

            click("Review removal of .csv rule")
            wait(lambda: find("Remove saved rule", Atspi.Role.PUSH_BUTTON), "separate removal confirmation")
            assert rule_bytes(rule_file, ONE_RULE), "Removal review deleted the rule"
            click("Cancel rule review")
            wait(no_approval, "canceled removal review cleared")
            assert rule_bytes(rule_file, ONE_RULE), "Cancel deleted the rule"

            click("Review removal of .csv rule")
            click("Remove saved rule")
            wait(lambda: rule_bytes(rule_file, EMPTY_RULES), "explicit removal persisted empty config")
            click("Reload saved rules")
            click("Classify selected files")
            wait(lambda: classified(False), "built-in fallback restored after removal and reload")
            assert not find("Review removal of .csv rule", Atspi.Role.PUSH_BUTTON)
            assert rule_bytes(rule_file, EMPTY_RULES)
            assert_unchanged(files, before, final=True)
            print("Native Organizer rules: review/cancel/stale edit no write, exact mode-0600 rule saved, user-assigned and fallback names, persisted reload, reviewed removal and fallback, selected files unchanged.")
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
    parser.add_argument("--impact", action="store_true", help="compare a real synthetic scan")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    if args.inside:
        drive(binary, args.inside.resolve(strict=True), args.impact)
        return
    with tempfile.TemporaryDirectory(prefix="pira-rule-studio-smoke-", dir=os.getcwd()) as scratch:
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
                   PIRA_TEST_RULE_STUDIO_ROOT=str(stage))
        command = ["dbus-run-session", "--", "xvfb-run", "-a", "-s",
                   "-screen 0 1280x960x24 -nolisten tcp", sys.executable,
                   str(Path(__file__).resolve()), str(binary), "--inside", str(stage)]
        if args.impact:
            command.append("--impact")
        with subprocess.Popen(command, env=env, start_new_session=True) as process:
            try:
                code = process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError("Private rule studio smoke exceeded 120 seconds") from None
            if code:
                raise subprocess.CalledProcessError(code, command)


if __name__ == "__main__":
    main()
