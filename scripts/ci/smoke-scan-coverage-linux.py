#!/usr/bin/env python3
"""Private non-root native scan coverage and percentage acceptance."""
import math
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time

ROOT_ENV = "PIRA_TEST_SCAN_COVERAGE_ROOT"
BIDI = {0x2066: None, 0x2069: None}
BLOCKED_NAMES = ("protected-گزارش", "protected-cache", "protected-documents",
                 "protected-long-mixed-مسیر-with-spaces-and-many-repeated-storage-directory-components-گزارش-final", "protected-reports")


def drive(binary, stage):
    assert os.getuid() != 0, "Permission denial needs a non-root test user"
    assert stage == Path(os.environ[ROOT_ENV])
    assert Path(os.environ["HOME"]) == stage / "home"
    assert Path(os.environ["XDG_CONFIG_HOME"]) == stage / "config"
    assert os.environ.get("DBUS_SESSION_BUS_ADDRESS")
    assert not os.environ.get("WAYLAND_DISPLAY")
    assert re.fullmatch(r":\d+(?:\.\d+)?", os.environ["DISPLAY"])
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib
    root = stage / "files"
    blocked_paths = [root / name for name in BLOCKED_NAMES]
    blocked = blocked_paths[0]
    assert all(not os.access(path, os.R_OK) for path in blocked_paths)
    width, height = (880, 550) if os.environ.get("PIRA_COVERAGE_COMPACT") == "1" else (1160, 850)
    screenshots = os.environ.get("PIRA_COVERAGE_SCREENSHOTS")
    motion_enabled = os.environ.get("PIRA_COVERAGE_MOTION") == "1"
    def run(*args, **kwargs):
        return subprocess.run(args, check=True, timeout=8, **kwargs)
    run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
        "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
        "org.a11y.Status", "IsEnabled", "<true>")
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    with (stage / "app.log").open("w+") as log:
        app = subprocess.Popen([str(binary), str(root)], stdout=log, stderr=subprocess.STDOUT)
        try:
            def wait(fn, reason):
                deadline = time.monotonic() + 20
                while time.monotonic() < deadline:
                    assert app.poll() is None, "App exited"
                    try:
                        if value := fn():
                            return value
                    except GLib.Error:
                        pass
                    time.sleep(.15)
                raise AssertionError("Missing " + reason)
            def appnode():
                for i in range(desktop.get_child_count()):
                    node = desktop.get_child_at_index(i)
                    if node and node.get_process_id() == app.pid:
                        return node
            def tree(node, depth=0):
                if node is None or depth > 22:
                    return
                yield node
                for i in range(min(node.get_child_count(), 200)):
                    yield from tree(node.get_child_at_index(i), depth+1)
            def find(prefix):
                return [n for n in tree(appnode()) if
                        (n.get_name() or "").translate(BIDI).startswith(prefix)]
            def button(prefix):
                nodes = [n for n in find(prefix) if n.get_role() == Atspi.Role.PUSH_BUTTON]
                return nodes[0] if len(nodes) == 1 else None
            wait(appnode, "private accessibility app")
            def window():
                result = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(app.pid)],
                                        capture_output=True, text=True, timeout=5)
                return result.stdout.strip() if len(result.stdout.splitlines()) == 1 else None
            win = wait(window, "mapped window")
            run("xdotool", "windowfocus", "--sync", win)
            run("xdotool", "windowsize", "--sync", win, str(width), str(height))
            def capture(name):
                if screenshots:
                    output = Path(screenshots).resolve(strict=True) / name
                    assert not output.exists()
                    run("import", "-window", win, str(output))
            def click(prefix):
                for _ in range(35):
                    node = wait(lambda: button(prefix), prefix)
                    rect = node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    if rect.width > 0 and rect.height > 0 and 0 <= rect.y and rect.y + rect.height <= height:
                        run("xdotool", "mousemove", "--window", win,
                            str(rect.x + rect.width//2), str(rect.y + rect.height//2), "click", "1")
                        time.sleep(.25)
                        return
                    # A partly clipped bottom edge still needs downward scroll.
                    # Using rect.y alone oscillates by one wheel notch.
                    run("xdotool", "mousemove", "--window", win, str(width // 2), str(height // 2),
                        "click", "5" if rect.y + rect.height > height else "4")
                    time.sleep(.15)
                raise AssertionError("Cannot expose " + prefix)
            status = wait(lambda: button("Folder scan details: Partial scan · 5 read issues"), "five permission issues")
            assert status.get_name().translate(BIDI) == "Folder scan details: Partial scan · 5 read issues"
            capture("footer.png")
            wait(lambda: button("View files in small; 248 B indexed; 24.8% of indexed scan"), "24.8% folder share")
            wait(lambda: button("View files in large; 752 B indexed; 75.2% of indexed scan"), "75.2% folder share")
            def dialog():
                return next((n for n in find("Folder scan details")
                             if n.get_role() == Atspi.Role.DIALOG), None)
            def focused(prefix):
                return any(n.get_state_set().contains(Atspi.StateType.FOCUSED)
                           for n in find(prefix))
            def visible_path_controls():
                return [n for n in find("Copy path: protected-") if n.get_role() == Atspi.Role.PUSH_BUTTON]
            assert not visible_path_controls() and not dialog()
            original = button("View files in small; 248 B indexed; 24.8% of indexed scan")
            original_y = original.get_component_iface().get_extents(Atspi.CoordType.SCREEN).y
            # Prove actual geometric ring hits through the modal's panel, not
            # merely that a tooltip is absent with the pointer on the footer.
            # The compact layout has a separately scrolling chart; the
            # normal layout always exposes both the chart and modal overlap.
            chart = wait(lambda: next((n for n in find("Folder usage chart")
                                      if n.get_role() == Atspi.Role.PANEL), None), "ring chart")
            chart_rect = chart.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
            click("Folder scan details: Partial scan")
            panel_rect = wait(dialog, "actual scan details dialog").get_component_iface().get_extents(
                Atspi.CoordType.SCREEN)
            wait(lambda: focused("Close scan details"), "initial modal focus")
            if motion_enabled:
                # Capture two settled pixel frames, not PNG container metadata.
                # No frame-timing claim depends on the Xvfb scheduling jitter.
                # The app's own process CPU ticks are a diagnostic, not a
                # cross-host performance budget or whole-desktop measurement.
                def pixel_signature():
                    frame = stage / "motion-settled.png"
                    run("import", "-window", win, str(frame))
                    return run("convert", str(frame), "-format", "%#", "info:",
                               capture_output=True, text=True).stdout
                def cpu_ticks():
                    fields = Path(f"/proc/{app.pid}/stat").read_text().rsplit(")", 1)[1].split()
                    return int(fields[11]) + int(fields[12])
                time.sleep(.35)
                before = pixel_signature()
                start = cpu_ticks()
                observed_at = time.monotonic()
                time.sleep(1.0)
                elapsed = time.monotonic() - observed_at
                ticks = cpu_ticks() - start
                assert before == pixel_signature(), "Modal did not settle to a stable rendered frame"
                print(f"Motion settled: identical modal pixels; process CPU {ticks} ticks across {elapsed:.3f}s idle (HZ={os.sysconf('SC_CLK_TCK')}).")
            run("xdotool", "key", "Tab")
            wait(lambda: focused("No read permission:"), "modal tab cycle")
            wait(lambda: button("No read permission: 5 issues"), "grouped cause")
            for name in BLOCKED_NAMES:
                wait(lambda name=name: button("Copy path: " + name), "group member")
            capture("modal.png")
            click("Copy path: protected-گزارش")
            def clipboard():
                result = subprocess.run(["xclip", "-selection", "clipboard", "-out"],
                                        capture_output=True, timeout=5)
                return result.returncode == 0 and result.stdout == os.fsencode(blocked)
            wait(clipboard, "exact mixed-script full path in private clipboard")
            wait(lambda: find("Path copied to clipboard."), "visible receipt inside dialog")
            click("Copy scan summary without paths")
            def summary_clipboard():
                result = subprocess.run(["xclip", "-selection", "clipboard", "-out"],
                                        capture_output=True, text=True, timeout=5)
                if result.returncode != 0:
                    return False
                text = result.stdout
                expected = (
                    "Pira scan summary (paths omitted)",
                    "Files indexed: 2",
                    "Logical bytes indexed: 1000",
                    "Read issues: 5",
                    "No read permission: 5",
                    "Path changed during scan: 0",
                    "Other read errors: 0",
                )
                return all(line in text for line in expected) and not any(
                    name in text for name in (str(stage), *BLOCKED_NAMES, "small/file", "large/file")
                )
            wait(summary_clipboard, "aggregate clipboard without source paths")
            wait(lambda: find("Summary copied without paths."), "summary clipboard feedback")
            click("No read permission:")
            wait(lambda: not visible_path_controls(), "collapsed group")
            click("No read permission:")
            wait(lambda: len(visible_path_controls()) == len(BLOCKED_NAMES), "expanded group")
            run("xdotool", "key", "Escape")
            wait(lambda: not dialog(), "Escape closes modal")
            wait(lambda: focused("Folder scan details: Partial scan"), "focus restored to status")
            after = wait(lambda: button("View files in small; 248 B indexed; 24.8% of indexed scan"), "same overview")
            assert after.get_component_iface().get_extents(Atspi.CoordType.SCREEN).y == original_y, "Opening modal changed overview scroll position"
            def tooltip_visible():
                # Read the rendered frame, because this canvas uses deferred
                # drawing rather than GPUI's ordinary hover/tooltip hit tests.
                # This unique line only appears in the partial-scan ring tip.
                frame = stage / "ring-hover-frame.png"
                enlarged = stage / "ring-hover-enlarged.png"
                run("import", "-window", win, str(frame))
                run("convert", str(frame), "-resize", "250%", str(enlarged))
                result = run("tesseract", str(enlarged), "stdout", "--psm", "11",
                             capture_output=True, text=True)
                return "unindexedsizesunknown" in re.sub(r"[^a-z]", "", result.stdout.lower())

            def move_to(point):
                run("xdotool", "mousemove", "--window", win, str(point[0]), str(point[1]))
                time.sleep(.25)

            points = []
            if os.environ.get("PIRA_COVERAGE_COMPACT") != "1":
                cx = chart_rect.x + chart_rect.width/2
                cy = chart_rect.y + chart_rect.height/2
                radius = min(chart_rect.width, chart_rect.height)/2 - 4
                # The inner band spans 36–64% of radius. Two distinct,
                # interior positions that the dialog really covers ensure
                # moving across the overlay can't resurrect a background tip.
                for degrees in (0, 30, 60, 90, 120, 150, 180, 210, 240, 270, 300, 330):
                    theta = math.radians(degrees)
                    x = round(cx + radius*.49*math.cos(theta))
                    y = round(cy + radius*.49*math.sin(theta))
                    if (panel_rect.x + 12 < x < panel_rect.x + panel_rect.width - 12
                            and panel_rect.y + 12 < y < panel_rect.y + panel_rect.height - 12
                            and 0 < x < width and 0 < y < height):
                        points.append((x, y))
                assert len(points) >= 2, "Modal does not overlap two visible ring sectors"
                move_to(points[0])
                wait(tooltip_visible, "real background ring tooltip before modal")
                capture("ring-tip-before-modal.png")
                move_to(points[1])
                wait(tooltip_visible, "second geometric ring tooltip")
            run("xdotool", "key", "Return")
            opened = wait(dialog, "keyboard reopens modal")
            if motion_enabled:
                def extent(node):
                    rect = node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    return rect.x, rect.y, rect.width, rect.height
                during = extent(opened)
                time.sleep(.25)
                assert during == extent(wait(dialog, "settled modal")), "Motion moved the panel hitbox"
                wait(lambda: focused("Close scan details"), "modal focus during and after motion")
            if points:
                assert not tooltip_visible(), "Ring tooltip remained visible on opening modal"
                for point in points[:2]:
                    move_to(point)
                    assert not tooltip_visible(), "Background ring tooltip opened over scan details modal"
                capture("ring-tip-suppressed.png")
            run("xdotool", "key", "shift+Tab")
            wait(lambda: focused("Copy scan summary without paths"), "reverse Tab reaches summary")
            click("Close scan details")
            wait(lambda: not dialog() and not visible_path_controls(), "closed dialog")
            if points:
                move_to(points[0])
                wait(tooltip_visible, "ring tooltip restored after closing modal")
                capture("ring-tip-restored.png")
                move_to((width-8, height-8))
                print("Native ring tooltip: actual hovered sector visible before dialog, suppressed during modal pointer movement, restored after close.")
            assert all(not os.access(path, os.R_OK) for path in blocked_paths), "App changed fixture permissions"
            for path in blocked_paths:
                path.chmod(0o700)  # fixture-only, to prove stale scan issues clear
            (root / "empty.txt").touch()  # synthetic zero-byte file; no storage allocation
            click("Rescan")
            wait(lambda: find("Scan complete"), "complete rescan")
            wait(lambda: not button("Folder scan details: Partial scan"), "clear stale partial status")
            wait(lambda: button("View files in small; 248 B indexed; 24.8% of indexed scan"), "rescan share")
            assert (root/"small/file").read_bytes() == b"a"*248
            assert (root/"large/file").read_bytes() == b"b"*752
            print("Native scan coverage: five grouped permission issues, 24.8/75.2% indexed shares, exact full path and path-free aggregate clipboard, group collapse/reopen, no permission changes, rescan clears stale issues.")
            wait(lambda: button("View Empty files · 1 indexed file · 0 B"), "zero-byte band")
            wait(lambda: button("View 1 B–<1 MiB · 2 indexed files · 1000 B"), "small-file band")
            click("View Empty files · 1 indexed file")
            wait(lambda: button("Clear size filter: Empty files"), "active size filter")
            wait(lambda: find("1 of 3 files"), "exact filtered count")
            def selected_row(name):
                return [n for n in find("Select " + name)
                        if n.get_role() == Atspi.Role.TOGGLE_BUTTON
                        and (n.get_name() or "").translate(BIDI) == "Select " + name]
            wait(lambda: len(selected_row("empty.txt")) == 1, "exact empty-file selection control")
            assert not selected_row("small/file") and not selected_row("large/file"), "unfiltered rows leaked"
            capture("size-filter.png")
            wait(lambda: focused("Clear size filter:"), "focus on clear filter")
            run("xdotool", "key", "Return")
            wait(lambda: not button("Clear size filter:"), "keyboard clears size filter")
            wait(lambda: any((n.get_name() or "") == "3 files" for n in tree(appnode())), "all three indexed files restored")
            assert (root / "empty.txt").stat().st_size == 0
            assert (root/"small/file").read_bytes() == b"a"*248
            assert (root/"large/file").read_bytes() == b"b"*752
            print("Native size distribution: true zero-byte and small-file counts, single click, exact filtered result, keyboard clear, unchanged fixtures.")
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
    binary = Path(sys.argv[1]).resolve(strict=True)
    if len(sys.argv) == 4 and sys.argv[2] == "--inside":
        drive(binary, Path(sys.argv[3]).resolve(strict=True))
        return
    assert os.getuid() != 0
    with tempfile.TemporaryDirectory(prefix="pira-coverage-", dir=os.getcwd()) as directory:
        stage = Path(directory).resolve()
        env = os.environ.copy()
        for key in ("DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS"):
            env.pop(key, None)
        for key, folder in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"),
                            ("XDG_CACHE_HOME", "cache"), ("XDG_STATE_HOME", "state"), ("XDG_RUNTIME_DIR", "runtime")):
            (stage/folder).mkdir(mode=0o700)
            env[key] = str(stage/folder)
        config = stage/"config/pira"
        config.mkdir(mode=0o700)
        theme = "dark" if os.environ.get("PIRA_COVERAGE_DARK") == "1" else "light"
        motion = "true" if os.environ.get("PIRA_COVERAGE_MOTION") == "1" else "false"
        (config/"appearance.json").write_text('{"theme_mode":"' + theme + '","motion":' + motion + '}')
        if path := os.environ.get("PIRA_COVERAGE_SCREENSHOTS"):
            assert Path(path).is_absolute()
            Path(path).mkdir(mode=0o700)
        (config/"skip-intro").touch()
        root = stage/"files"
        root.mkdir(mode=0o700)
        for folder, payload in (("small", b"a"*248), ("large", b"b"*752)):
            (root/folder).mkdir()
            (root/folder/"file").write_bytes(payload)
        blocked_paths = [root / name for name in BLOCKED_NAMES]
        for blocked in blocked_paths:
            blocked.mkdir(mode=0o700)
            blocked.chmod(0)
        env.update(GSETTINGS_BACKEND="memory", LIBGL_ALWAYS_SOFTWARE="1", **{ROOT_ENV: str(stage)})
        command = ["dbus-run-session", "--", "xvfb-run", "-a", "-s",
                   "-screen 0 1280x960x24 -nolisten tcp", sys.executable,
                   str(Path(__file__).resolve()), str(binary), "--inside", str(stage)]
        try:
            with subprocess.Popen(command, env=env, start_new_session=True) as process:
                try:
                    code = process.wait(timeout=150)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=5)
                    raise
                if code:
                    raise subprocess.CalledProcessError(code, command)
        finally:
            for blocked in blocked_paths:
                blocked.chmod(0o700)


if __name__ == "__main__":
    main()
