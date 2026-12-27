#!/usr/bin/env python3
"""Drive the real accessibility tree in an isolated Linux session."""
import argparse
from contextlib import ExitStack
import hashlib
from itertools import islice
import os
import re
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
    return [(str(p.relative_to(folder)), hashlib.sha256(p.read_bytes()).hexdigest())
            for p in sorted(folder.rglob("*")) if p.is_file()]


def drive(pid, stage, quick=None, screenshots=None, cleanup=False,
          live_browse=False, live_browse_indexed=False, catalog=False, visual_audit=False, compare_summary=False, file_types=False, health_volume=False, mixed_typography=False):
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

    def mapped_window():
        result = subprocess.run(["xdotool", "search", "--all", "--onlyvisible",
                                 "--pid", str(pid), "--name", "^Pira$"],
                                capture_output=True, text=True, timeout=5)
        if result.returncode not in (0, 1):
            result.check_returncode()
        windows = result.stdout.split()
        if len(windows) > 1:
            die("Expected exactly one Pira window on the private display")
        return windows[0] if len(windows) == 1 else None

    def send_key(key):
        xid = wait(mapped_window, "the mapped Pira window before keyboard input")
        subprocess.run(["xdotool", "windowfocus", "--sync", xid, "key", key],
                       check=True, timeout=7)

    if quick:
        def frame(name):
            if screenshots is None:
                return
            xid = subprocess.run(["xdotool", "search", "--all", "--onlyvisible",
                                  "--pid", str(pid), "--name", "^Pira$"],
                                 capture_output=True, text=True, check=True, timeout=5).stdout.split()
            if len(xid) != 1:
                die("No uniquely identified window for screenshot")
            subprocess.run(["import", "-window", xid[0], str(screenshots / f"{name}.png")],
                           check=True, timeout=7)

        marker = stage / "config/pira/skip-intro"
        help_label = "Open offline help (F1)"
        help_button = wait(lambda: find(help_label), "offline Help")
        palette_button = wait(lambda: find("Open command palette (Ctrl+K)"), "command palette")
        footer = wait(lambda: find("Choose a location to begin. No background scanning."),
                      "the quiet footer status")

        def bounds(item):
            return item.get_component_iface().get_extents(Atspi.CoordType.SCREEN)

        command_rect, help_rect, footer_rect = map(bounds, (palette_button, help_button, footer))
        assert command_rect.width > 0 and command_rect.height > 0, "Command button is clipped"
        assert abs(command_rect.y - help_rect.y) <= 2, "Header controls are misaligned"
        assert command_rect.y + command_rect.height < footer_rect.y, "Palette stayed in footer"
        assert not find("LOCAL PREVIEW"), "Redundant footer badge"
        click(palette_button)
        wait(lambda: find("Go to section"), "opening command palette from the header")
        send_key("Escape")
        wait(lambda: find(help_label) if not find("Go to section") else None,
             "closing command palette")
        def assert_sidebar_is_the_only_route():
            for old in ("Browse files", "Open Health", "Open Catalog", "Open Backups"):
                assert not find(old), f"Duplicate Overview navigation: {old}"
            for section in ("Files", "Health", "Catalog", "Backups"):
                wait(lambda: find(section), f"{section} in the sidebar")

        if quick == "first":
            click(wait(lambda: find("Open command palette (Ctrl+K)"), "command palette header"))
            dialog = wait(lambda: find("Go to section"), "the command palette")
            wait(lambda: find("Find a section", under=dialog), "the named query field")

            def selected(expected):
                matches = wait(lambda: find("Matching sections", under=find("Go to section")),
                               "named section results")
                names = [(node.get_name() or "") for node in tree(matches)
                         if node.get_state_set().contains(Atspi.StateType.SELECTED)]
                return names == [expected]

            wait(lambda: selected("Overview"), "Overview marked as the only selected result")
            send_key("Down")
            wait(lambda: selected("Files"), "Files marked selected after Down")
            send_key("Return")
            wait(lambda: find("Browse without scanning") if not find("Go to section") else None,
                 "Enter opens the same Files result")
            sidebar = wait(lambda: find("Workspace sections"), "section sidebar")
            click(wait(lambda: find("Overview", under=sidebar), "return from Files to Overview"))
            wait(lambda: find("Try sample"), "return to the first-run Overview")
            assert_sidebar_is_the_only_route()
            assert not marker.exists(), "Intro preference was written before explicit Skip"
            click(wait(lambda: find("Try sample"), "the Try sample button"))
            dialog = wait(lambda: find("Sample storage report"), "sample report dialog")
            wait(lambda: find("Scan folder", under=dialog), "sample next-step scan action")
            assert not find("Scan activity"), "Opening sample must not start a scan"
            frame("sample")
            click(wait(lambda: find("Open guide", under=dialog), "Open guide inside sample"))
            wait(lambda: find("Using Pira"), "offline guide dialog")
            frame("guide")
            send_key("Escape")
            wait(lambda: find("Try sample") if not find("Using Pira") else None,
                 "closing Help with Escape")
            send_key("F1")
            wait(lambda: find("Using Pira"), "opening Help by keyboard")
            send_key("Escape")
            click(wait(lambda: find("Skip intro") if not find("Using Pira") else None,
                       "Skip intro after closing Help"))
            wait(lambda: marker.is_file() and marker.stat().st_size == 0
                         and not find("Skip intro"),
                 "persisted Skip and hidden welcome")
            sample_entry = wait(lambda: find("Try sample"), "sample after dismissing intro")
            click(sample_entry)
            wait(lambda: find("Sample storage report"), "reopening the sample without scanning")
            send_key("Escape")
            wait(lambda: find("Try sample") if not find("Sample storage report") else None,
                 "returning to post-intro Overview")
            assert_sidebar_is_the_only_route()
            wait(lambda: find("Scan folder"), "primary Overview scan action")
            frame("no-scan-overview")
            for section in ("Health", "Catalog", "Backups"):
                click(wait(lambda: find(section), f"{section} sidebar button"))
                wait(lambda: (node := find(section)) and node.get_description() == "Current section",
                     f"{section} without a folder")
                assert not find("Scan activity"), f"Opening {section} started a folder scan"
            click(wait(lambda: find("Files"), "Files sidebar button"))
            wait(lambda: find("Browse without scanning"), "live folder choice on unscanned Files")
            wait(lambda: find("Scan folder"), "indexed folder choice on unscanned Files")
            assert not find("Scan activity"), "Opening unscanned Files started a folder scan"
            frame("no-scan-files")
            click(wait(lambda: find("Cleanup"), "Cleanup link"))
            wait(lambda: find("Find cleanup suggestions"), "pre-scan cleanup explanation")
            wait(lambda: find("Scan folder"), "cleanup folder choice")
            click(wait(lambda: find("Duplicates"), "Duplicates link"))
            wait(lambda: find("Find matching files"), "pre-scan duplicate explanation")
            wait(lambda: find("Scan folder"), "duplicate folder choice")
            print("Overview avoids duplicate navigation; no-scan sidebar routes and local actions work.")
            # The sidebar is its own scroll viewport. At the ordinary 800px
            # window height all navigation rows should fit, including Tools.
            def visible_in_sidebar(section):
                try:
                    nav = find("Workspace sections")
                    target = find(section, under=nav) if nav else None
                    if not target:
                        return None
                    r, region = bounds(target), bounds(nav)
                    return (r if r.height > 0 and region.height > 0
                            and r.y >= region.y and r.y + r.height <= region.y + region.height
                            else None)
                except GLib.Error:
                    return None

            wait(lambda: visible_in_sidebar("Tools"), "all navigation visible at normal height")
            xid, = subprocess.run(["xdotool", "search", "--all", "--onlyvisible",
                                   "--pid", str(pid), "--name", "^Pira$"],
                                  capture_output=True, text=True, check=True, timeout=5).stdout.split()
            geometry = dict(line.split("=", 1) for line in subprocess.run(
                ["xdotool", "getwindowgeometry", "--shell", xid], capture_output=True,
                text=True, check=True, timeout=5).stdout.splitlines() if "=" in line)
            subprocess.run(["xdotool", "windowsize", "--sync", xid, "880", "550"],
                           check=True, timeout=8)
            def compact_navigation():
                nav = find("Workspace sections")
                if not nav:
                    return None
                rect = bounds(nav)
                return rect if 0 < rect.height < 500 else None
            region = wait(compact_navigation, "compact navigation viewport")
            # GPUI returns window-relative extents even for SCREEN on this X11 backend.
            # Use the mapped window origin rather than clicking outside it after resize.
            main_before = bounds(wait(lambda: find("Find matching files"), "main content before sidebar scroll"))
            subprocess.run(["xdotool", "mousemove", "--window", xid, str(region.x + region.width // 2),
                            str(region.y + region.height // 2), "click", "--repeat", "16", "5"],
                           check=True, timeout=8)
            r = wait(lambda: visible_in_sidebar("Tools"), "Tools reachable by sidebar wheel at 880×550")
            main_after = bounds(wait(lambda: find("Find matching files"), "main content after sidebar scroll"))
            assert (main_before.x, main_before.y) == (main_after.x, main_after.y), "Sidebar wheel moved main content"
            subprocess.run(["xdotool", "mousemove", "--window", xid, str(r.x + r.width // 2),
                            str(r.y + r.height // 2), "click", "1"], check=True, timeout=5)
            wait(lambda: (node := find("Tools")) and node.get_description() == "Current section",
                 "ordinary mouse click on the visible Tools row")
            assert not find("Scan activity"), "Tools started a recursive scan"
            frame("compact-sidebar")
            send_key("ctrl+k")
            wait(lambda: find("Find a section"), "palette in compact window")
            subprocess.run(["xdotool", "type", "--clearmodifiers", "Overview"],
                           check=True, timeout=5)
            wait(lambda: find("Overview", under=find("Go to section")) if find("Go to section") else None,
                 "Overview palette result in the compact window")
            send_key("Return")
            wait(lambda: visible_in_sidebar("Overview"), "palette selection reveals the active navigation row")

            def go_tools(alias, clipboard=False):
                send_key("ctrl+k")
                wait(lambda: find("Find a section"), "compact palette")
                if clipboard:
                    subprocess.run(["xclip", "-selection", "clipboard", "-in", "-silent"],
                                   input=alias.encode(), check=True, timeout=5,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                    send_key("ctrl+v")
                else:
                    subprocess.run(["xdotool", "type", "--clearmodifiers", alias], check=True, timeout=5)
                wait(lambda: find("Tools", under=find("Go to section")) if find("Go to section") else None,
                     "Tools alias result")
                send_key("Return")
                wait(lambda: (node := find("Tools")) and node.get_description() == "Current section"
                     and visible_in_sidebar("Tools"), "alias opens same visible Tools row")
                assert find("List desktop apps"), "Apps inventory should remain explicit"
                assert find("List installed packages"), "Package inventory should remain explicit"

            go_tools("apps")
            go_tools("ابزار", clipboard=True)
            send_key("ctrl+k")
            wait(lambda: find("Find a section"), "return palette")
            subprocess.run(["xdotool", "type", "--clearmodifiers", "Overview"], check=True, timeout=5)
            wait(lambda: find("Overview", under=find("Go to section")) if find("Go to section") else None,
                 "Overview result")
            send_key("Return")

            def focused_section(name):
                try:
                    node = find(name)
                    return node and node.get_state_set().contains(Atspi.StateType.FOCUSED)
                except GLib.Error:
                    return False

            for _ in range(30):
                send_key("Tab")
                time.sleep(.08)
                if focused_section("Tools"):
                    break
            else:
                die("Tab could not focus Tools in the compact sidebar")
            wait(lambda: focused_section("Tools") and visible_in_sidebar("Tools"),
                 "keyboard-focused Tools is actually visible")
            send_key("shift+Tab")
            wait(lambda: focused_section("Organizer") and visible_in_sidebar("Organizer"), "reverse tab reveals Organizer")
            send_key("Tab")
            wait(lambda: focused_section("Tools") and visible_in_sidebar("Tools"), "forward tab reveals Tools")
            send_key("Return")
            wait(lambda: (node := find("Tools")) and node.get_description() == "Current section",
                 "keyboard activation of the visible Tools control")
            subprocess.run(["xdotool", "windowsize", "--sync", xid,
                            geometry["WIDTH"], geometry["HEIGHT"]], check=True, timeout=8)
            print("Sidebar compact navigation: normal fit, independent wheel, mouse, Tab/Shift+Tab visible focus, keyboard activation and Apps/ابزار aliases at 880×550.")

        else:
            assert marker.is_file(), "Skip marker disappeared on relaunch"
            assert not find("Skip intro"), "Intro returned after Skip"
            wait(lambda: find("Try sample"), "Sample remains available after Skip")
            click(wait(lambda: find(help_label), "Help after Skip"))
            wait(lambda: find("Using Pira"), "offline Help after Skip")
        return

    def current(label):
        node = find(label)
        return node if node and node.get_description() == "Current section" else None

    if health_volume:
        # Both paths belong to this disposable fixture. Health entry may list
        # device metadata, but this scenario never activates any SMART control.
        scan_root = stage / "fixture"
        selected_root = stage / "fixtures/volume-only"
        wait(lambda: find("Rescan"), "completed initial scan")
        click(wait(lambda: find("Health"), "Health section"))
        wait(lambda: current("Health"), "active Health section")

        def folder_is(path):
            node = find("Folder used for space")
            return node if node and str(path) in (node.get_description() or "") else None

        wait(lambda: folder_is(scan_root), "default scanned folder for volume space")
        click(wait(lambda: find("Read space"), "explicit volume read"))
        wait(lambda: find("Refresh space") and find("File entries (inodes)"),
             "initial filesystem sample")

        click(wait(lambda: find("Choose folder for space"), "independent volume folder picker"))
        wait(lambda: folder_is(selected_root) and find("Refresh space"),
             "explicit folder selected and read without scan")
        stats = os.statvfs(selected_root)

        def sample_matches():
            for node in tree(app()):
                name = node.get_name() or ""
                match = re.fullmatch(r"(\d+) available of (\d+) reported entries", name)
                if match:
                    available, total = map(int, match.groups())
                    return total == stats.f_files and 0 <= available <= total
                if name == "Not reported by this filesystem.":
                    return (stats.f_files in (0, 2**64 - 1) or
                            not (0 <= stats.f_favail <= stats.f_ffree <= stats.f_files))
            return False

        wait(sample_matches, "selected filesystem entry counts or truthful unknown")
        assert (stage / "picks.jsonl").read_text().splitlines(), "Folder picker did not return fixture"
        click(wait(lambda: find("Files"), "Files after independent volume read"))

        def indexed_rows():
            # typography::path_label wraps every displayed path in LRI/PDI.
            # Normalize just those display boundaries, as in the general
            # indexed Files smoke; the exact row name and role remain required.
            names = []
            try:
                for node in tree(app()):
                    name = node.get_name() or ""
                    if node.get_role() == Atspi.Role.TOGGLE_BUTTON and name.startswith("Select "):
                        names.append(name.removeprefix("Select ").removeprefix("\u2066").removesuffix("\u2069"))
            except GLib.Error:
                return None
            return sorted(names)

        original_names = ["read-only.txt", "small-sort.txt"]
        try:
            wait(lambda: current("Files") and find("2 files") and indexed_rows() == original_names,
                 "original indexed files remained available")
        except RuntimeError:
            # Relevant, synthetic-only diagnostics aid distinguishing a real
            # root replacement from an accessibility projection problem.
            print("Health-volume Files diagnostic: current Files =", bool(current("Files")),
                  "exact count label =", bool(find("2 files")), "rows =", indexed_rows(), file=sys.stderr)
            raise
        assert indexed_rows() == original_names, "Choosing a volume replaced the workspace scan"
        click(wait(lambda: find("Health"), "return to Health"))
        wait(lambda: folder_is(selected_root) and find("Refresh space"),
             "independent volume folder and reading retained")
        print("Health: chosen filesystem space was read without replacing original indexed files; no SMART probe.")
        return

    if file_types:
        wait(lambda: find("Rescan"), "completed file-type fixture scan")
        wait(lambda: current("Overview"), "active Overview")
        expected = [
            ("AI model formats", "weights.gguf", 1),
            ("Compiled files", "libfoo.so.1", 2),
            ("Fonts", "font.otf", 3),
            ("Databases & records", "records.jsonl", 4),
            ("Disk images", "disk.vhdx", 5),
            ("Other", "ambiguous.pt", 6),
        ]

        def type_row(name, value):
            node = find(name)
            description = node.get_description() or "" if node else ""
            return node if (f"{value} logical bytes;" in description
                            and f"{100 * value / 21:.1f}% of indexed logical size." in description) else None

        for name, _, value in expected:
            wait(lambda name=name, value=value: type_row(name, value), name + " exact composition bytes and share")
        # Check the real rendered legend geometry at wide/compact sizes.
        ids = subprocess.run(["xdotool", "search", "--all", "--onlyvisible", "--pid", str(pid),
                              "--name", "^Pira$"], capture_output=True, text=True, check=True, timeout=5).stdout.split()
        assert len(ids) == 1, "Expected one private file-type fixture window"
        xid = ids[0]
        subprocess.run(["xdotool", "windowfocus", "--sync", xid], check=True, timeout=5)
        for width, height, layout in ((1160, 850, "wide"), (880, 550, "compact")):
            subprocess.run(["xdotool", "windowsize", "--sync", xid, str(width), str(height)], check=True, timeout=5)
            for _ in range(45):
                heading = wait(lambda: find("Storage composition"), "composition title")
                rect = heading.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                if 95 <= rect.y <= 220:
                    break
                subprocess.run(["xdotool", "mousemove", "--window", xid,
                                str(width // 2 + 120), str(height // 2),
                                "click", "5" if rect.y > 220 else "4"], check=True, timeout=5)
                time.sleep(.18)
            else:
                die("Could not expose file-type composition")
            rows = [wait(lambda name=name, value=value: type_row(name, value), name)
                    .get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    for name, _, value in expected]
            assert all(r.x >= 0 and r.width > 0 and r.height > 0
                       and r.x + r.width <= width and r.y >= 0 and r.y + r.height <= height for r in rows)
            for index, a in enumerate(rows):
                for b in rows[index + 1:]:
                    assert a.x + a.width <= b.x or b.x + b.width <= a.x or a.y + a.height <= b.y or b.y + b.height <= a.y, "Overlapping file-type legend rows"
            if screenshots:
                subprocess.run(["xdotool", "mousemove", "--window", xid, str(width - 10), "10"], check=True, timeout=5)
                time.sleep(.15)
                subprocess.run(["import", "-window", xid, str(screenshots / f"file-types-{layout}.png")], check=True, timeout=8)
            print("File-type composition:", layout, [(r.x, r.y, r.width, r.height) for r in rows], flush=True)
        subprocess.run(["xdotool", "windowsize", "--sync", xid, "1160", "850"], check=True, timeout=5)

        click(wait(lambda: find("Files"), "Files section"))
        wait(lambda: current("Files"), "active Files")

        def visible_names():
            names = []
            known = {f"Select {name}" for _, name, _ in expected}
            for node in tree(app()):
                name = (node.get_name() or "").replace("⁦", "").replace("⁩", "")
                if node.get_role() == Atspi.Role.TOGGLE_BUTTON and name in known:
                    names.append(name.removeprefix("Select "))
            return names

        wait(lambda: visible_names() == [name for _, name, _ in reversed(expected)], "all six indexed files")
        for category, name, _ in expected:
            click(wait(lambda: find("Filter files by category"), "category filter"))
            click(wait(lambda category=category: find(category), category + " filter"))
            wait(lambda category=category: (node := find("Filter files by category")) and node.get_description() == category,
                 "selected category " + category)
            wait(lambda name=name: visible_names() == [name], "filtered file " + name)
        click(wait(lambda: find("Filter files by category"), "category filter"))
        click(wait(lambda: find("All categories"), "clear exact file-type filter"))
        wait(lambda: visible_names() == [name for _, name, _ in reversed(expected)], "all six files restored")
        print("File types: five new hints plus honest Other, exact bytes and shares, independent filters; fixture unchanged.")
        return

    if compare_summary:
        wait(lambda: find("Rescan"), "completed first synthetic scan")
        click(wait(lambda: find("Compare"), "Compare section"))
        wait(lambda: current("Compare"), "active Compare section")
        click(wait(lambda: find("Choose second folder"), "second folder picker"))
        expected_labels = (
            "Only first: 1 path; 3 B", "Only second: 1 path; 2 B",
            "Different size: 1 path; 1 B / 4 B",
            "Same size · unverified: 1 path; 3 B / 3 B",
        )
        for name in expected_labels:
            wait(lambda name=name: find(name), name)
        wait(lambda: find("Regular files only · Links skipped: 1 first / 1 second. Nested filesystems are not traversed."),
             "named exact comparison-link scope")
        wait(lambda: find("Sort by RELATIVE PATH: ascending"), "actual comparison rows")
        click(wait(lambda: find("Sort by STATUS: not sorted"), "status sort"))
        wait(lambda: find("Sort by STATUS: ascending"), "status sort applied")
        for name in expected_labels:
            wait(lambda name=name: find(name), "unchanged " + name)

        def compared_paths():
            paths = []
            for node in tree(app()):
                label = (node.get_name() or "").replace("\u2066", "").replace("\u2069", "")
                if label.startswith("Comparison path "):
                    paths.append(label.split(";")[0].removeprefix("Comparison path "))
            return paths

        wait(lambda: set(compared_paths()) == {"first.txt", "second.txt", "different.txt", "same.txt"},
             "all four actual comparison rows")
        click(wait(lambda: find(expected_labels[1]), "Only second filter"))
        wait(lambda: find("Showing 1 of 4 file paths") and compared_paths() == ["second.txt"],
             "Only second filtered exact row")
        click(wait(lambda: find("Sort by FIRST / SECOND: not sorted"), "sort filtered results"))
        wait(lambda: find("Sort by FIRST / SECOND: descending") and compared_paths() == ["second.txt"],
             "sort respects selected filter")
        click(wait(lambda: find("Show all paths"), "clear comparison filter"))
        wait(lambda: find("4 file paths") and set(compared_paths()) == {"first.txt", "second.txt", "different.txt", "same.txt"},
             "clear restores all actual rows and retained sort")
        wait(lambda: find("Sort by FIRST / SECOND: descending"), "sort preserved on clear")
        ids = subprocess.check_output(["xdotool", "search", "--all", "--onlyvisible",
                                        "--pid", str(pid), "--name", "^Pira$"], text=True).split()
        assert len(ids) == 1
        subprocess.run(["xdotool", "windowfocus", "--sync", ids[0]], check=True, timeout=5)
        click(wait(lambda: find(expected_labels[3]), "same-size unverified filter"))
        wait(lambda: find("Showing 1 of 4 file paths") and compared_paths() == ["same.txt"],
             "unverified same-size filter does not compare bytes")
        wait(lambda: (node if (node := find(expected_labels[3])) and
                      node.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
             "same-size filter retains keyboard focus")
        send_key("Return")
        wait(lambda: find("4 file paths") and len(compared_paths()) == 4, "same card toggles back to all")
        for name in expected_labels:
            wait(lambda name=name: find(name), "exact original total " + name)
        # Exclusions are a staged, exact scope edit. Cancel/invalid drafts
        # must not change the current four-row report or its selected sort.
        def open_exclusions(name):
            click(wait(lambda: find(name), name))
            wait(lambda: find("Exclude paths from comparison"), "named comparison scope dialog")
            wait(lambda: (node if (node := find("Exact relative path to exclude")) and
                          node.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
                 "scope entry automatically receives focus")

        def focus_path():
            # Use the real focus trap instead of assuming the text field
            # exposes a click action on every AT-SPI implementation.
            for _ in range(8):
                field = wait(lambda: find("Exact relative path to exclude"), "exact path input")
                if field.get_state_set().contains(Atspi.StateType.FOCUSED):
                    return
                send_key("Tab")
                time.sleep(0.12)
            die("Tab did not return to the exact exclusion input")

        def type_path(value):
            focus_path()
            send_key("ctrl+a")
            subprocess.run(["xdotool", "type", "--clearmodifiers", "--delay", "0", value],
                           check=True, timeout=5)

        open_exclusions("Exclude paths")
        type_path("../outside")
        click(wait(lambda: find("Add"), "attempt invalid parent path"))
        wait(lambda: find("Enter an exact relative path inside both folders, not an absolute path or parent path."),
             "parent path rejected in the modal")
        type_path("different.txt")
        click(wait(lambda: find("Add"), "stage exact file path"))
        wait(lambda: find("1 of 64 paths"), "one staged exclusion")
        send_key("Escape")
        wait(lambda: find("Exclude paths") and not find("Exclude paths from comparison"), "Escape cancels staged change")
        wait(lambda: find("4 file paths") and len(compared_paths()) == 4, "cancel preserved original comparison")
        wait(lambda: find("Sort by FIRST / SECOND: descending"), "cancel retained sort")
        open_exclusions("Exclude paths")
        type_path("different.txt")
        click(wait(lambda: find("Add"), "add valid path on both sides"))
        wait(lambda: find("1 of 64 paths"), "staged single exact path")
        type_path("different.txt")
        click(wait(lambda: find("Add"), "reject duplicate path"))
        wait(lambda: find("This path is already in the list."), "duplicate exclusion refused")
        # Clear the unadded duplicate text; nothing is silently discarded.
        focus_path()
        send_key("ctrl+a")
        send_key("BackSpace")
        click(wait(lambda: find("Apply and compare"), "apply exact exclusions"))
        wait(lambda: find("Excluded paths · 1") and find("3 file paths")
             and set(compared_paths()) == {"first.txt", "second.txt", "same.txt"},
             "comparison rescanned exact symmetric path exclusion")
        wait(lambda: find("Excluded paths: 1 · Files skipped: 1 first / 1 second · Folders skipped: 0 first / 0 second"),
             "actual per-side excluded path counts")
        click(wait(lambda: find("Refresh compare"), "rescan same pair"))
        wait(lambda: find("Excluded paths · 1") and find("3 file paths")
             and set(compared_paths()) == {"first.txt", "second.txt", "same.txt"},
             "same-pair scope retained")
        open_exclusions("Excluded paths · 1")
        def remove_exclusion():
            return next((n for n in tree(app()) if n.get_name() and
                         n.get_name().replace("\u2066", "").replace("\u2069", "") == "Remove exclusion different.txt"), None)
        click(wait(remove_exclusion, "remove applied exact exclusion"))
        wait(lambda: find("0 of 64 paths"), "empty draft")
        click(wait(lambda: find("Apply and compare"), "restore full comparison"))
        wait(lambda: find("Exclude paths") and find("4 file paths")
             and set(compared_paths()) == {"first.txt", "second.txt", "different.txt", "same.txt"},
             "full comparison restored after removing exclusion")
        print("Compare exclusions: invalid and duplicate paths rejected, Escape discarded draft, exact exclusion and rescan retained, removal restored rows.")
        # The second path is selected only by the strict private portal shim.
        import json
        assert [json.loads(line) for line in (stage / "picks.jsonl").read_text().splitlines()] == [
            ["Select the folder to compare", "compare-second"]]
        print("Compare metadata summary: four exact counts and per-side bytes; unverified equal-size group; filter/toggle/clear and size-sort preserve original totals.")
        return

    if mixed_typography:
        fixture = stage / "fixture"
        names = ("گزارش‌ها/Backup-۱۴۰۵ (v2).zip", "چک‌لیست ۱۲۳.txt",
                 "a-very-long-filename-with-repeated-report-sections-and-data.sqlite")
        wait(lambda: find("Rescan"), "completed private mixed-name scan")
        xid = wait(mapped_window, "private typography window")
        sidebar = wait(lambda: find("Workspace sections"), "named sidebar")
        click(wait(lambda: find("Files", under=sidebar), "Files section"))
        wait(lambda: current("Files"), "Files active")

        def bounds(node):
            return node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)

        def row_for(name):
            return find(f"Select \u2066{name}\u2069")

        def property_action(name):
            row = row_for(name)
            if row is None:
                return None
            r = bounds(row)
            for node in tree(app()):
                if node.get_name() != "File properties" or node.get_role() != Atspi.Role.PUSH_BUTTON:
                    continue
                b = bounds(node)
                if b.width > 0 and b.height > 0 and abs(b.y + b.height / 2 - r.y - r.height / 2) <= 6:
                    return node
            return None

        def dialog():
            return next((node for node in tree(app()) if node.get_role() == Atspi.Role.DIALOG
                         and node.get_name() == "File properties"), None)

        def frame(name):
            subprocess.run(["import", "-window", xid, str(screenshots / (name + ".png"))],
                           check=True, timeout=8)

        clip = ["xclip", "-selection", "clipboard", "-target", "UTF8_STRING"]
        for width, height in ((1160, 850), (880, 550)):
            subprocess.run(["xdotool", "windowsize", "--sync", xid, str(width), str(height)],
                           check=True, timeout=8)
            for name in names:
                row = wait(lambda: row_for(name), f"exact accessible path {name}")
                r = bounds(row)
                assert r.width > 0 and r.height > 0, f"{name} row is clipped"
            frame(f"files-{width}")
            for i, name in enumerate(names):
                click(wait(lambda: property_action(name), f"properties for {name}"))
                d = wait(dialog, f"properties dialog for {name}")
                path = str(fixture / name)
                wait(lambda: find(f"\u2066{path}\u2069", under=dialog()),
                     "original full path accessible in Properties")
                frame(f"properties-{width}-{i+1}")
                subprocess.run(clip + ["-in", "-silent"], input=b"disposable canary", check=True,
                               timeout=5, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                click(wait(lambda: find("Copy path", under=d), "Copy exact path"))
                def copied():
                    result = subprocess.run(clip + ["-out"], capture_output=True, timeout=2)
                    return result.returncode == 0 and result.stdout == os.fsencode(path)
                wait(copied, "raw path clipboard (no display bidi marks or truncation)")
                click(wait(lambda: find("Close", under=dialog()), "Close Properties"))
                wait(lambda: not dialog(), "closed Properties")
        click(wait(lambda: find("Cleanup", under=find("Workspace sections")), "Cleanup section"))
        wait(lambda: current("Cleanup"), "Cleanup active")
        frame("cleanup-880")
        heading = wait(lambda: find("Cleanup suggestions"), "accessible cleanup suggestions heading")
        assert heading.get_role() == Atspi.Role.HEADING, "Cleanup suggestions heading is not semantic"
        summary = wait(lambda: find("Copy cleanup summary without paths"), "read-only cleanup summary")
        assert summary.get_role() == Atspi.Role.PUSH_BUTTON
        assert "without file names or paths" in (summary.get_description() or ""), "Cleanup summary privacy hint missing"
        frame("cleanup-880")
        print("Native mixed paths: three exact filenames, full accessible Properties paths, raw clipboard bytes and 880/1160 screenshots. No mutation.")
        return

    if visual_audit:
        # Exact private process only; never capture the user's active window.
        # Health on a physical host may enumerate actual devices, so audit that
        # section only in the isolated CI worker, without clicking a probe.
        import json
        sections = ["Overview", "Files", "Cleanup", "Duplicates", "Compare",
                    "Space history", "Catalog", "Backups", "Remote", "Organizer", "Tools"]
        if os.environ.get("CIRCLECI") == "true":
            sections.insert(4, "Health")
        wait(lambda: find("Rescan"), "completed synthetic visual-audit scan")
        def private_window():
            result = subprocess.run(["xdotool", "search", "--all", "--onlyvisible",
                                     "--pid", str(pid), "--name", "^Pira$"],
                                    capture_output=True, text=True, timeout=5)
            ids = result.stdout.splitlines()
            if len(ids) > 1:
                die("Expected exactly one private audit window")
            return ids[0] if len(ids) == 1 else None
        xid = wait(private_window, "mapped visual-audit window")
        manifest = []
        for mode, control, width, height in (("dark", "Dark appearance", 1160, 850),
                                             ("light", "Light appearance", 880, 550)):
            subprocess.run(["xdotool", "windowsize", "--sync", xid, str(width), str(height)],
                           check=True, timeout=8)
            click(wait(lambda: find(control), control))
            prefs = stage / "config/pira/appearance.json"
            wait(lambda: json.loads(prefs.read_text()).get("theme_mode") == mode,
                 f"{mode} appearance")
            for section in sections:
                sidebar = wait(lambda: find("Workspace sections"), "named navigation")
                node = wait(lambda: find(section, under=sidebar), section)
                if node.get_description() != "Current section":
                    if width == 880:
                        # A clipped sidebar item is not a valid pointer target.
                        # Use the visible keyboard command-palette route.
                        click(wait(lambda: find("Open command palette (Ctrl+K)"), "command palette"))
                        dialog = wait(lambda: find("Go to section"), "command palette dialog")
                        wait(lambda: find("Find a section", under=dialog), "navigation query")
                        subprocess.run(["xdotool", "windowfocus", "--sync", xid, "type",
                                        "--clearmodifiers", section], check=True, timeout=8)
                        def exact_result():
                            container = find("Matching sections", under=find("Go to section"))
                            if not container:
                                return None
                            result = find(section, under=container)
                            return result
                        click(wait(exact_result, f"exact palette result {section}"))
                    else:
                        click(node)
                def scoped_current():
                    nav = find("Workspace sections")
                    found = find(section, under=nav) if nav else None
                    return found if found and found.get_description() == "Current section" else None
                try:
                    active = wait(scoped_current, f"{section} active")
                except RuntimeError:
                    subprocess.run(["import", "-window", xid, str(screenshots / "failure.png")],
                                   check=True, timeout=8)
                    print("Sidebar state:", [(v.get_name(), v.get_description())
                          for v in tree(find("Workspace sections")) if v.get_role() == Atspi.Role.PUSH_BUTTON])
                    raise
                bounds = active.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                assert bounds.width > 0 and bounds.height > 0
                name = f"{mode}-{width}-{section.lower().replace(' ', '-')}.png"
                subprocess.run(["import", "-window", xid, str(screenshots / name)],
                               check=True, timeout=8)
                manifest.append({"section": section, "theme": mode,
                                 "requested_width": width, "requested_height": height,
                                 "file": name})
        (screenshots / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"Native visual audit: {len(manifest)} private synthetic section screenshots; no SMART queries.")
        return

    if catalog:
        import json
        import sqlite3

        def click_visible(name):
            def window_id():
                ids = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(pid),
                                      "--name", "^Pira$"], capture_output=True, text=True, timeout=5)
                if ids.returncode not in (0, 1):
                    ids.check_returncode()
                windows = ids.stdout.split()
                if len(windows) > 1:
                    die("Expected one private Catalog window")
                return windows[0] if windows else None
            xid = wait(window_id, "mapped Catalog window")
            geometry = dict(line.split("=", 1) for line in subprocess.run(
                ["xdotool", "getwindowgeometry", "--shell", xid], capture_output=True,
                text=True, check=True, timeout=5).stdout.splitlines() if "=" in line)
            width, height = int(geometry["WIDTH"]), int(geometry["HEIGHT"])
            for _ in range(24):
                node = wait(lambda: find(name), name)
                try:
                    rect = node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                except GLib.Error:
                    continue
                if (0 < rect.x < width and rect.x + rect.width <= width and
                        rect.width > 0 and rect.height > 0 and
                        0 < rect.y and rect.y + rect.height < height - 20):
                    subprocess.run(["xdotool", "mousemove", "--window", xid,
                                    str(rect.x + rect.width // 2), str(rect.y + rect.height // 2),
                                    "click", "1"], check=True, timeout=5)
                    return
                subprocess.run(["xdotool", "mousemove", "--window", xid,
                                str(width * 3 // 4), str(height // 2),
                                "click", "5" if rect.y + rect.height >= height - 20 else "4"],
                               check=True, timeout=5)
                time.sleep(.12)
            die("Catalog action did not become visible: " + name)

        store = stage / "fixtures" / "catalog-store"
        assert not list(store.iterdir()), "Private fixture store already populated"
        wait(lambda: find("Open command palette (Ctrl+K)"), "ready Catalog navigation")
        send_key("ctrl+k")
        wait(lambda: find("Find a section"), "command palette")
        subprocess.run(["xdotool", "type", "--clearmodifiers", "Catalog"], check=True, timeout=5)
        wait(lambda: find("Catalog", under=find("Go to section")) if find("Go to section") else None,
             "Catalog palette result")
        send_key("Return")
        wait(lambda: current("Catalog"), "active Catalog section")
        wait(lambda: find("Find files without scanning again"), "Catalog purpose")
        wait(lambda: find("1 · Folder to index"), "Catalog first setup step")
        wait(lambda: find("2 · Catalog storage"), "Catalog private index setup step")
        assert not list(store.iterdir()), "Catalog setup created a store before explicit approval"
        click(wait(lambda: find("Choose indexed folder"), "catalog folder picker"))
        wait(lambda: list((stage / "picks.jsonl").read_text().splitlines()) if (stage / "picks.jsonl").exists() else None,
             "explicit root picker")
        click(wait(lambda: find("Choose private store"), "private store picker"))
        wait(lambda: find("Review refresh"), "explicit refresh review action")
        assert not list(store.iterdir()), "Selecting locations built an index"
        click_visible("Review refresh")
        wait(lambda: find("Scan and save index"), "refresh confirmation")
        assert not list(store.iterdir()), "Review wrote a database"
        click_visible("Not now")
        wait(lambda: find("Review refresh"), "dismissed refresh review")
        assert not list(store.iterdir()), "Dismissed review wrote a database"
        click_visible("Review refresh")
        click_visible("Scan and save index")
        wait(lambda: find("Index updated · 2 files"), "accessible exact completed count")
        dbs = list(store.glob("*.sqlite3"))
        assert len(dbs) == 1, "Expected one private catalog database"
        assert dbs[0].stat().st_mode & 0o777 == 0o600, "Catalog database not private"
        with sqlite3.connect(dbs[0].as_uri() + "?mode=ro", uri=True) as conn:
            rows = conn.execute("SELECT path, category, bytes FROM files ORDER BY path").fetchall()
            count, errors, truncated = conn.execute("SELECT entries, errors, truncated FROM state").fetchone()
        assert [(path, cat, int.from_bytes(size, "big")) for path, cat, size in rows] == [
            ("photo.png", "image", 5), ("گزارش.txt", "document", 3)]
        assert (count, errors, truncated) == (2, 0, 0)
        click_visible("Search catalog")
        wait(lambda: find("2 shown · 2 indexed"), "accessible saved result summary")
        assert not find("Scan activity"), "Catalog search started an ordinary scan"
        def saved_paths():
            prefix = "Saved file: "
            return [(n.get_name() or "").translate({0x2066: None, 0x2069: None})[len(prefix):]
                    for n in tree(app()) if (n.get_name() or "").startswith(prefix)]
        wait(lambda: saved_paths() == ["photo.png", "گزارش.txt"], "default largest first")
        snapshot = hashlib.sha256(dbs[0].read_bytes()).hexdigest()
        click_visible("Smallest first")
        click_visible("Search catalog")
        wait(lambda: saved_paths() == ["گزارش.txt", "photo.png"], "database smallest first")
        click_visible("100 MiB+")
        click_visible("Search catalog")
        wait(lambda: find("0 shown · 2 indexed"), "inclusive size floor excludes tiny files")
        wait(lambda: find("No saved files match. Change the search or filters, then select Search catalog."),
             "catalog empty result offers next step")
        click_visible("Under 1 MiB")
        click_visible("Search catalog")
        wait(lambda: find("2 shown · 2 indexed"), "small file range")
        click_visible("Any size")
        click_visible("Largest first")
        assert hashlib.sha256(dbs[0].read_bytes()).hexdigest() == snapshot, "Size/order searches changed the saved index"
        assert [json.loads(row) for row in (stage / "picks.jsonl").read_text().splitlines()] == [
            ["Select the indexed folder", "catalog"],
            ["Select the private catalog store", "catalog-store"],
        ]
        print("Native catalog refresh: pick, review and dismiss without writes; exact two-file SQLite index, private mode and read-only search.")
        rule_file = stage / "config/pira/category-rules/rules.json"
        expected_rule = b'{"version":1,"rules":[{"suffix":"png","category":"source"}]}'
        assert rule_file.read_bytes() == expected_rule
        before = hashlib.sha256(dbs[0].read_bytes()).hexdigest()
        click_visible("Review with saved rules")
        wait(lambda: find(".png → Source"), "exact saved category override")
        wait(lambda: find("Scan and save index"), "rule-aware confirmation")
        assert hashlib.sha256(dbs[0].read_bytes()).hexdigest() == before, "Review changed mutable index"
        click_visible("Not now")
        wait(lambda: find("Review with saved rules"), "rule review dismissed")
        assert hashlib.sha256(dbs[0].read_bytes()).hexdigest() == before
        click_visible("Review with saved rules")
        wait(lambda: find(".png → Source"), "reloaded exact review")
        click_visible("Scan and save index")
        wait(lambda: find("Index updated · 2 files"), "completed rule-aware refresh")
        with sqlite3.connect(dbs[0].as_uri() + "?mode=ro", uri=True) as conn:
            assert conn.execute("PRAGMA user_version").fetchone() == (2,)
            assert conn.execute("SELECT category_rules FROM state").fetchone() == (expected_rule,)
            assert conn.execute("SELECT path, category FROM files ORDER BY path").fetchall() == [
                ("photo.png", "source"), ("گزارش.txt", "document")]
        click_visible("Source")
        click_visible("Search catalog")
        wait(lambda: find("1 shown · 2 indexed"), "exact user-assigned category search")
        wait(lambda: find("User rules at last refresh: 1"), "visible provenance of rule-aware index")
        assert rule_file.read_bytes() == expected_rule, "Saved rule fixture was changed"
        assert not find("Scan activity"), "Catalog applied rules to normal scan instead"
        print("Native catalog rule refresh: exact opt-in review and dismissal, no writes before approval, versioned rule provenance and new category search.")
        return

    if live_browse:
        fixture = stage / "fixtures" / "browse"
        click(wait(lambda: find("Files"), "Files sidebar button"))
        wait(lambda: current("Files"), "active Files section")
        if live_browse_indexed:
            wait(lambda: find("Rescan"), "completed scan of the distinct indexed root")
        browse_label = "Browse live" if live_browse_indexed else "Browse without scanning"
        if live_browse_indexed:
            trigger = wait(lambda: find("Folder actions"), "compact folder actions control")
            assert not find("Browse live") and not find("Root properties") and not find("Choose folder")
            bounds = trigger.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
            assert bounds.width == 34 and bounds.height == 34, "folder action grid changed"
            # Xvfb lacks a window manager. AT-SPI activation alone does not
            # give the top-level window OS focus, so AccessKit correctly
            # withholds FOCUSED even when the menu has internal GPUI focus.
            # Focus the exact fixture window without moving any menu focus.
            xid = wait(mapped_window, "mapped Pira window before menu activation")
            subprocess.run(["xdotool", "windowfocus", "--sync", xid], check=True, timeout=5)
            assert subprocess.check_output(["xdotool", "getwindowfocus"], text=True, timeout=5).strip() == xid
            click(trigger)
            menu = wait(lambda: find("Folder actions menu"), "anchored folder menu")
            assert find("Root properties", under=menu) or find("Folder properties", under=menu)
            assert find("Copy folder path", under=menu) and find("Browse live", under=menu)
            assert find("Choose folder", under=menu)
            def menu_focus(label):
                node = find(label)
                return node if node and node.get_state_set().contains(Atspi.StateType.FOCUSED) else None
            wait(lambda: menu_focus("Root properties") or menu_focus("Folder properties"), "menu opens with Properties focused")
            send_key("Down")
            wait(lambda: menu_focus("Copy folder path"), "Down moves to copy folder path")
            send_key("Tab")
            wait(lambda: menu_focus("Choose folder"), "Tab cycles within folder actions")
            send_key("shift+Tab")
            wait(lambda: menu_focus("Copy folder path"), "Shift+Tab reverses within menu")
            send_key("End")
            wait(lambda: menu_focus("Browse live"), "End reaches last available action")
            send_key("Home")
            wait(lambda: menu_focus("Root properties") or menu_focus("Folder properties"), "Home returns to the first action")
            # Tab exits at the last item, Shift+Tab exits at the first.
            send_key("End")
            wait(lambda: menu_focus("Browse live"), "last action before forward Tab")
            send_key("Tab")
            wait(lambda: not find("Folder actions menu"), "Tab exits instead of trapping focus")
            wait(lambda: any(n.get_state_set().contains(Atspi.StateType.FOCUSED)
                             and (n.get_name() or "") not in ("", "Folder actions")
                             for n in tree(app())), "forward Tab lands on a control")
            click(wait(lambda: find("Folder actions"), "reopen for reverse Tab"))
            wait(lambda: menu_focus("Root properties") or menu_focus("Folder properties"), "first action before reverse Tab")
            send_key("shift+Tab")
            wait(lambda: not find("Folder actions menu"), "Shift+Tab exits instead of trapping focus")
            wait(lambda: any(n.get_state_set().contains(Atspi.StateType.FOCUSED)
                             and (n.get_name() or "") not in ("", "Folder actions")
                             for n in tree(app())), "reverse Tab lands on a control")
            click(wait(lambda: find("Folder actions"), "reopen for Escape"))
            wait(lambda: menu_focus("Root properties") or menu_focus("Folder properties"), "first action before Escape")
            send_key("Escape")
            wait(lambda: not find("Folder actions menu") and not find("Browse live"), "Escape closes menu")
            wait(lambda: (node if (node := find("Folder actions")) and
                          node.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
                 "menu dismissal restores trigger focus")
            send_key("Return")
            wait(lambda: find("Folder actions menu"), "keyboard reopens folder actions")
            # Scope must follow the indexed folder, not selection or a stale menu.
            send_key("Escape")
            click(wait(lambda: find("Folders"), "indexed folder mode"))
            indexed_root = stage / "indexed-fixture"
            indexed_before = fixture_state(indexed_root)
            for folder_name in ("Scope A", "گزارش"):
                def folder_target():
                    return next((node for node in tree(app()) if (node.get_name() or "").translate({0x2066: None, 0x2069: None}) == "Open folder " + folder_name), None)
                click(wait(folder_target, "indexed folder " + folder_name))
                click(wait(lambda: find("Folder actions"), "actions in current indexed subfolder"))
                scoped = wait(lambda: find("Folder actions menu"), "current folder actions menu")
                click(wait(lambda: find("Copy folder path", under=scoped), "copy scoped folder path"))
                def folder_scope_clipboard():
                    result = subprocess.run(["xclip", "-selection", "clipboard", "-o"], capture_output=True, timeout=2)
                    return result.returncode == 0 and result.stdout == os.fsencode(indexed_root / folder_name)
                wait(folder_scope_clipboard, "exact current folder path after switching scope")
                click(wait(lambda: find("Root"), "return to indexed root"))
                wait(folder_target, "restored indexed folder rows")
            assert fixture_state(indexed_root) == indexed_before, "folder commands changed indexed fixture"
            click(wait(lambda: find("Folder actions"), "reopen current root menu for live browse"))
            wait(lambda: find("Folder actions menu"), "current root menu before live browse")
            print("Indexed toolbar: keyboard traversal and focus restoration, exact two indexed folder scopes, unchanged fixture.")
        browse_action = wait(lambda: find(browse_label), "scan-free Browse action")
        click(browse_action)
        wait(lambda: find("Live folder"), "explicit live folder")

        def assert_live_controls():
            leaked = [name for name in ("Choose folder", "Scan folder", "Rescan") if find(name)]
            assert not leaked, f"Recursive scan actions leaked into Live Files: {leaked}"
            assert not find("Scan activity"), "Live Files started a recursive scan"

        assert_live_controls()
        wait(lambda: next((row for row in tree(app())
                          if (row.get_name() or "").startswith("Link · not followed:")), None),
             "link left unresolved")
        excluded = wait(lambda: next((row for row in tree(app())
                                     if row.get_description() == "Path unavailable as text"), None),
                        "non-UTF-8 path not offered for clipboard")
        assert not find("Copy path", under=excluded), "non-text path had a clipboard action"
        file = fixture / "گزارش-2026.txt"
        name = "nested fixture"

        def target(label, tail):
            for node in tree(app()):
                if node.get_name() == label and tail in (node.get_description() or ""):
                    return node
            return None

        def nav_button(label):
            return next((node for node in tree(app()) if node.get_name() == label
                         and node.get_role() == Atspi.Role.PUSH_BUTTON), None)

        def copy_path(file):
            clip = ["xclip", "-selection", "clipboard", "-target", "UTF8_STRING"]
            canary = b"pira disposable clipboard"
            subprocess.run(clip + ["-in", "-silent"], input=canary, check=True, timeout=5,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

            def clipboard_is(expected):
                result = subprocess.run(clip + ["-out"], capture_output=True, timeout=2)
                return result.returncode == 0 and result.stdout == expected

            wait(lambda: clipboard_is(canary), "fresh synthetic clipboard")
            click(wait(lambda: target("Copy path", file.name), f"Copy path for {file.name}"))
            wait(lambda: target("Path copied", file.name), f"Copied acknowledgement for {file.name}")
            wait(lambda: clipboard_is(os.fsencode(file)), "exact path in clipboard")

        # Ctrl+F belongs to the live pane, not the hidden indexed search.
        wait(lambda: find("Filter live folder"), "named live name filter")
        send_key("ctrl+f")
        wait(lambda: (field if (field := find("Filter live folder")) and
                      field.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
             "Ctrl+F focused the live filter")
        subprocess.run(["xdotool", "type", "--clearmodifiers", "2026"],
                       check=True, timeout=5)
        wait(lambda: find("1 of 7 entries"), "matching mixed-script file only")
        assert target("Copy path", file.name)
        assert not find(f"Open folder \u2066{name}\u2069")
        click(wait(lambda: nav_button("Refresh"), "refresh filtered folder"))
        wait(lambda: find("1 of 7 entries"), "refresh preserved name filter")
        click(wait(lambda: find("Clear filter"), "clear live search"))
        wait(lambda: find("7 of 7 entries"), "clear restored all loaded names")
        click(wait(lambda: find("Hide dotfiles"), "hide dotfiles"))
        wait(lambda: find("6 of 7 entries"), "hide dotfiles updated only presentation")
        assert not target("Copy path", ".hidden")
        click(wait(lambda: find("Show dotfiles"), "restore dotfiles"))
        wait(lambda: target("Copy path", ".hidden"), "hidden entry restored")
        click(wait(lambda: find("Name A–Z"), "reverse live name order"))
        wait(lambda: find("Name Z–A"), "reverse order indicator")
        click(wait(lambda: find("Name Z–A"), "restore live name order"))
        wait(lambda: find("Name A–Z"), "ascending indicator")
        send_key("ctrl+f")
        subprocess.run(["xdotool", "type", "--clearmodifiers", "not-in-fixture"],
                       check=True, timeout=5)
        wait(lambda: find("No matching entries. Clear the filter or show dotfiles."),
             "distinct no-match guidance")
        click(wait(lambda: find("Clear filter"), "restore the visible listing"))
        wait(lambda: find("7 of 7 entries"), "restored live entries")
        assert_live_controls()
        print("Live Files name filter: explicit Ctrl+F, refresh preserved query, clear, dotfile toggle, name order and no-match recovery.")

        copy_path(file)
        assert not any(nav_button(command) for command in ("Back", "Forward", "Up"))
        click(wait(lambda: find(f"Open folder \u2066{name}\u2069"), "actionable subfolder row"))
        copy_path(fixture / name / "child.txt")
        assert not target("Copy path", file.name), "root rows stayed in another folder"
        click(wait(lambda: nav_button("Refresh"), "refresh only the open live subfolder"))
        wait(lambda: target("Copy path", "child.txt"),
             "refresh cleared the copy acknowledgement and retained the child")
        assert not target("Copy path", file.name), "refresh left the live subfolder"
        assert_live_controls()
        send_key("alt+Left")
        wait(lambda: target("Copy path", file.name), "root after a single Back despite Refresh")
        assert not nav_button("Back"), "Refresh created a second history entry"
        assert not nav_button("Up"), "Up was offered beyond the chosen root"
        assert not target("Path copied", file.name), "copy feedback survived folder change"

        def here(folder):
            heading = find("Live folder")
            if not heading:
                return False
            expected = str(folder)
            description = heading.get_description()
            # The chooser may preserve one trailing slash on the selected root.
            return description == f"\u2066{expected}\u2069" or (
                folder == fixture and expected != "/" and description == f"\u2066{expected}/\u2069"
            )

        def live_status(label):
            return next((node for node in tree(app())
                         if node.get_role() == Atspi.Role.STATUS_BAR
                         and node.get_name() == label), None)

        def wait_live(callback, name):
            def observe():
                try:
                    return callback()
                except GLib.Error:
                    # AccessKit may retire a node during a live tree update.
                    # Reacquire on the next bounded poll; never waive the assertion.
                    return None
            try:
                return wait(observe, name)
            except RuntimeError:
                # Only this disposable app tree; prioritize navigation and status nodes.
                roles = {Atspi.Role.HEADING, Atspi.Role.PUSH_BUTTON, Atspi.Role.STATUS_BAR}
                try:
                    nodes = (node for node in islice(tree(app()), 240)
                             if node.get_role() in roles)
                    details = [(node.get_role_name(), (node.get_name() or "")[:120],
                                (node.get_description() or "")[:240])
                               for node in islice(nodes, 40)]
                    print("Live Files AT-SPI state:", details, file=sys.stderr)
                except GLib.Error as error:
                    print("Could not read Live Files AT-SPI state:", error, file=sys.stderr)
                raise

        empty_name = "temporary empty folder"
        empty = fixture / empty_name
        empty_status = "This folder is empty."
        failure_status = "Could not read the requested folder. Showing the previous listing."
        click(wait(lambda: find(f"Open folder \u2066{empty_name}\u2069"), "empty sibling folder"))
        wait_live(lambda: here(empty), "the exact empty sibling location")
        wait_live(lambda: live_status(empty_status), "the named empty status")
        assert not target("Copy path", file.name), "root listing stayed visible in the empty folder"
        assert not nav_button("Forward"), "a new visit did not discard old Forward history"
        click(wait(lambda: nav_button("Back"), "accessible Back"))
        wait_live(lambda: here(fixture) and target("Copy path", file.name),
                  "root location and listing before a failed history step")
        empty.rmdir()
        send_key("alt+Right")
        wait_live(lambda: live_status(failure_status), "the named failed Forward status")
        assert here(fixture), "failed history step changed the reported location"
        assert target("Copy path", file.name), "failed history step replaced the root listing"
        empty.mkdir()
        click(wait(lambda: nav_button("Forward"), "same Forward after failure"))
        wait_live(lambda: here(empty) and live_status(empty_status) and not live_status(failure_status),
                  "the retried empty sibling with the failure status cleared")
        send_key("alt+Up")
        wait(lambda: target("Copy path", file.name), "back at the chosen root with Alt+Up")
        assert not nav_button("Up"), "Up was offered beyond the chosen root"
        assert_live_controls()
        # Pagination holds the original directory stream, rather than repeatedly
        # walking the directory or claiming the first 256 names are complete.
        big = fixture / "many entries"
        click(wait(lambda: find("Open folder \u2066many entries\u2069"), "large direct folder"))
        first_page = "Page 1 · 256 of 256 loaded entries · more in this folder"
        last_page = "Page 2 · 1 of 1 loaded entries · last page"
        wait(lambda: find(first_page), "explicit partial page")
        click(wait(lambda: find("Next page"), "next direct page"))
        wait(lambda: find(last_page), "exact last page")
        assert not find("Next page"), "page offered after final entry"
        click(wait(lambda: nav_button("Refresh from start"), "restart paging"))
        wait(lambda: find(first_page), "first page restored")
        marker = big / "new-entry"
        marker.touch()
        try:
            click(wait(lambda: find("Next page"), "attempt stale continuation"))
            wait(lambda: find("Could not read the next page. Refresh from start to reload this folder."),
                 "detected mutated directory")
            assert find(first_page), "stale continuation replaced existing page"
            assert not find("Next page"), "stale cursor remained usable"
        finally:
            marker.unlink()
        click(wait(lambda: nav_button("Refresh from start"), "recover after change"))
        # The stale page label deliberately remains visible during refresh.
        # Wait for the new stream and enabled navigation, not the old count.
        wait_live(lambda: here(big) and find(first_page) and nav_button("Refresh")
                  and nav_button("Up") and find("Next page")
                  and not live_status("Reading folder…")
                  and not live_status("Could not read the next page. Refresh from start to reload this folder."),
                  "fresh usable page after directory changed")
        send_key("alt+Up")
        wait_live(lambda: here(fixture) and find("7 of 7 entries") and not nav_button("Up"),
                  "return to selected root")
        print("Live Files pagination: exact 256+1 entries, no next on final page, directory change rejected, refresh recovery.")
        back = "Back to indexed files" if live_browse_indexed else "Back to Files"
        click(wait(lambda: find(back), "return to the Files view"))
        return_control = "Rescan" if live_browse_indexed else "Browse without scanning"
        wait(lambda: find(return_control) if not find("Live folder") else None,
             "restore the same Files mode only after leaving Live Files")
        print("Live Files opened a subfolder, copied both exact paths, and stopped at the chosen root.")
        print(f"Live Files ({browse_label}) kept Back/Forward/Up within scope and retryable.")
        return

    if cleanup:
        fixture = stage / "fixture"
        wait(lambda: current("Overview"), "Overview before cleanup review")
        clip = ["xclip", "-selection", "clipboard", "-target", "UTF8_STRING"]
        def clipboard_is(expected):
            result = subprocess.run(clip + ["-out"], capture_output=True, timeout=2)
            return result.returncode == 0 and result.stdout == expected

        # The summary rows cover all matches, not just visible file rows.
        # The denominator excludes browser/protected/lookalike paths.
        py_bytes = sum((fixture / folder / "__pycache__/module.cpython-312.pyc").stat().st_size
                       for folder in ("نمونه-Alpha", "نمونه-Beta"))
        vite_bytes = (fixture / "vite-fixture/node_modules/.vite/deps/chunk.js").stat().st_size
        ruff_bytes = (fixture / "ruff-fixture/.ruff_cache/0.12.3/42").stat().st_size
        pytest_bytes = sum((fixture / "pytest-fixture/.pytest_cache/v/cache" / name).stat().st_size
                           for name in ("nodeids", "lastfailed"))
        total = py_bytes + vite_bytes + ruff_bytes + pytest_bytes
        def share_text(value, denominator=total):
            tenths = (value * 1000 + denominator // 2) // denominator
            if not tenths and value:
                return "<0.1%"
            if tenths == 1000 and value < denominator:
                return ">99.9%"
            return f"{tenths // 10}.{tenths % 10}%"

        # These are synthetic files only. The six exact planner matches
        # contribute once to Developer artifacts; installed toolchains are
        # separate home-location hints, not additional cleanup candidates.
        # Existing protected namespaces are measured separately; lookalikes and unmatched paths stay Other.
        indexed_files = [file for file in fixture.rglob("*") if file.is_file()]
        indexed_bytes = sum(file.stat().st_size for file in indexed_files)
        def purpose_matches(name, count, value):
            node = find(name)
            description = node.get_description() or "" if node else ""
            return node if (f"{value} logical bytes across {count} indexed files." in description
                            and f"{share_text(value, indexed_bytes)} of indexed logical size." in description) else None

        wait(lambda: purpose_matches("Developer artifacts", 6, total),
             "six precise developer artifact hints in Overview")
        tool_bytes = sum((fixture / relative).stat().st_size for relative in (
            ".rustup/toolchains/rustc", ".nvm/versions/node/node", ".cargo/bin/cargo-fixture"))
        wait(lambda: purpose_matches("Developer tool data", 3, tool_bytes),
             "three developer-tool files with exact byte count and indexed share")
        personal_bytes = (fixture / "اسناد/report.png").stat().st_size
        wait(lambda: purpose_matches("Personal folders", 1, personal_bytes),
             "one exact localized Documents location; disabled Downloads must not classify HOME")
        protected_groups = {
            "Browser-named locations": (".config/google-chrome", "Library/Caches/com.apple.Safari"),
            "Version control locations": (".git", ".nvm/.git"),
            "Other protected locations": (".local/share/Trash", "relocated-data/Trash", ".ssh"),
        }
        protected_count = protected_bytes = 0
        for group, prefixes in protected_groups.items():
            group_files = [f for f in indexed_files if any(f.is_relative_to(fixture / prefix) for prefix in prefixes)]
            group_bytes = sum(f.stat().st_size for f in group_files)
            wait(lambda: purpose_matches(group, len(group_files), group_bytes),
                 f"exact indexed protection partition: {group}")
            protected_count += len(group_files)
            protected_bytes += group_bytes
        wait(lambda: purpose_matches("Other / unclassified", len(indexed_files) - 10 - protected_count,
                                     indexed_bytes - total - personal_bytes - tool_bytes - protected_bytes),
             "unclassified remainder excludes protected paths and tool-location lookalikes")
        assert not find("Cache locations") and not find("Trash location"), "fixture invented native anchors"
        print("Purpose: exact artifact/tool-data/personal/protected/other partition.")

        # Verify all purpose rows stay aligned and inside the visible window,
        # without changing any data or using the user's theme/session.
        ids = subprocess.run(["xdotool", "search", "--all", "--onlyvisible", "--pid", str(pid),
                              "--name", "^Pira$"], capture_output=True, text=True, check=True,
                             timeout=5).stdout.split()
        assert len(ids) == 1
        xid = ids[0]
        subprocess.run(["xdotool", "windowfocus", "--sync", xid], check=True, timeout=5)
        def purpose_extent(name):
            node = wait(lambda: find(name), name)
            return node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
        def show_purpose(width, height):
            for _ in range(45):
                rect = purpose_extent("Space by purpose")
                if 95 <= rect.y <= 220:
                    return
                subprocess.run(["xdotool", "mousemove", "--window", xid,
                                str(width // 2 + 150), str(height // 2),
                                "click", "5" if rect.y > 220 else "4"],
                               check=True, timeout=5)
                time.sleep(.18)
            raise RuntimeError("Could not expose purpose panel title")
        def purpose_theme(mode):
            click(wait(lambda: find("Dark appearance" if mode == "dark" else "Light appearance"),
                       "purpose theme"))
            wait(lambda: json.loads((stage / "config/pira/appearance.json").read_text())
                 .get("theme_mode") == mode, "actual purpose appearance")
        import json
        for width, height, layout in ((1160, 850, "wide"), (880, 550, "compact")):
            subprocess.run(["xdotool", "windowsize", "--sync", xid, str(width), str(height)],
                           check=True, timeout=5)
            for mode in ("light", "dark"):
                purpose_theme(mode)
                show_purpose(width, height)
                names = ("Developer artifacts", "Developer tool data", "Personal folders",
                         "Browser-named locations", "Version control locations",
                         "Other protected locations", "Other / unclassified")
                rows = [purpose_extent(name) for name in names]
                assert all(r.x >= 0 and r.width > 0 and r.height > 0
                           and r.x + r.width <= width for r in rows)
                ordered = sorted(rows, key=lambda r: r.y)
                assert all(a.y + a.height <= b.y for a, b in zip(ordered, ordered[1:]))
                # Seven rows do not all fit in the compact viewport at once.
                # Scroll each offscreen group into view and verify its actual
                # bounds rather than pretending the panel has no overflow.
                for name in names:
                    for _ in range(45):
                        row = purpose_extent(name)
                        if 65 <= row.y and row.y + row.height <= height - 40:
                            break
                        subprocess.run(["xdotool", "mousemove", "--window", xid,
                                        str(width // 2 + 150), str(height // 2),
                                        "click", "5" if row.y + row.height > height - 40 else "4"],
                                       check=True, timeout=5)
                        time.sleep(.18)
                    else:
                        raise RuntimeError(f"Could not expose purpose row: {name}")
                show_purpose(width, height)
                if screenshots:
                    subprocess.run(["xdotool", "mousemove", "--window", xid,
                                    str(width - 10), "10"], check=True, timeout=5)
                    time.sleep(.25)
                    subprocess.run(["import", "-window", xid,
                                    str(screenshots / f"purpose-{layout}-{mode}.png")],
                                   check=True, timeout=8)
                print("Purpose visual:", layout, mode,
                      [(r.x, r.y, r.width, r.height) for r in ordered], flush=True)
        subprocess.run(["xdotool", "windowsize", "--sync", xid, "1160", "850"],
                       check=True, timeout=5)
        purpose_theme("light")
        # Purpose actions appear only for existing planner suggestions.
        artifact = wait(lambda: find("Developer artifacts"), "artifact review action")
        assert artifact.get_role() == Atspi.Role.PUSH_BUTTON
        assert "Review 6 existing cleanup suggestions." in (artifact.get_description() or "")
        for protected in ("Browser-named locations", "Version control locations", "Other protected locations", "Developer tool data"):
            node = wait(lambda: find(protected), protected)
            assert node.get_role() != Atspi.Role.PUSH_BUTTON, f"Noneligible purpose exposed review: {protected}"
        click(artifact)
        wait(lambda: current("Cleanup"), "artifact review opens Cleanup")
        wait(lambda: find("Purpose: Developer artifacts"), "exact artifact purpose filter")
        wait(lambda: find("Viewing Developer artifacts · 6 of 6 · largest first"),
             "only existing matching suggestions")
        clear_cleanup = wait(lambda: find("Clear cleanup purpose filter"), "clear Cleanup purpose")
        assert clear_cleanup.get_role() == Atspi.Role.PUSH_BUTTON
        assert not find("All suggestions · 6"), "recipe controls shown while purpose filter active"
        click(clear_cleanup)
        wait(lambda: find("All suggestions · 6"), "all suggestions restored")
        click(wait(lambda: find("Overview"), "return to Overview for Files drilldown"))
        print("Purpose cleanup: exact six existing suggestions, protected rows inert, clear restores all.")
        # Exact captured Other drilldown, not a whole-folder size heuristic.
        other = wait(lambda: find("Other / unclassified"), "unclassified drilldown row")
        assert other.get_role() == Atspi.Role.PUSH_BUTTON, "Other is not an accessible action"
        click(other)
        wait(lambda: current("Files"), "Other opens indexed Files")
        unclassified_count = len(indexed_files) - 10 - protected_count
        clear_name = "Clear purpose filter: Other / unclassified"
        wait(lambda: find(f"{unclassified_count} of {len(indexed_files)} files"),
             "exact indexed Other membership")
        wait(lambda: find(clear_name), "explicit purpose filter")
        click(wait(lambda: find("Overview"), "return to Overview"))
        click(wait(lambda: find("Files"), "return to filtered Files"))
        wait(lambda: find(clear_name) and find(f"{unclassified_count} of {len(indexed_files)} files"),
             "purpose filter persists across sections")
        wait(lambda: current("Files") and find("Search indexed files"), "active indexed Files before shortcut")
        # Separate window focus from un-targeted XTEST input. A chained
        # xdotool key can use the window stack and a different event path.
        subprocess.run(["xdotool", "windowfocus", "--sync", xid], check=True, timeout=5)
        focused = subprocess.check_output(["xdotool", "getwindowfocus"], text=True, timeout=5).strip()
        actual_pid = subprocess.check_output(["xdotool", "getwindowpid", focused], text=True, timeout=5).strip()
        assert int(focused) == int(xid) and int(actual_pid) == pid, "Wrong fixture focus"
        field = find("Search indexed files")
        focus_before = field.get_state_set().contains(Atspi.StateType.FOCUSED)
        subprocess.run(["xdotool", "key", "--clearmodifiers", "ctrl+f"], check=True, timeout=5)
        focus_reported = False
        try:
            wait(lambda: (field if (field := find("Search indexed files")) and
                          field.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
                 "Ctrl+F focuses indexed purpose search via un-targeted input")
            focus_reported = True
        except RuntimeError:
            pass  # Diagnose actual typing independently; retain the focus assertion below.
        subprocess.run(["xdotool", "type", "--clearmodifiers", "--delay", "0", ".rustup-other"],
                       check=True, timeout=5)
        wait(lambda: find(f"1 of {len(indexed_files)} files") and find("Select \u2066.rustup-other/unrelated\u2069"),
             "unrelated tool-looking path remains in Other")
        print("Focus telemetry: fixture window verified; before=", focus_before,
              "AT-SPI after=", focus_reported, "typed exact query passed", flush=True)
        assert focus_reported, "Functional query passed, but AT-SPI FOCUSED was not reported"
        send_key("ctrl+a")
        subprocess.run(["xdotool", "type", "--clearmodifiers", "--delay", "0", ".nvm/.git/config"],
                       check=True, timeout=5)
        wait(lambda: find(f"0 of {len(indexed_files)} files") and find(clear_name)
             and find("No matching unclassified files. Change the search or clear the purpose filter.")
             and not find("Select \u2066.nvm/.git/config\u2069"),
             "zero matches with purpose filter and protected path excluded from Other")
        click(wait(lambda: find(clear_name), "clear only the purpose filter"))
        wait(lambda: find(f"1 of {len(indexed_files)} files") and find("Select \u2066.nvm/.git/config\u2069"),
             "clearing purpose restores protected indexed path without clearing search")
        assert not find(clear_name)
        click(wait(lambda: find("Clear"), "clear test query"))
        wait(lambda: find(f"{len(indexed_files)} files"), "all indexed files after clearing")
        print("Purpose drilldown: exact captured membership, protected paths excluded, search and clear remain independent.")
        click(wait(lambda: find("Cleanup"), "Cleanup sidebar button"))
        wait(lambda: current("Cleanup"), "active Cleanup section")

        def group_matches(name, value):
            node = find(name)
            description = node.get_description() or "" if node else ""
            return node if (f"{value} logical bytes." in description
                            and f"{share_text(value)} of all suggested logical bytes." in description
                            and "No removal approval." in description) else None

        for name, value in (("All suggestions · 6", total), ("CPython · 2", py_bytes),
                            ("Vite · 1", vite_bytes), ("Ruff · 1", ruff_bytes), ("pytest · 2", pytest_bytes)):
            wait(lambda: group_matches(name, value), f"exact summary bytes and share for {name}")
        assert not find("Cargo · 0") and not find("npm · 0"), "Empty group was rendered"
        ids = subprocess.run(["xdotool", "search", "--all", "--onlyvisible", "--pid", str(pid), "--name", "^Pira$"], capture_output=True, text=True, check=True, timeout=5).stdout.split()
        assert len(ids) == 1, "No uniquely mapped Pira window for group keyboard test"
        subprocess.run(["xdotool", "windowfocus", "--sync", ids[0]], check=True, timeout=5)
        node = wait(lambda: group_matches("All suggestions · 6", total), "all suggestions summary")
        assert node.get_role() == Atspi.Role.TOGGLE_BUTTON, "Expected native group control"
        click(node)
        wait(lambda: (node if (node := find("All suggestions · 6")) and
                      node.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
             "summary row keyboard focus")
        send_key("Tab")
        wait(lambda: (node if (node := find("CPython · 2")) and
                      node.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
             "Tab focuses the next summary row")
        send_key("Return")
        def keyboard_group_selected():
            node = group_matches("CPython · 2", py_bytes)
            if not node or not node.get_state_set().contains(Atspi.StateType.FOCUSED) or "Currently viewing." not in (node.get_description() or ""):
                return None
            visible = [n.get_description() or "" for n in tree(app()) if n.get_name() in ("Show full path", "Hide full path")]
            return node if len(visible) == 2 and all(any(folder in path for path in visible) for folder in ("نمونه-Alpha", "نمونه-Beta")) else None
        wait(keyboard_group_selected, "keyboard-selected exact CPython group and rows")
        print("Cleanup groups: exact all-group logical bytes and shares, native keyboard filter.")
        for folder in ("نمونه-Beta", "نمونه-Alpha"):
            relative = f"{folder}/__pycache__/module.cpython-312.pyc"
            def row_button():
                for node in tree(app()):
                    description = node.get_description() or ""
                    if (node.get_name() == "Show full path"
                            and folder in description
                            and "module.cpython-312.pyc" in description
                            and "Match: CPython .pyc filename in __pycache__." in description
                            and "Unverified for removal." in description):
                        return node
                return None

            canary = f"synthetic clipboard before {folder}".encode()
            subprocess.run(clip + ["-in", "-silent"], input=canary, check=True, timeout=5,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            wait(lambda: clipboard_is(canary), "fresh synthetic clipboard value")
            click(wait(row_button, f"the distinct cleanup row for {folder}"))
            wait(lambda: find("Check disk space"), "named allocation inspection button")
            copy = wait(lambda: find("Copy path"), "named Cleanup Copy path button")
            assert folder in (copy.get_description() or ""), "wrong file described by Copy path"
            click(copy)
            wait(lambda: find("Copied"), "confirmation after copying the Cleanup path")
            wait(lambda: clipboard_is(os.fsencode(fixture / relative)),
                 f"exact clipboard bytes for {folder}")
        rendered_paths = [node.get_description() or "" for node in tree(app())
                          if node.get_name() in ("Show full path", "Hide full path")]
        assert len(rendered_paths) == 2, f"Unexpected Cleanup candidates: {rendered_paths!r}"
        assert all(any(name in path for name in ("نمونه-Alpha", "نمونه-Beta"))
                   for path in rendered_paths), f"Protected path suggested: {rendered_paths!r}"
        print("Cleanup excluded protected paths; named controls copied both exact paths.")
        click(wait(lambda: find("Vite · 1"), "one indexed Vite prebundle candidate"))
        def vite_candidate():
            return next((node for node in tree(app()) if node.get_name() == "Show full path" and
                         "vite-fixture" in (node.get_description() or "") and
                         "chunk.js" in (node.get_description() or "") and
                         "indexed, not read" in (node.get_description() or "") and
                         "Unverified for removal" in (node.get_description() or "")), None)
        click(wait(vite_candidate, "exact Vite artifact with indexed-marker evidence"))
        wait(lambda: find("Copy path"), "copy reviewed Vite path")
        click(wait(lambda: find("Copy path"), "copy exact Vite path"))
        wait(lambda: clipboard_is(os.fsencode(fixture / "vite-fixture/node_modules/.vite/deps/chunk.js")),
             "exact Vite artifact path")
        visible = [node.get_description() or "" for node in tree(app())
                   if node.get_name() in ("Show full path", "Hide full path")]
        assert len(visible) == 1 and "vite-fixture" in visible[0], "Unexpected Vite suggestions"
        print("Cleanup Vite: exact indexed-marker review, incomplete/protected lookalikes absent, no selected or removed files.")
        click(wait(lambda: find("pytest · 2"), "two marker-backed built-in pytest values"))
        def pytest_candidate(name):
            return next((node for node in tree(app()) if node.get_name() == "Show full path" and
                         f"pytest-fixture/.pytest_cache/v/cache/{name}" in (node.get_description() or "") and
                         "indexed, not read" in (node.get_description() or "") and
                         "Unverified for removal" in (node.get_description() or "")), None)
        for name in ("nodeids", "lastfailed"):
            click(wait(lambda: pytest_candidate(name), f"exact pytest built-in {name}"))
            click(wait(lambda: find("Copy path"), "copy exact pytest path"))
            wait(lambda: clipboard_is(os.fsencode(fixture / "pytest-fixture/.pytest_cache/v/cache" / name)),
                 f"exact pytest {name} artifact path")
        visible = [node.get_description() or "" for node in tree(app())
                   if node.get_name() in ("Show full path", "Hide full path")]
        assert len(visible) == 2 and all("pytest-fixture" in item for item in visible), "Unexpected pytest suggestions"
        print("Cleanup pytest: exact built-in test-state values, plugin/protected/nested/missing-marker files absent.")
        click(wait(lambda: find("Ruff · 1"), "one marker-backed Ruff cache entry"))
        def ruff_candidate():
            return next((node for node in tree(app()) if node.get_name() == "Show full path" and
                         "ruff-fixture" in (node.get_description() or "") and
                         "0.12.3/42" in (node.get_description() or "") and
                         "indexed, not read" in (node.get_description() or "") and
                         "Unverified for removal" in (node.get_description() or "")), None)
        click(wait(ruff_candidate, "exact Ruff cache with indexed evidence"))
        click(wait(lambda: find("Copy path"), "copy exact Ruff path"))
        wait(lambda: clipboard_is(os.fsencode(fixture / "ruff-fixture/.ruff_cache/0.12.3/42")),
             "exact Ruff cache path")
        visible = [node.get_description() or "" for node in tree(app())
                   if node.get_name() in ("Show full path", "Hide full path")]
        assert len(visible) == 1 and "ruff-fixture" in visible[0], "Unexpected Ruff hints"
        print("Cleanup Ruff: exact version/key and indexed markers, protected/lookalike paths absent, no file mutations.")
        # Copy deliberately reports all groups, not the active Ruff filter,
        # and excludes path names even though those are visible in the UI.
        click(wait(lambda: find("Copy cleanup summary without paths"), "path-free cleanup report"))
        wait(lambda: find("Summary copied without paths."), "summary copy confirmation")

        def summary_is_exact():
            result = subprocess.run(clip + ["-out"], capture_output=True, timeout=2)
            if result.returncode != 0:
                return False
            lines = result.stdout.decode("utf-8").splitlines()
            return (len(lines) == 12
                    and lines[0] == "Pira cleanup suggestions (review only)"
                    and lines[1] in ("Scan: complete within scanned scope",
                                     "Scan: partial; unvisited files unknown")
                    and re.fullmatch(r"Excluded folders: [0-9]+", lines[2])
                    and lines[3:] == [
                        "Desktop suggestions: 6",
                        f"Candidate logical bytes: {total}",
                        "Cargo: 0 files, 0 logical bytes",
                        f"CPython: 2 files, {py_bytes} logical bytes",
                        "npm: 0 files, 0 logical bytes",
                        f"Vite: 1 file, {vite_bytes} logical bytes",
                        f"Ruff: 1 file, {ruff_bytes} logical bytes",
                        f"pytest: 2 files, {pytest_bytes} logical bytes",
                        "No files selected or removed by this review. Logical bytes are not guaranteed reclaimable space.",
                    ])

        wait(summary_is_exact, "all group totals and no paths in copied summary")
        assert len([node for node in tree(app()) if node.get_name() in
                    ("Show full path", "Hide full path")]) == 1, "Copy reset the active filter"
        print("Cleanup summary: exact all-group counts/bytes, no path disclosure, active filter unchanged.")
        return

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
    wait(lambda: find("Space by purpose"), "purpose breakdown separate from file category")
    total = sum((stage / "fixture" / name).stat().st_size
                for name in ("read-only.txt", "small-sort.txt"))
    def exact_purpose_row():
        node = find("Other / unclassified")
        description = node.get_description() or "" if node else ""
        return node if (f"{total} logical bytes across 2 indexed files." in description
                        and "100.0% of indexed logical size." in description) else None
    wait(exact_purpose_row, "unclassified purpose row accounts for exact synthetic inventory")
    assert not find("Personal folders"), "Purpose invented a native user anchor for fixture"
    assert not find("Trash location"), "Purpose invented a native Trash anchor for fixture"
    assert not find("Cache locations"), "Purpose invented a native cache anchor for fixture"
    print("Purpose: exact observed logical size and 100% share; unsupported locations omitted.")
    other = wait(lambda: find("Other / unclassified"), "unclassified drilldown action")
    purpose_windows = subprocess.check_output(
        ["xdotool", "search", "--all", "--onlyvisible", "--pid", str(pid), "--name", "^Pira$"],
        text=True, timeout=5).split()
    assert len(purpose_windows) == 1, "Expected one private window for purpose drilldown"
    subprocess.run(["xdotool", "windowfocus", "--sync", purpose_windows[0]], check=True, timeout=5)
    click(other)
    wait(lambda: current("Files"), "Other opens Files")
    clear_name = "Clear purpose filter: Other / unclassified"
    wait(lambda: find(clear_name) and find("2 of 2 files"), "all synthetic Other files")
    wait(lambda: (node if (node := find(clear_name)) and
                  node.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
         "purpose clear button receives focus")
    send_key("Return")
    wait(lambda: find("2 files") if not find(clear_name) else None,
         "keyboard clears the exact purpose filter")
    def file_order():
        names = []
        for node in tree(app()):
            name = (node.get_name() or "").replace("\u2066", "").replace("\u2069", "")
            # Selection rows are buttons with aria_toggled, exposed by
            # AccessKit/AT-SPI as toggle buttons (not ordinary push buttons).
            if node.get_role() == Atspi.Role.TOGGLE_BUTTON and name in (
                "Select read-only.txt", "Select small-sort.txt"
            ):
                names.append(name.removeprefix("Select "))
        return names
    sort_button = wait(lambda: find("Sort by LOGICAL SIZE: descending"), "named descending size header")
    assert sort_button.get_role() == Atspi.Role.PUSH_BUTTON
    wait(lambda: file_order() == ["read-only.txt", "small-sort.txt"], "initial largest-first rows")
    # Activate the private X11 window before using AT-SPI; an inactive
    # window intentionally does not expose its internal focus as OS focus.
    sort_windows = subprocess.check_output(["xdotool", "search", "--all", "--onlyvisible",
                                            "--pid", str(pid), "--name", "^Pira$"], text=True).split()
    assert len(sort_windows) == 1
    subprocess.run(["xdotool", "windowfocus", "--sync", sort_windows[0]], check=True, timeout=5)

    def indexed_named(name):
        return next((node for node in tree(app())
                     if (node.get_name() or "").translate({0x2066: None, 0x2069: None}) == name), None)

    def indexed_geometry():
        try:
            extent = lambda node: node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
            name_header = find("Select all files")
            date_header = next((node for node in tree(app())
                                if (node.get_name() or "").startswith("Sort by MODIFIED:")), None)
            if name_header is None or date_header is None:
                return None
            name_x, date_x = extent(name_header).x, extent(date_header).x
            shapes = {}
            for name, modified in (("read-only.txt", "2001-09-09 01:46 UTC"),
                                   ("small-sort.txt", "2023-11-14 22:13 UTC")):
                row = indexed_named("Select " + name)
                action = indexed_named("Actions for " + name)
                date = find("Indexed modified time: " + modified)
                if row is None or action is None or date is None:
                    return None
                row, action, date = map(extent, (row, action, date))
                # Name selection and action targets fit within the same
                # inset 34 px surface; neither reflows the virtual 38 px pitch.
                if not (30 <= row.height <= 34 and action.width >= 30 and action.height == 30
                        and abs(row.x - name_x) <= 2 and abs(date.x - date_x) <= 2
                        and abs(row.y + row.height / 2 - action.y - action.height / 2) <= 2):
                    return None
                shapes[name] = (row.x, row.y, row.width, row.height)
            if abs(abs(shapes["read-only.txt"][1] - shapes["small-sort.txt"][1]) - 38) > 1:
                return None
            return shapes
        except (GLib.Error, AttributeError):
            return None

    def selection_exact(*names):
        # The visible counter and the actual toggled rows are independent
        # signals; focus or a highlight is not evidence of selection.
        rows = {name: indexed_named("Select " + name)
                for name in ("read-only.txt", "small-sort.txt")}
        if any(row is None for row in rows.values()):
            return False
        selected = {name for name, row in rows.items()
                    if row.get_state_set().contains(Atspi.StateType.PRESSED)}
        counter = find(f"{len(names)} selected") if names else None
        single_actions = bool(find("Selected file properties")) and bool(find("Copy selected file path"))
        no_single_actions = not find("Selected file properties") and not find("Copy selected file path")
        return (selected == set(names)
                and (single_actions if len(names) == 1 else no_single_actions)
                and (bool(counter) and bool(find("Clear selection")) if names
                     else not find("1 selected") and not find("2 selected")
                     and not find("Clear selection")))

    def pointer_click(node):
        rect = node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
        # GPUI's AT-SPI bounds are window-local on this X11 runner.
        subprocess.run(["xdotool", "mousemove", "--window", sort_windows[0],
                        str(rect.x + rect.width // 2), str(rect.y + rect.height // 2),
                        "click", "1"], check=True, timeout=5)

    before = wait(indexed_geometry, "inset indexed rows align with headers and 30 px action targets")
    click(wait(lambda: indexed_named("Select read-only.txt"), "select through inset row"))
    wait(lambda: selection_exact("read-only.txt"), "AT-SPI selects exact file and announces 1 selected")
    click(wait(lambda: find("Copy selected file path"), "contextual exact selected path action"))
    def selected_clipboard():
        result = subprocess.run(["xclip", "-selection", "clipboard", "-o"], capture_output=True, timeout=2)
        return result.returncode == 0 and result.stdout == os.fsencode(stage / "fixture" / "read-only.txt")
    wait(selected_clipboard, "selected path clipboard matches exact fixture")
    click(wait(lambda: find("Folder actions"), "folder menu with a file selected"))
    folder_menu = wait(lambda: find("Folder actions menu"), "scoped folder menu")
    click(wait(lambda: find("Copy folder path", under=folder_menu), "folder path distinct from selected file"))
    def folder_clipboard():
        result = subprocess.run(["xclip", "-selection", "clipboard", "-o"], capture_output=True, timeout=2)
        return result.returncode == 0 and result.stdout == os.fsencode(stage / "fixture")
    wait(folder_clipboard, "copy exact indexed root without extra separator")
    wait(lambda: selection_exact("read-only.txt") and not find("Folder actions menu"), "folder action leaves exact file selection intact")
    after = wait(indexed_geometry, "selected rows preserve pitch and alignment")
    # Selection adds its existing toolbar, so absolute row y may move. The
    # surface width/height and row-to-row pitch must remain unchanged.
    assert all((before[name][0], *before[name][2:]) == (after[name][0], *after[name][2:])
               for name in before), "Selection changed the row geometry"
    # Hover another row without selecting it; optional screenshots show the
    # restrained highlight and separated selected surface together.
    hover = after["small-sort.txt"]
    subprocess.run(["xdotool", "mousemove", "--window", sort_windows[0],
                    str(hover[0] + hover[2] // 2), str(hover[1] + hover[3] // 2)],
                   check=True, timeout=5)
    time.sleep(.2)
    wait(lambda: selection_exact("read-only.txt") and indexed_geometry(),
         "hover leaves exact selection and geometry intact")
    if screenshots:
        subprocess.run(["import", "-window", sort_windows[0], str(screenshots / "indexed-row-inset.png")],
                       check=True, timeout=7)

    def header_state(expected):
        header = find("Select all files")
        if not header or header.get_role() != Atspi.Role.CHECK_BOX:
            return False
        states = header.get_state_set()
        checked = states.contains(Atspi.StateType.CHECKED)
        mixed = states.contains(Atspi.StateType.INDETERMINATE)
        return (checked, mixed) == expected

    wait(lambda: header_state((False, True)), "one manual selection exposes a mixed header checkbox")
    pointer_click(wait(lambda: indexed_named("Select small-sort.txt"), "native second file target"))
    wait(lambda: selection_exact("read-only.txt", "small-sort.txt") and header_state((True, False)),
         "name click toggles second file and checks the header")
    click(wait(lambda: find("Select all files"), "checked select-all header"))
    wait(lambda: selection_exact() and header_state((False, False)), "checked header clears all")
    select_all = wait(lambda: find("Select all files"), "unchecked select-all header")
    assert select_all.get_component_iface().grab_focus(), "Select all must be keyboard focusable"
    wait(lambda: (node if (node := find("Select all files")) and
                  node.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
         "select-all header owns keyboard focus")
    send_key("space")
    wait(lambda: selection_exact("read-only.txt", "small-sort.txt") and header_state((True, False)),
         "keyboard header selects all current results")
    pointer_click(wait(lambda: find("Deselect file", under=indexed_named("Select read-only.txt")),
                       "deselect exact first file checkbox"))
    wait(lambda: selection_exact("small-sort.txt") and header_state((False, True)),
         "individual checkbox deselects and returns header to mixed")
    click(wait(lambda: find("Select all files"), "mixed select-all header"))
    wait(lambda: selection_exact("read-only.txt", "small-sort.txt") and header_state((True, False)),
         "mixed header selects all again")
    target = wait(lambda: indexed_named("Select read-only.txt"), "keyboard file target")
    assert target.get_component_iface().grab_focus(), "could not focus exact file target"
    wait(lambda: (node if (node := indexed_named("Select read-only.txt")) and
                  node.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
         "exact file receives keyboard focus")
    send_key("space")
    wait(lambda: selection_exact("small-sort.txt") and header_state((False, True)),
         "keyboard toggles off the exact focused file")
    clear = wait(lambda: find("Clear selection"), "clear inset row selection")
    assert clear.get_component_iface().grab_focus(), "Clear selection was not keyboard focusable"
    wait(lambda: (node if (node := find("Clear selection")) and node.get_state_set().contains(Atspi.StateType.FOCUSED) else None), "clear selection owns focus")
    send_key("Return")
    wait(lambda: selection_exact() and indexed_geometry(), "selection clear restores plain rows")
    wait(lambda: (node if (node := find("Search indexed files")) and node.get_state_set().contains(Atspi.StateType.FOCUSED) else None), "clear selection returns focus to stable search")
    print("Indexed row selection: exact states, tri-state select-all, name toggle, keyboard, scoped actions, hover, clear and unchanged row pitch.")

    def focused_sort(label):
        node = find(label)
        return node if node and node.get_state_set().contains(Atspi.StateType.FOCUSED) else None

    click(wait(lambda: find("Sort by LOGICAL SIZE: descending"), "current descending size header"))
    wait(lambda: find("Sort by LOGICAL SIZE: ascending"), "ascending sort after AT-SPI action")
    wait(lambda: file_order() == ["small-sort.txt", "read-only.txt"], "actual smallest-first rows")
    wait(lambda: focused_sort("Sort by LOGICAL SIZE: ascending"), "ascending header retains keyboard focus")
    send_key("Return")
    wait(lambda: find("Sort by LOGICAL SIZE: not sorted"), "third sort state restores original order")
    wait(lambda: file_order() == ["read-only.txt", "small-sort.txt"], "original indexed order restored")
    click(wait(lambda: find("Sort by LOGICAL SIZE: not sorted"), "restart size sort"))
    wait(lambda: find("Sort by LOGICAL SIZE: descending"), "descending sort after reset")
    modified = wait(lambda: find("Sort by MODIFIED: not sorted"), "indexed modified column on wide layout")
    click(modified)
    wait(lambda: find("Sort by MODIFIED: descending"), "newest-first state")
    wait(lambda: file_order() == ["small-sort.txt", "read-only.txt"], "newest-first indexed rows")
    wait(lambda: find("Indexed modified time: 2001-09-09 01:46 UTC"), "exact earlier indexed time")
    wait(lambda: find("Indexed modified time: 2023-11-14 22:13 UTC"), "exact later indexed time")
    wait(lambda: focused_sort("Sort by MODIFIED: descending"), "modified header retains keyboard focus")
    send_key("Return")
    wait(lambda: find("Sort by MODIFIED: ascending"), "oldest-first state")
    wait(lambda: file_order() == ["read-only.txt", "small-sort.txt"], "oldest-first indexed rows")
    xid = subprocess.run(["xdotool", "search", "--all", "--onlyvisible",
                          "--pid", str(pid), "--name", "^Pira$"],
                         capture_output=True, text=True, check=True, timeout=5).stdout.split()
    assert len(xid) == 1, "Expected one private sort test window"
    subprocess.run(["xdotool", "windowsize", "--sync", xid[0], "880", "550"], check=True, timeout=5)
    wait(lambda: find("Sort by MODIFIED: ascending"), "active modified sort stays visible in compact window")
    click(wait(lambda: find("Sort by LOGICAL SIZE: not sorted"), "switch to size sort at compact width"))
    wait(lambda: find("Sort by LOGICAL SIZE: descending"), "size sort active")
    wait(lambda: find("Sort by MODIFIED: not sorted"), "inactive modified sort stays reachable at compact width")
    def compact_headers_fit():
        name_node = find("Sort by NAME: not sorted")
        date_node = find("Sort by MODIFIED: not sorted")
        type_node = find("Sort by TYPE: not sorted")
        if name_node is None or date_node is None or type_node is None:
            return False
        # GPUI's private X11 backend reports window-relative SCREEN extents.
        try:
            name = name_node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
            date = date_node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
            kind = type_node.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
        except GLib.Error:
            return False
        return (name.width >= 70 and kind.width >= 56 and date.width >= 85 and
                name.x + name.width <= kind.x and kind.x + kind.width <= date.x
                and date.x + date.width <= 880)
    wait(compact_headers_fit, "compact name and modified headers fit without overlap")
    wait(indexed_geometry, "compact inset rows still align with column headers and action targets")
    click(wait(lambda: find("Sort by MODIFIED: not sorted"), "compact modified sort"))
    wait(lambda: find("Sort by MODIFIED: descending"), "modified sorting available at compact width")
    wait(lambda: file_order() == ["small-sort.txt", "read-only.txt"], "compact newest-first rows")
    subprocess.run(["xdotool", "windowsize", "--sync", xid[0], "1160", "800"], check=True, timeout=5)
    wait(lambda: find("Sort by MODIFIED: descending"), "modified sort preserved at wide width")
    click(wait(lambda: find("Sort by LOGICAL SIZE: not sorted"), "restore size sorting before search"))
    wait(lambda: find("Sort by LOGICAL SIZE: descending"), "largest-first sort restored")
    wait(lambda: file_order() == ["read-only.txt", "small-sort.txt"], "largest-first order restored")
    click(wait(lambda: find("Sort by TYPE: not sorted"), "type header"))
    wait(lambda: find("Sort by TYPE: ascending"), "extension ascending")
    click(wait(lambda: find("Sort by TYPE: ascending"), "ascending type header"))
    wait(lambda: find("Sort by TYPE: descending"), "extension descending")
    click(wait(lambda: find("Sort by TYPE: descending"), "descending type header"))
    wait(lambda: find("Sort by TYPE: not sorted"), "extension order reset")
    wait(lambda: file_order() == ["read-only.txt", "small-sort.txt"], "original order after type reset")
    click(wait(lambda: find("Sort by LOGICAL SIZE: not sorted"), "restore explicit size sort"))
    wait(lambda: find("Sort by LOGICAL SIZE: descending"), "explicit descending size restored")
    send_key("ctrl+f")
    wait(lambda: (field if (field := find("Search indexed files")) and
                  field.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
         "named indexed search receives Ctrl+F")
    subprocess.run(["xdotool", "type", "--clearmodifiers", "--delay", "0", "read-only"],
                   check=True, timeout=5)
    send_key("ctrl+a")
    subprocess.run(["xdotool", "type", "--clearmodifiers", "--delay", "0", "small-sort"],
                   check=True, timeout=5)
    wait(lambda: file_order() == ["small-sort.txt"], "only newest search result is visible")
    click(wait(lambda: find("Select all files"), "select all filtered results"))
    wait(lambda: find("1 selected") and header_state((True, False))
         and not indexed_named("Select read-only.txt")
         and indexed_named("Select small-sort.txt").get_state_set().contains(Atspi.StateType.PRESSED),
         "select-all applies only to the exact filtered result, never hidden rows")
    click(wait(lambda: find("Select all files"), "clear filtered selection"))
    wait(lambda: not find("1 selected") and header_state((False, False)), "filtered selection clears")
    send_key("ctrl+f")
    wait(lambda: (field if (field := find("Search indexed files")) and
                  field.get_state_set().contains(Atspi.StateType.FOCUSED) else None),
         "search regains focus after header selection")


    # Ctrl+K exercises the actual modal and input, with exact semantic labels
    # rather than OCR matching a background file-search hint.
    def palette_dialog():
        return next((n for n in tree(app()) if n.get_role() == Atspi.Role.DIALOG
                     and n.get_name() == "Go to section"), None)
    def palette_find(name):
        dialog = palette_dialog()
        return find(name, under=dialog) if dialog else None
    def palette_type(value):
        subprocess.run(["xdotool", "type", "--clearmodifiers", "--delay", "0", value],
                       check=True, timeout=5)
    def exact_palette_option(name):
        node = palette_find(name)
        return node if node and node.get_role() == Atspi.Role.LIST_ITEM else None
    def empty_palette():
        node = palette_find("No sections match. Change or clear the search.")
        return node if node and not palette_find("Matching sections") else None

    send_key("ctrl+k")
    wait(palette_dialog, "Ctrl+K opens command palette dialog")
    palette_type("SMART")
    wait(lambda: exact_palette_option("Health"), "English SMART alias in modal, not sidebar")
    send_key("ctrl+a")
    palette_type("zzzzaliasmiss")
    wait(empty_palette, "exact accessible palette empty-state and no result list")
    send_key("ctrl+a")
    subprocess.run(["xclip", "-selection", "clipboard", "-target", "UTF8_STRING", "-i"],
                   input="سلامت دیسک".encode(), check=True, timeout=5)
    send_key("ctrl+v")
    wait(lambda: exact_palette_option("Health"), "Persian Health alias in modal")
    send_key("Escape")
    wait(lambda: not palette_dialog() and current("Files") and file_order() == ["small-sort.txt"]
         and (field := find("Search indexed files"))
         and field.get_state_set().contains(Atspi.StateType.FOCUSED),
         "Escape restores original indexed search, exact result and focus")
    send_key("ctrl+a")
    send_key("BackSpace")
    wait(lambda: file_order() == ["read-only.txt", "small-sort.txt"], "keyboard clears restored search")
    palette_type("small-sort")
    wait(lambda: file_order() == ["small-sort.txt"], "search remains usable after closing modal")
    print("Native palette: English and Persian aliases, empty state, Escape and search focus passed.")
    click(wait(lambda: find("Clear"), "clear indexed search"))
    wait(lambda: file_order() == ["read-only.txt", "small-sort.txt"], "clear restores sorted inventory")
    assert (stage / "fixture" / "read-only.txt").stat().st_mtime_ns == 1000000000 * 10**9
    assert (stage / "fixture" / "small-sort.txt").stat().st_mtime_ns == 1700000000 * 10**9
    send_key("ctrl+k")
    wait(palette_dialog, "palette opens again")
    palette_type("zzzznomatch")
    wait(empty_palette, "no sections for unrelated query")
    send_key("Escape")
    wait(lambda: current("Files") and not palette_dialog(), "cancel without navigation")
    send_key("ctrl+k")
    wait(palette_dialog, "palette reopens")
    palette_type("saved file metadata")
    wait(lambda: exact_palette_option("Catalog"), "Catalog by searchable description")
    send_key("Return")
    wait(lambda: current("Catalog") and not palette_dialog(), "Enter opens selected section")
    print("Native palette: description search, canceled navigation and Enter passed.")
    click(wait(lambda: find("Open command palette (Ctrl+K)"), "the command palette button"))
    dialog = wait(lambda: find("Go to section"), "the Go to dialog")
    click(wait(lambda: find("Overview", under=dialog), "Overview inside the Go to dialog"))
    wait(lambda: current("Overview") if not find("Go to section") else None,
         "return to Overview after choosing from the modal")
    print("AT-SPI actions changed views through Files and Go to, and changed all three appearance modes.")

    if os.environ.get("CIRCLECI") == "true":
        # Only enumerate devices on the disposable CI host; read capacity for
        # the synthetic fixture volume, never issue a SMART or device command.
        click(wait(lambda: find("Health"), "Health section"))
        wait(lambda: current("Health"), "Health active")
        click(wait(lambda: find("Read space"), "explicit fixture capacity read"))
        wait(lambda: find("File entries (inodes)"), "filesystem entry accounting")
        stats = os.statvfs(stage / "fixture")
        def inode_reading():
            names = [(node.get_name() or "") for node in tree(app())]
            for name in names:
                match = re.fullmatch(r"(\d+) available of (\d+) reported entries", name)
                if match:
                    available, total = map(int, match.groups())
                    assert total == stats.f_files and 0 <= available <= total
                    return True
            return (stats.f_files == 0 or stats.f_files == 2**64 - 1 or
                    not (0 <= stats.f_favail <= stats.f_ffree <= stats.f_files)) and "Not reported by this filesystem." in names
        wait(inode_reading, "actual selected-filesystem accounting or truthful unavailable state")
        print("Health capacity: native filesystem entry counts read from synthetic fixture; no SMART probe.")

    windows = subprocess.run(["xdotool", "search", "--all", "--onlyvisible",
                              "--pid", str(pid), "--name", "^Pira$"],
                             capture_output=True, text=True, check=True, timeout=5).stdout.split()
    if len(windows) != 1:
        die("Expected exactly one Pira window on the private display")
    subprocess.run(["xdotool", "windowfocus", "--sync", windows[0]], check=True, timeout=5)

    def press(key):
        subprocess.run(["xdotool", "key", "--clearmodifiers", key], check=True, timeout=5)

    def control(name, role, *, modal=True, focused=False):
        try:
            root_node = app()
            if modal:
                root_node = next(
                    (node for node in tree(root_node)
                     if node.get_role() == Atspi.Role.DIALOG and node.get_name() == "Add server"),
                    None,
                )
            return next((node for node in tree(root_node)
                         if node.get_role() == role and node.get_name() == name
                         and (not focused or node.get_state_set().contains(Atspi.StateType.FOCUSED))), None)
        except GLib.Error:
            return None

    def focus_is(name, role=Atspi.Role.ENTRY, *, modal=True):
        wait(lambda: control(name, role, modal=modal, focused=True), f"focus on {name}")

    click(wait(lambda: find("Remote"), "Remote sidebar button"))
    wait(lambda: current("Remote"), "active Remote section")
    trigger = "+ Add server"
    click(wait(lambda: control(trigger, Atspi.Role.PUSH_BUTTON, modal=False), "Add server button"))
    wait(lambda: control("Add server", Atspi.Role.DIALOG), "Add server dialog")
    focus_is("Hostname or IP")
    assert control("SSH username", Atspi.Role.ENTRY), "SSH username is not an entry"
    assert not control("Port (optional)", Atspi.Role.ENTRY), "Advanced port is expanded by default"
    press("shift+Tab")
    focus_is("Review server", Atspi.Role.PUSH_BUTTON)
    press("Tab")
    focus_is("Hostname or IP")
    press("Tab")
    focus_is("SSH username")
    press("Tab")
    focus_is("Advanced connection options", Atspi.Role.PUSH_BUTTON)
    press("Return")
    wait(lambda: control("Port (optional)", Atspi.Role.ENTRY), "expanded port entry")
    press("Tab")
    focus_is("Port (optional)")
    press("Tab")
    focus_is("Starting folder (optional)")
    press("Escape")
    wait(lambda: not control("Add server", Atspi.Role.DIALOG), "Add server dismissed")
    focus_is(trigger, Atspi.Role.PUSH_BUTTON, modal=False)
    print("Remote named its blank entries and passed Tab wrap, Advanced and Escape without a connection.")

    # Invalid fields must produce specific accessible recovery text before
    # reading host keys or attempting any connection.
    click(wait(lambda: control(trigger, Atspi.Role.PUSH_BUTTON, modal=False), "reopen Add server"))
    focus_is("Hostname or IP")
    def type_focused(text):
        press("ctrl+a")
        subprocess.run(["xdotool", "type", "--clearmodifiers", text], check=True, timeout=5)
    def review_from_user():
        press("shift+Tab")
        focus_is("Hostname or IP")
        press("shift+Tab")
        focus_is("Review server", Atspi.Role.PUSH_BUTTON)
        press("Return")
    def status(message):
        wait(lambda: control(message, Atspi.Role.STATUS_BAR), "server status: " + message)

    type_focused("ssh://example.invalid")
    press("Tab")
    focus_is("SSH username")
    type_focused("alice")
    review_from_user()
    status("Enter a hostname or IP address without ssh://, a username or a port.")
    press("Tab")
    focus_is("Hostname or IP")
    type_focused("example.invalid")
    press("Tab")
    focus_is("SSH username")
    type_focused("invalid user")
    review_from_user()
    status("Enter an SSH username using letters, numbers, dots, underscores, hyphens or @.")
    press("Tab")
    focus_is("Hostname or IP")
    press("Tab")
    focus_is("SSH username")
    type_focused("alice")
    review_from_user()
    status("Choose a known_hosts file containing a host key you verified independently.")
    press("Tab")
    focus_is("Hostname or IP")
    press("Tab")
    focus_is("SSH username")
    press("Tab")
    focus_is("Advanced connection options", Atspi.Role.PUSH_BUTTON)
    if not control("Port (optional)", Atspi.Role.ENTRY):
        press("Return")
        wait(lambda: control("Port (optional)", Atspi.Role.ENTRY), "expanded port field")
    press("Tab")
    focus_is("Port (optional)")
    type_focused("65536")
    press("shift+Tab")
    focus_is("Advanced connection options", Atspi.Role.PUSH_BUTTON)
    press("shift+Tab")
    focus_is("SSH username")
    review_from_user()
    status("Enter a port between 1 and 65535.")
    press("Escape")
    wait(lambda: not control("Add server", Atspi.Role.DIALOG), "invalid server dialog dismissed")
    focus_is(trigger, Atspi.Role.PUSH_BUTTON, modal=False)
    print("Remote field validation: exact accessible host, username, port and host-key recovery; no connection.")

    provider = ("pacman" if Path("/usr/bin/pacman").is_file()
                else "dpkg" if Path("/usr/bin/dpkg-query").is_file() else None)
    if provider:
        # Tools can be clipped below the scrollable sidebar viewport.
        click(wait(lambda: find("Open command palette (Ctrl+K)"), "the command palette button"))
        wait(lambda: find("Find a section", under=find("Go to section"))
             if find("Go to section") else None, "the palette query field")
        subprocess.run(["xdotool", "type", "--clearmodifiers", "Tools"], check=True, timeout=5)
        wait(lambda: find("Tools", under=find("Go to section"))
             if find("Go to section") else None, "Tools in the palette results")
        press("Return")
        wait(lambda: find("List installed packages") if not find("Go to section") else None,
             "the Tools package inventory control")
        check_package_review(provider, find, click, lambda: (
            node.get_name() for node in tree(app()) if node.get_role() == Atspi.Role.STATUS_BAR
        ))
    else:
        print("Tools inventory skipped: no supported native package provider.")


def check_package_review(provider, find, click, status_labels):
    import re

    orphan_button = "Review orphan packages"
    orphan_result = "Orphan candidates · pacman"
    empty_orphans = "No orphan candidates reported by pacman."

    def counts():
        return [int(label.split()[0]) for label in status_labels()
                if re.fullmatch(r"(0|[1-9][0-9]*) results", label or "")]

    assert not any(find(f"Installed packages · {name}") for name in ("dpkg", "pacman")), (
        "Package inventory ran on navigation"
    )
    assert not find(orphan_button) and not find(orphan_result), "Orphan review ran or was offered early"
    click(wait(lambda: find("List installed packages"), "read-only package inventory button"))
    wait(lambda: find(f"Installed packages · {provider}") and counts(), "native package count")
    if provider == "dpkg":
        assert not find(orphan_button), "Orphan query offered on dpkg"
    else:
        assert not find(orphan_result), "Orphan query ran before explicit action"
        click(wait(lambda: find(orphan_button), "explicit pacman orphan review button"))
        result = wait(lambda: find(orphan_result) and counts(), "pacman orphan review result")
        assert len(result) == 1, "Ambiguous orphan result count"
        if result[0] == 0:
            wait(lambda: find(empty_orphans), "explicit no-orphans message")
        else:
            assert not find(empty_orphans), "Nonempty result reports no orphan candidates"
        assert not find(orphan_button), "Orphan review action remained on its result"
    print(f"Tools checked explicit {provider} actions and package count labels.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda x: Path(x).resolve(strict=True))
    parser.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--quick-start", action="store_true")
    parser.add_argument("--cleanup", action="store_true")
    parser.add_argument("--file-types", action="store_true")
    parser.add_argument("--health-volume", action="store_true")
    parser.add_argument("--catalog", action="store_true")
    parser.add_argument("--compare-summary", action="store_true")
    parser.add_argument("--mixed-typography", action="store_true")
    parser.add_argument("--visual-audit", action="store_true", help="capture every available synthetic section in two layouts")
    parser.add_argument("--live-browse", action="store_true")
    parser.add_argument("--live-browse-indexed", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--screenshots", type=lambda x: Path(x).resolve())
    args = parser.parse_args()
    if sum((args.quick_start, args.cleanup, args.live_browse, args.live_browse_indexed, args.catalog, args.visual_audit, args.compare_summary, args.file_types, args.health_volume, args.mixed_typography)) > 1:
        parser.error("Choose only one specialized smoke scenario")
    if (args.visual_audit or args.mixed_typography) and args.screenshots is None:
        parser.error("Visual scenarios require an unused --screenshots directory")
    if not args.inside:
        env = os.environ.copy()
        for name in ("DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS",
                     "HYPRLAND_INSTANCE_SIGNATURE", "AT_SPI_BUS_ADDRESS"):
            env.pop(name, None)
        if args.live_browse:
            scenarios = ("--live-browse", "--live-browse-indexed")
        elif args.live_browse_indexed:
            scenarios = ("--live-browse-indexed",)
        elif args.quick_start:
            scenarios = ("--quick-start",)
        elif args.cleanup:
            scenarios = ("--cleanup",)
        elif args.file_types:
            scenarios = ("--file-types",)
        elif args.health_volume:
            scenarios = ("--health-volume",)
        elif args.catalog:
            scenarios = ("--catalog",)
        elif args.compare_summary:
            scenarios = ("--compare-summary",)
        elif args.mixed_typography:
            scenarios = ("--mixed-typography",)
        elif args.visual_audit:
            scenarios = ("--visual-audit",)
        else:
            scenarios = (None,)
        failures = []
        for scenario in scenarios:
            with tempfile.TemporaryDirectory(prefix="pira-atspi-") as scratch:
                env["PIRA_ATSPI_SMOKE_ROOT"] = scratch
                env["TMPDIR"] = scratch
                env["XDG_RUNTIME_DIR"] = str(Path(scratch) / "runtime")
                Path(env["XDG_RUNTIME_DIR"]).mkdir(mode=0o700)
                command = ["dbus-run-session", "--", "xvfb-run", "-a", "-s",
                           "-screen 0 1280x960x24 -nolisten tcp", sys.executable,
                           str(Path(__file__).resolve()), str(args.binary), "--inside"]
                if scenario:
                    command.append(scenario)
                if args.screenshots and scenario != "--live-browse-indexed":
                    command.extend(["--screenshots", str(args.screenshots)])
                try:
                    subprocess.run(command, env=env, check=True, timeout=120)
                except (subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
                    label = scenario or "general"
                    print(f"AT-SPI {label} failed: {error}", file=sys.stderr)
                    failures.append(label)
        if failures:
            die("Failed AT-SPI scenarios: " + ", ".join(failures))
        return

    args.live_browse = args.live_browse or args.live_browse_indexed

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
    motion = "true" if os.environ.get("PIRA_SMOKE_MOTION") == "1" else "false"
    (prefs / "appearance.json").write_text('{"theme_mode":"light","motion":' + motion + '}')
    fixture = (stage / "fixtures" / ("compare-first" if args.compare_summary else "catalog" if args.catalog else "browse")
               if args.live_browse or args.catalog or args.compare_summary else stage / "fixture")
    fixture.mkdir(parents=args.live_browse or args.catalog or args.compare_summary, mode=0o700)
    if args.catalog:
        (stage / "fixtures" / "catalog-store").mkdir(mode=0o700)
        rule_store = prefs / "category-rules"
        rule_store.mkdir(mode=0o700)
        rule_file = rule_store / "rules.json"
        rule_file.write_bytes(b'{"version":1,"rules":[{"suffix":"png","category":"source"}]}')
        rule_file.chmod(0o600)
    if args.live_browse_indexed:
        indexed = stage / "indexed-fixture"
        indexed.mkdir(mode=0o700)
        (indexed / "indexed-only.txt").write_bytes(b"separate synthetic scan root")
        for name in ("Scope A", "گزارش"):
            (indexed / name).mkdir(mode=0o700)
            (indexed / name / "scope.txt").write_bytes(name.encode("utf-8"))
    if args.live_browse:
        (fixture / "nested fixture").mkdir()
        (fixture / "temporary empty folder").mkdir()
        (fixture / "nested fixture" / "child.txt").write_bytes(b"nested synthetic file")
        (fixture / "گزارش-2026.txt").write_bytes(b"synthetic mixed-script file")
        (fixture / "link to folder").symlink_to("nested fixture", target_is_directory=True)
        (fixture / "invalid-\udcff.txt").write_bytes(b"synthetic non-UTF-8 name")
        (fixture / ".hidden").write_bytes(b"synthetic dotfile")
        (fixture / "many entries").mkdir()
        for i in range(257):
            (fixture / "many entries" / f"item-{i:03}.txt").write_bytes(b"")
    elif args.catalog:
        (fixture / "گزارش.txt").write_bytes(b"abc")
        (fixture / "photo.png").write_bytes(b"image")
    elif args.file_types:
        for value, name in enumerate(("weights.gguf", "libfoo.so.1", "font.otf",
                                      "records.jsonl", "disk.vhdx", "ambiguous.pt"), 1):
            (fixture / name).write_bytes(b"x" * value)
    elif args.cleanup:
        # HOME is this synthetic scanned fixture only in this scenario.
        # XDG profile/preferences remain separate. Two identical extensions
        # demonstrate that purpose is not file type; Downloads=HOME is disabled.
        os.environ["HOME"] = str(fixture)
        os.environ.pop("PIRA_ANALYSIS_ACCOUNT_HOME", None)
        personal = fixture / "اسناد"
        personal.mkdir()
        (personal / "report.png").write_bytes(b"synthetic personal file")
        (fixture / "unclassified.png").write_bytes(b"same extension, no location hint")
        (stage / "config/user-dirs.dirs").write_text(
            f'XDG_DOCUMENTS_DIR="{personal}"\nXDG_DOWNLOAD_DIR="$HOME"\n',
            encoding="utf-8"
        )
        for relative, value in (
            (".rustup/toolchains/rustc", b"synthetic rustup installation"),
            (".nvm/versions/node/node", b"synthetic nvm installation"),
            (".cargo/bin/cargo-fixture", b"synthetic Cargo tool, not cache"),
            (".ssh/synthetic-key", b"synthetic protected metadata only"),
            (".rustup-other/unrelated", b"not a rustup path"),
            (".nvm/.git/config", b"protected synthetic git configuration"),
        ):
            file = fixture / relative
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(value)
        for folder in ("نمونه-Alpha", "نمونه-Beta"):
            file = fixture / folder / "__pycache__/module.cpython-312.pyc"
            file.parent.mkdir(parents=True)
            file.write_bytes(f"synthetic fixture: {folder}\n".encode())
        for folder in (".config/google-chrome/Default/cache", "Library/Caches/com.apple.Safari",
                       ".git/objects", ".local/share/Trash/files", "relocated-data/Trash/info"):
            file = fixture / folder / "__pycache__/module.cpython-312.pyc"
            file.parent.mkdir(parents=True)
            file.write_bytes(b"synthetic protected fixture\n")
        for project in ("vite-fixture", "vite-lookalike", ".config/google-chrome/vite-protected"):
            for relative in ("package.json", "node_modules/.vite/deps/package.json",
                             "node_modules/.vite/deps/chunk.js", "node_modules/.vite/deps/keep.txt",
                             "node_modules/.vite/deps/_metadata.json"):
                if project == "vite-lookalike" and relative.endswith("_metadata.json"):
                    continue
                file = fixture / project / relative
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_bytes(b"synthetic Vite marker or artifact")
        for project in ("ruff-fixture", "ruff-lookalike", ".config/google-chrome/ruff-protected"):
            for relative in ("pyproject.toml", ".ruff_cache/.gitignore", ".ruff_cache/CACHEDIR.TAG",
                             ".ruff_cache/0.12.3/42", ".ruff_cache/0.12.3/42.json"):
                if project == "ruff-lookalike" and relative.endswith("CACHEDIR.TAG"):
                    continue
                file = fixture / project / relative
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_bytes(b"synthetic Ruff marker or artifact")
        for project in ("pytest-fixture", "pytest-lookalike", ".config/google-chrome/pytest-protected",
                        ".venv/lib/site-packages/pytest-copied"):
            for relative in ("pytest.ini", ".pytest_cache/.gitignore", ".pytest_cache/CACHEDIR.TAG",
                             ".pytest_cache/README.md", ".pytest_cache/v/cache/nodeids",
                             ".pytest_cache/v/cache/lastfailed", ".pytest_cache/v/cache/stepwise",
                             ".pytest_cache/v/plugin/nodeids"):
                if project == "pytest-lookalike" and relative.endswith("README.md"):
                    continue
                file = fixture / project / relative
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_bytes(b"synthetic pytest marker or value")
    elif args.compare_summary:
        second = stage / "fixtures/compare-second"
        second.mkdir(mode=0o700)
        for root, name, value in (
            (fixture, "first.txt", b"abc"), (second, "second.txt", b"xy"),
            (fixture, "different.txt", b"a"), (second, "different.txt", b"abcd"),
            (fixture, "same.txt", b"abc"), (second, "same.txt", b"XYZ"),
        ):
            (root / name).write_bytes(value)
        (fixture / "first-link").symlink_to("first.txt")
        (second / "second-link").symlink_to("same.txt")
        (fixture / "empty-first").mkdir()
    elif args.mixed_typography:
        import sqlite3
        import zipfile
        archive = fixture / "گزارش‌ها/Backup-۱۴۰۵ (v2).zip"
        archive.parent.mkdir()
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("example.txt", "Synthetic example only")
        (fixture / "چک‌لیست ۱۲۳.txt").write_text("نمونه آزمایشی\n", encoding="utf-8")
        database = fixture / "a-very-long-filename-with-repeated-report-sections-and-data.sqlite"
        with sqlite3.connect(database) as conn:
            conn.execute("CREATE TABLE example(n INTEGER)")
        cached = archive.parent / "__pycache__/چک‌لیست ۱۲۳.pyc"
        cached.parent.mkdir()
        cached.write_bytes(b"synthetic review-only candidate")
    elif args.visual_audit:
        for name, size in (("Projects/notes.txt", 8192), ("Projects/گزارش.pdf", 262144),
                           ("Media/sample.mp4", 2 * 1024 * 1024), ("Media/photo.png", 32768),
                           ("Archives/sample.zip", 65536), ("Caches/__pycache__/fixture.pyc", 4096)):
            path = fixture / name
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("xb") as stream:
                stream.truncate(size)
    else:
        (fixture / "read-only.txt").write_bytes(b"not a user file\n")
        (fixture / "small-sort.txt").write_bytes(b"a")
        os.utime(fixture / "read-only.txt", (1000000000, 1000000000))
        os.utime(fixture / "small-sort.txt", (1700000000, 1700000000))
    expected = fixture_state(fixture)
    observed_atimes = {}
    if args.health_volume:
        selected = stage / "fixtures/volume-only"
        selected.mkdir(parents=True, mode=0o700)
        marker = selected / "volume-only.txt"
        marker.write_bytes(b"separate synthetic volume fixture")
        os.utime(marker, ns=(1_000_000_000, marker.stat().st_mtime_ns))
        observed_atimes[marker] = marker.stat().st_atime_ns
    if args.live_browse or args.catalog or args.file_types:
        for name, _ in expected:
            path = fixture / name
            os.utime(path, ns=(1_000_000_000, path.stat().st_mtime_ns))
            observed_atimes[path] = path.stat().st_atime_ns

    if args.compare_summary:
        # Both folders are read structurally only; assert their content atimes after UI.
        for root in (fixture, stage / "fixtures/compare-second"):
            for path in root.iterdir():
                if path.is_symlink() or not path.is_file():
                    continue
                os.utime(path, ns=(1_000_000_000, path.stat().st_mtime_ns))
                observed_atimes[path] = path.stat().st_atime_ns

    # Org setting is set only on the private session bus selected above.
    subprocess.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
                    "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
                    "org.a11y.Status", "IsEnabled", "<true>"], check=True, timeout=10)
    if args.screenshots is not None:
        args.screenshots.mkdir(mode=0o700)
    with ExitStack() as portal_scope:
        if args.live_browse or args.catalog or args.compare_summary or args.health_volume:
            portal_log = portal_scope.enter_context((stage / "portal.log").open("w+"))
            portal = subprocess.Popen(
                [sys.executable, str(Path(__file__).with_name("smoke-transfer-verify-linux.py")),
                 "--portal", str(stage), "health-volume" if args.health_volume else "compare-summary" if args.compare_summary else "catalog" if args.catalog else "live-browse"],
                stdout=portal_log, stderr=subprocess.STDOUT,
            )

            def close_portal():
                if portal.poll() is None:
                    portal.terminate()
                    try:
                        portal.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        portal.kill()
                        portal.wait(timeout=5)

            portal_scope.callback(close_portal)
            wait(lambda: (stage / "portal-ready").is_file(), "private fixture FileChooser")
        launch_and_drive(args, stage, prefs, fixture, expected, observed_atimes)


def launch_and_drive(args, stage, prefs, fixture, expected, observed_atimes):
    for phase in (("first", "relaunch") if args.quick_start else (None,)):
        with (stage / "application.log").open("w") as output:
            command = [str(args.binary)]
            if args.live_browse_indexed:
                command.append(str(stage / "indexed-fixture"))
            elif not phase and not args.live_browse and not args.catalog:
                command.append(str(fixture))
            proc = subprocess.Popen(command, stdout=output, stderr=subprocess.STDOUT)
            try:
                drive(proc.pid, stage, phase, args.screenshots, args.cleanup,
                      args.live_browse, args.live_browse_indexed, args.catalog, args.visual_audit, args.compare_summary, args.file_types, args.health_volume, args.mixed_typography)
                if any(path.stat().st_atime_ns != atime for path, atime in observed_atimes.items()):
                    die("Metadata-only operation opened synthetic file content")
                if fixture_state(fixture) != expected:
                    die("Accessibility actions changed the synthetic source fixture")
                if args.health_volume:
                    assert (stage / "fixtures/volume-only/volume-only.txt").read_bytes() == b"separate synthetic volume fixture"
                if args.cleanup:
                    expected_user_dirs = (f'XDG_DOCUMENTS_DIR="{fixture / "اسناد"}"\n'
                                          'XDG_DOWNLOAD_DIR="$HOME"\n')
                    assert (stage / "config/user-dirs.dirs").read_text(encoding="utf-8") == expected_user_dirs, \
                        "Purpose analysis changed the isolated user-dirs configuration"
                if args.compare_summary:
                    second = stage / "fixtures/compare-second"
                    assert {path.name: path.read_bytes() for path in second.iterdir()
                            if not path.is_symlink()} == {
                        "second.txt": b"xy", "different.txt": b"abcd", "same.txt": b"XYZ"}
                    assert (fixture / "first-link").is_symlink() and os.readlink(fixture / "first-link") == "first.txt"
                    assert (second / "second-link").is_symlink() and os.readlink(second / "second-link") == "same.txt"
                    assert (fixture / "empty-first").is_dir() and not list((fixture / "empty-first").iterdir())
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
    if args.quick_start:
        print("AT-SPI sample and Help actions, F1, Escape and persistent Skip passed; fixture unchanged.")



if __name__ == "__main__":
    main()
