#!/usr/bin/env python3
"""Test Pira Transfer in a private Linux X11/D-Bus session."""
import argparse
from contextlib import contextmanager
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

PORTAL_NAME = "org.freedesktop.portal.Desktop"
PORTAL_PATH = "/org/freedesktop/portal/desktop"
PICKS = [
    ("Choose the first file", "first.txt"),
    ("Choose the second file", "equal.txt"),
    ("Choose the second file", "other.txt"),
]
CUT_PICKS = [
    ("Choose one file to move", "first.txt", False),
    ("Choose destination folder", "target", True),
]
FIXTURES = {"first.txt": b"alpha", "equal.txt": b"alpha", "other.txt": b"omega"}


def run(*command, **kwargs):
    return subprocess.run(command, check=True, timeout=10, **kwargs)


def wait_until(predicate, error, seconds=18):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = predicate()
        if result:
            return result
        time.sleep(.15)
    raise RuntimeError(error)


@contextmanager
def managed_process(command, log):
    with log.open("w+") as output:
        process = subprocess.Popen(command, stdout=output, stderr=subprocess.STDOUT)
        try:
            yield process
        except BaseException:
            output.seek(0)
            print(f"{log.name}:\n{output.read()[-4000:]}", file=sys.stderr)
            raise
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=4)


def serve_portal(root, mode):
    from gi.repository import Gio, GLib

    conn = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    node = Gio.DBusNodeInfo.new_for_xml("""
    <node><interface name="org.freedesktop.portal.FileChooser">
      <property name="version" type="u" access="read"/>
      <method name="OpenFile">
        <arg type="s" direction="in"/><arg type="s" direction="in"/>
        <arg type="a{sv}" direction="in"/><arg type="o" direction="out"/>
      </method>
      <method name="SaveFile">
        <arg type="s" direction="in"/><arg type="s" direction="in"/>
        <arg type="a{sv}" direction="in"/><arg type="o" direction="out"/>
      </method>
    </interface></node>
    """)
    cut = mode == "cut"
    report = mode == "report"
    if mode == "live-browse":
        fixture_picks = [("OpenFile", "Choose a folder to browse without scanning", ["browse"], True, False)]
    elif mode == "health-volume":
        fixture_picks = [("OpenFile", "Choose folder to read filesystem space", ["volume-only"], True, False)]
    elif mode == "compare-summary":
        fixture_picks = [("OpenFile", "Select the folder to compare", ["compare-second"], True, False)]
    elif mode == "catalog":
        fixture_picks = [
            ("OpenFile", "Select the indexed folder", ["catalog"], True, False),
            ("OpenFile", "Select the private catalog store", ["catalog-store"], True, False),
        ]
    elif report:
        fixture_picks = [
            ("OpenFile", "Add files to copy", ["first.txt", "equal.txt"], False, True),
            ("OpenFile", "Choose destination folder", ["target"], True, False),
            ("SaveFile", None, ["report.json"], False, False),
        ]
    else:
        fixture_picks = [("OpenFile", title, [path], directory, False)
                         for title, path, directory in
                         (CUT_PICKS if cut else [(title, path, False) for title, path in PICKS])]
    picks = iter(fixture_picks)

    def request(connection, sender, _path, _interface, method, parameters, invocation):
        _parent, title, options = parameters.unpack()
        expected = next(picks, None)
        token = options.get("handle_token", "")
        accept = options.get("accept_label")
        valid = expected is not None and method == expected[0] and re.fullmatch("[A-Za-z0-9_]{1,128}", token)
        if valid and method == "OpenFile":
            valid = (title == ("Open Folder" if expected[3] else "Open File")
                     and bool(options.get("directory", False)) == expected[3]
                     and bool(options.get("multiple", False)) == expected[4]
                     and accept == expected[1])
        elif valid:
            valid = title == "Save File" and options.get("current_name") == "pira-transfer-report.json"
        if not valid:
            print(f"Unexpected FileChooser request: {title!r}, {options!r}", flush=True)
            invocation.return_dbus_error(
                "org.freedesktop.portal.Error.Failed", "Unexpected fixture picker request"
            )
            return
        destination = sender.removeprefix(":").replace(".", "_")
        response_path = f"{PORTAL_PATH}/request/{destination}/{token}"
        invocation.return_value(GLib.Variant("(o)", (response_path,)))

        def deliver():
            uris = [(root / "fixtures" / name).as_uri() for name in expected[2]]
            connection.emit_signal(
                sender, response_path, "org.freedesktop.portal.Request", "Response",
                GLib.Variant("(ua{sv})", (0, {"uris": GLib.Variant("as", uris)})),
            )
            with (root / "picks.jsonl").open("a") as out:
                chosen = expected[0] if report else (
                    (expected[1], expected[2][0], expected[3]) if cut else (expected[1], expected[2][0])
                )
                print(json.dumps(chosen), file=out)
            return GLib.SOURCE_REMOVE

        GLib.timeout_add(120, deliver)

    conn.register_object(
        PORTAL_PATH, node.interfaces[0], request, lambda *_args: GLib.Variant("u", 4), None
    )
    acquired = conn.call_sync(
        "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
        "RequestName", GLib.Variant("(su)", (PORTAL_NAME, 4)), GLib.VariantType.new("(u)"),
        Gio.DBusCallFlags.NONE, 2000, None,
    )
    if acquired.unpack() != (1,):
        raise RuntimeError("The test FileChooser could not own its private portal name")
    (root / "portal-ready").touch()
    GLib.MainLoop().run()


def normalize(text):
    return re.sub(r"[^a-z0-9]", "", text.casefold())


def dark_controls(pixels, width, height):
    """Return connected, filled dark controls, not individual text glyphs."""
    dark = bytearray(value < 104 for value in pixels)
    for index in range(len(dark)):
        if not dark[index]:
            continue
        dark[index] = 0
        queue = [index]
        x0 = x1 = index % width
        y0 = y1 = index // width
        for pixel in queue:
            y, x = divmod(pixel, width)
            x0, x1 = min(x0, x), max(x1, x)
            y0, y1 = min(y0, y), max(y1, y)
            for neighbour in (
                pixel - 1 if x else -1,
                pixel + 1 if x + 1 < width else -1,
                pixel - width if y else -1,
                pixel + width if y + 1 < height else -1,
            ):
                if neighbour >= 0 and dark[neighbour]:
                    dark[neighbour] = 0
                    queue.append(neighbour)
        span, rise = x1 - x0 + 1, y1 - y0 + 1
        if (58 <= span <= 240 and 22 <= rise <= 54
                and len(queue) >= span * rise * .60
                and x0 > 0 and y0 > 0 and x1 < width - 1 and y1 < height - 1):
            yield x0, y0, span, rise


class Screen:
    SCALE = 3

    def __init__(self, window, image):
        self.window = window
        self.image = image
        self.last_text = []

    def capture(self):
        run("import", "-window", self.window, str(self.image), stdout=subprocess.DEVNULL)

    def boxes(self, phrase):
        self.capture()
        scaled = self.image.with_name("words.png")
        run("convert", str(self.image), "-colorspace", "Gray", "-normalize",
            "-resize", f"{self.SCALE * 100}%", str(scaled))
        result = run("tesseract", str(scaled), "stdout", "--psm", "11", "tsv",
                     capture_output=True, text=True, encoding="utf-8")
        lines = {}
        for row in csv.DictReader(io.StringIO(result.stdout), delimiter="\t"):
            if row["text"] and row["text"].strip():
                key = tuple(row[k] for k in ("block_num", "par_num", "line_num"))
                lines.setdefault(key, []).append(row)
        self.last_text = [" ".join(row["text"] for row in rows) for rows in lines.values()]
        wanted = normalize(phrase)
        boxes = []
        for rows in lines.values():
            if "." in phrase:
                # Paths can be one token or split at punctuation. Names are
                # observed only (never clicked); match the whole line suffix.
                if normalize(" ".join(row["text"] for row in rows)).endswith(wanted):
                    boxes.append((int(rows[0]["top"]) // self.SCALE,
                                  int(rows[0]["left"]) // self.SCALE))
                continue
            for start in range(len(rows)):
                if not normalize(rows[start]["text"]):
                    continue
                combined = ""
                for stop in range(start, len(rows)):
                    row = rows[stop]
                    word = normalize(row["text"])
                    if not word:
                        continue
                    combined += word
                    if combined == wanted:
                        first = rows[start]
                        x = (int(first["left"]) + int(row["left"]) + int(row["width"])) // 2
                        y = (int(row["top"]) + int(row["height"]) // 2)
                        boxes.append((y // self.SCALE, x // self.SCALE))
                        break
                    if not wanted.startswith(combined):
                        break
        return sorted(set(boxes))

    def inverted_footer_boxes(self, phrase, *, main=False):
        # In the light theme the primary button has white text on a dark
        # surface. Sparse full-window OCR can skip the entire dark island.
        # Find actual controls in the footer and require an exact OCR match
        # on each inverted crop. A missing button must still fail the test.
        width, height = map(int, run(
            "identify", "-format", "%w %h", str(self.image), capture_output=True, text=True
        ).stdout.split())
        x0, y0 = (0, 130) if main else (width // 2, max(0, height - 92))
        span, rise = width - x0, height - y0
        raw = run(
            "convert", str(self.image), "-crop", f"{span}x{rise}+{x0}+{y0}",
            "+repage", "-colorspace", "Gray", "-depth", "8", "gray:-", capture_output=True,
        ).stdout
        if len(raw) != span * rise:
            raise RuntimeError("Unexpected footer screenshot geometry")
        choices = []
        crop = self.image.with_name("primary-ocr.png")
        for x, y, w, h in dark_controls(raw, span, rise):
            x, y = x + x0, y + y0
            # Ignore the rounded corners (which are dark after inversion).
            inset = 5
            shape = f"{w - 2 * inset}x{h - 2 * inset}+{x + inset}+{y + inset}"
            run("convert", str(self.image), "-crop", shape,
                "+repage", "-background", "white", "-alpha", "remove", "-alpha", "off",
                "-colorspace", "Gray", "-negate", "-normalize",
                "-resize", f"{self.SCALE * 100}%", "-bordercolor", "white",
                "-border", "12", str(crop))
            text = run(
                "tesseract", str(crop), "stdout", "--psm", "7",
                capture_output=True, text=True, encoding="utf-8",
            ).stdout.strip()
            self.last_text.append(f"inverted footer: {text}")
            if normalize(text) == normalize(phrase):
                choices.append((y + h // 2, x + w // 2))
        return sorted(choices)

    def copy_mode_boxes(self):
        # A short, low-contrast label can disappear in sparse full-frame OCR.
        # Isolate the first mode-control area at the native window's 1x scale;
        # the click still comes from OCR's measured word box, not this crop.
        left, top, width, height = 14, 72, 72, 54
        scale, border = 5, 18
        crop = self.image.with_name("copy-mode-ocr.png")
        run("convert", str(self.image), "-crop", f"{width}x{height}+{left}+{top}",
            "+repage", "-background", "white", "-alpha", "remove", "-alpha", "off",
            "-colorspace", "Gray", "-normalize", "-resize", f"{scale * 100}%",
            "-bordercolor", "white", "-border", str(border), str(crop))
        for segmentation in (7, 8):
            result = run(
                "tesseract", str(crop), "stdout", "--psm", str(segmentation), "tsv",
                capture_output=True, text=True, encoding="utf-8",
            )
            rows = [row for row in csv.DictReader(io.StringIO(result.stdout), delimiter="\t")
                    if row["text"] and row["text"].strip()]
            self.last_text.append("Copy mode crop: " + " ".join(row["text"] for row in rows))
            if len(rows) != 1 or normalize(rows[0]["text"]) != "copy":
                continue
            word = rows[0]
            x = int(word["left"]) + int(word["width"]) // 2 - border
            y = int(word["top"]) + int(word["height"]) // 2 - border
            if 0 <= x < width * scale and 0 <= y < height * scale:
                return [(top + y // scale, left + x // scale)]
        return []

    def cut_mode_boxes(self):
        # Preprocess the segmented controls as a row, not a guessed click.
        left, top, width, height, scale = 12, 72, 280, 54, 4
        crop = self.image.with_name("cut-mode-ocr.png")
        run("convert", str(self.image), "-crop", f"{width}x{height}+{left}+{top}",
            "+repage", "-background", "white", "-alpha", "remove", "-alpha", "off",
            "-colorspace", "Gray", "-normalize", "-resize", f"{scale * 100}%", str(crop))
        for segmentation in (7, 11):
            result = run("tesseract", str(crop), "stdout", "--psm", str(segmentation), "tsv",
                         capture_output=True, text=True, encoding="utf-8")
            choices = []
            for word in csv.DictReader(io.StringIO(result.stdout), delimiter="\t"):
                if normalize(word["text"]) == "cut":
                    x = int(word["left"]) + int(word["width"]) // 2
                    y = int(word["top"]) + int(word["height"]) // 2
                    if 0 <= x < width * scale and 0 <= y < height * scale:
                        choices.append((top + y // scale, left + x // scale))
            if len(choices) == 1:
                return choices
        return []

    def want(self, phrase, *, duplicates=1, occurrence=0, click=False,
             primary_footer=False, copy_mode=False, cut_mode=False, main_control=False):
        def locate():
            boxes = self.boxes(phrase)
            if not boxes and primary_footer:
                boxes = self.inverted_footer_boxes(phrase)
            if not boxes and main_control:
                boxes = self.inverted_footer_boxes(phrase, main=True)
            if copy_mode and len(boxes) != duplicates:
                boxes = self.copy_mode_boxes()
            if cut_mode and len(boxes) != duplicates:
                boxes = self.cut_mode_boxes()
            return boxes[occurrence] if len(boxes) == duplicates else None

        try:
            y, x = wait_until(locate, f"Did not find {duplicates} instances of {phrase!r}")
        except RuntimeError as exc:
            raise RuntimeError(f"{exc}; last window text: {self.last_text}") from exc
        if click:
            run("xdotool", "mousemove", "--window", self.window, str(x), str(y), "click", "1")
        print(f"{'Clicked' if click else 'Saw'} {phrase}", flush=True)


def fixture_state(directory):
    result = []
    for item in sorted(directory.iterdir()):
        st = item.lstat()
        result.append((item.name, st.st_mode, st.st_ino, st.st_size, st.st_mtime_ns,
                       st.st_ctime_ns, hashlib.sha256(item.read_bytes()).hexdigest()))
    return result


def exercise(binary, root, screenshots, cut, report):
    script = Path(__file__).resolve()
    fixtures = root / "fixtures"
    fixtures.mkdir(mode=0o700)
    if cut or report:
        (fixtures / "target").mkdir(mode=0o700)
    if report:
        (fixtures / "target" / "equal.txt").write_bytes(b"untouched existing destination")
    for name, contents in FIXTURES.items():
        (fixtures / name).write_bytes(contents)
    before = None if cut or report else fixture_state(fixtures)
    with managed_process([sys.executable, str(script), "--portal", str(root), "cut" if cut else "report" if report else "verify"],
                         root / "portal.log") as portal:
        wait_until(lambda: (root / "portal-ready").exists() or portal.poll() is not None,
                   "The test portal did not start")
        if portal.poll() is not None:
            raise RuntimeError("The test portal exited during setup")
        with managed_process([str(binary), "--transfer"], root / "desktop.log") as app:
            def visible_window():
                if app.poll() is not None:
                    raise RuntimeError("The Pira desktop exited before showing Transfer")
                process = subprocess.run(
                    ["xdotool", "search", "--onlyvisible", "--name", "^Pira Transfer$"],
                    capture_output=True, text=True, timeout=5,
                )
                found = process.stdout.splitlines()
                if len(found) > 1:
                    raise RuntimeError("More than one Pira Transfer window in the isolated display")
                return found[0] if process.returncode == 0 and found else None

            window = wait_until(visible_window, "Pira Transfer did not open an X11 window")
            run("xdotool", "windowfocus", "--sync", window)
            screen = Screen(window, root / "screen.png")
            try:
                if cut:
                    exercise_cut(screen, fixtures, root, screenshots)
                    return
                if report:
                    exercise_report(screen, fixtures, root, screenshots)
                    return
                screen.want("Verify only", click=True)
                def chooser_centers():
                    first = screen.boxes("Choose first file")
                    second = screen.boxes("Choose second file")
                    return (first[0], second[0]) if len(first) == len(second) == 1 else None
                first, second = wait_until(chooser_centers, "Both Verify file picker buttons must be visible")
                if abs(first[1] - second[1]) > 4 or first[0] >= second[0]:
                    raise RuntimeError("Verify file picker labels are not on the same centered action column")
                print("Verify chooser buttons share the same aligned action column.", flush=True)
                screen.want("Choose first file", click=True)
                screen.want("first.txt")
                screen.want("Choose second file", click=True)
                screen.want("equal.txt")
                screen.want("Verify files", click=True, primary_footer=True)
                screen.want("Files match")
                if screenshots:
                    shutil.copyfile(screen.image, screenshots / "verify-match.png")
                screen.want("Choose second file", click=True)
                screen.want("other.txt")
                if screen.boxes("Files match"):
                    raise RuntimeError("Replacing the second input did not clear the stale result")
                screen.want("Verify files", click=True, primary_footer=True)
                screen.want("Files differ")
                if screenshots:
                    shutil.copyfile(screen.image, screenshots / "verify-differ.png")
                screen.want("Copy", click=True, copy_mode=True)
                screen.want("Add folders")
                chosen = [tuple(json.loads(row)) for row in (root / "picks.jsonl").read_text().splitlines()]
                if chosen != PICKS:
                    raise RuntimeError(f"Expected the three private FileChooser picks; got {chosen!r}")
                if fixture_state(fixtures) != before:
                    raise RuntimeError("Verify-only modified the synthetic fixture")
            except (RuntimeError, subprocess.SubprocessError):
                if screenshots and screen.image.is_file():
                    # Only the most recent successful capture of the private
                    # synthetic window, never a host desktop or OCR derivative.
                    shutil.copyfile(screen.image, screenshots / ("cut-last.png" if cut else "report-last.png" if report else "verify-last.png"))
                raise
    print("Native Verify-only: match and same-size difference, old result cleared, fixture unchanged.")


def exercise_cut(screen, fixtures, root, screenshots):
    original = fixtures / "first.txt"
    target = fixtures / "target" / "first.txt"
    inode = original.stat().st_ino
    screen.want("Cut", click=True, cut_mode=True)
    screen.want("Move one file")
    screen.want("Choose file", click=True)
    screen.want("Choose folder", click=True)
    screen.want("Review move", click=True, primary_footer=True)
    screen.want("Move file", primary_footer=True)
    if target.exists() or original.read_bytes() != b"alpha":
        raise RuntimeError("Review modified the original or destination")
    screen.want("Move file", click=True, primary_footer=True)
    screen.want("File moved")
    if original.exists() or target.read_bytes() != b"alpha" or target.stat().st_ino != inode:
        raise RuntimeError("Move did not retain the exact original inode and bytes")
    if screenshots:
        shutil.copyfile(screen.image, screenshots / "cut-moved.png")
    screen.want("Review undo", click=True)
    screen.want("Restore file", primary_footer=True)
    if original.exists() or target.read_bytes() != b"alpha":
        raise RuntimeError("Review undo restored before approval")
    screen.want("Restore file", click=True, primary_footer=True)
    screen.want("File restored")
    if target.exists() or original.read_bytes() != b"alpha" or original.stat().st_ino != inode:
        raise RuntimeError("Explicit undo did not restore the exact original")
    for name in ("equal.txt", "other.txt"):
        if (fixtures / name).read_bytes() != FIXTURES[name]:
            raise RuntimeError("Move or undo modified a separate fixture")
    chosen = [tuple(json.loads(row)) for row in (root / "picks.jsonl").read_text().splitlines()]
    if chosen != CUT_PICKS:
        raise RuntimeError(f"Expected private Cut fixture choices, got {chosen!r}")
    if screenshots:
        shutil.copyfile(screen.image, screenshots / "cut-restored.png")
    print("Native Cut: read-only review, receipt-backed move, explicit undo, same inode and bytes.")


def exercise_report(screen, fixtures, root, screenshots):
    # The same words also appear in the source hint above the button.
    screen.want("Add files", duplicates=2, occurrence=1, click=True)
    screen.want("Choose destination", click=True)
    screen.want("Review copy", click=True, primary_footer=True)
    screen.want("Copy verify", click=True, primary_footer=True)
    screen.want("Transfer incomplete")
    screen.want("Save private report", click=True)
    path = fixtures / "report.json"
    wait_until(path.is_file, "Save File did not create the private report")
    # The compact window must show the result without a scroll or a resize.
    screen.want("Private transfer report saved")
    if path.lstat().st_mode & 0o777 != 0o600:
        raise RuntimeError("The report did not have a private owner-only mode")
    outcome = json.loads(path.read_bytes())
    rows = {Path(os.fsdecode(bytes.fromhex(item["source"]))).name: item
            for item in outcome["files"]}
    if (outcome["kind"] != "pira-transfer-report" or set(rows) != {"first.txt", "equal.txt"}
            or rows["first.txt"]["status"] != "copied"
            or rows["first.txt"]["verified_blake3"] != "644a9bc57c6063e2ba4028fa73ed585170ae7db8ac7723d32be49c021a0225f5"
            or rows["equal.txt"]["status"] != "destination_exists"
            or rows["equal.txt"]["verified_blake3"] is not None):
        raise RuntimeError("The exported report did not distinguish verified copy from conflict")
    if ((fixtures / "target" / "first.txt").read_bytes() != b"alpha"
            or (fixtures / "target" / "equal.txt").read_bytes() != b"untouched existing destination"
            or any((fixtures / name).read_bytes() != value for name, value in FIXTURES.items())):
        raise RuntimeError("The copy modified an existing destination or source")
    prompts = [json.loads(row) for row in (root / "picks.jsonl").read_text().splitlines()]
    if prompts != ["OpenFile", "OpenFile", "SaveFile"]:
        raise RuntimeError(f"Unexpected report picker sequence: {prompts!r}")
    if screenshots:
        shutil.copyfile(screen.image, screenshots / "report-private-saved.png")
    print("Native copy conflict and private result export passed.", flush=True)


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "--portal" and sys.argv[3] in ("verify", "cut", "report", "live-browse", "catalog", "compare-summary", "health-volume"):
        serve_portal(Path(sys.argv[2]), sys.argv[3])
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--screenshots", type=Path, help="Create a new directory for fixture images")
    parser.add_argument("--inside", type=Path, help=argparse.SUPPRESS)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--cut", action="store_true", help="Exercise explicit Cut and undo instead of Verify")
    modes.add_argument("--report", action="store_true", help="Exercise private copy result export")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    if args.inside is not None:
        root = args.inside.resolve(strict=True)
        if (os.environ.get("PIRA_TEST_TRANSFER_ROOT") != str(root)
                or os.environ.get("XDG_RUNTIME_DIR") != str(root / "xdg_runtime_dir")
                or not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
                or not os.environ.get("DBUS_SESSION_BUS_ADDRESS")):
            parser.error("internal runner requires its private X11 and D-Bus session")
        exercise(binary, root, args.screenshots, args.cut, args.report)
        return
    screenshots = args.screenshots.resolve() if args.screenshots else None
    if screenshots:
        screenshots.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(prefix="pira-transfer-verify-") as temporary:
        root = Path(temporary)
        env = os.environ.copy()
        for key in ("DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS"):
            env.pop(key, None)
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR"):
            folder = root / key.lower()
            folder.mkdir(mode=0o700)
            env[key] = str(folder)
        config = Path(env["XDG_CONFIG_HOME"]) / "pira"
        config.mkdir()
        (config / "appearance.json").write_text('{"theme_mode":"light","motion":false}')
        env["GSETTINGS_BACKEND"] = "memory"
        env["LIBGL_ALWAYS_SOFTWARE"] = "1"
        env["PIRA_TEST_TRANSFER_ROOT"] = str(root)
        command = [
            "dbus-run-session", "--", "xvfb-run", "-a", "-s",
            "-screen 0 1280x960x24 -nolisten tcp", sys.executable,
            str(Path(__file__).resolve()), str(binary), "--inside", str(root),
        ]
        if screenshots:
            command.extend(("--screenshots", str(screenshots)))
        if args.cut:
            command.append("--cut")
        elif args.report:
            command.append("--report")
        with subprocess.Popen(command, env=env, start_new_session=True) as process:
            try:
                status = process.wait(timeout=115)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError("The private Transfer smoke exceeded 115 seconds") from None
            if status:
                raise subprocess.CalledProcessError(status, command)


if __name__ == "__main__":
    main()
