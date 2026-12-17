#!/usr/bin/env python3
"""Exercise live native Explorer controls on a disposable Linux/X11 fixture."""
import argparse
import csv
import hashlib
import io
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=12, **kwargs)


def words(window, image):
    run("import", "-window", window, str(image), stdout=subprocess.DEVNULL)
    return image_words(image)


def image_words(image):
    result = run("tesseract", str(image), "stdout", "--psm", "11", "tsv",
                 capture_output=True, text=True, encoding="utf-8")
    return list(csv.DictReader(io.StringIO(result.stdout), delimiter="\t"))


def normalize(text):
    return re.sub(r"[^a-z0-9]", "", text.casefold())


def find(rows, token, *, region=None):
    for row in rows:
        if region is not None and not region(row):
            continue
        text = row["text"] or ""
        if any(normalize(part) == token for part in re.split(r"[/\\]", text)):
            return row
    return None


def wait_for(window, image, word, *, absent=None, scroll=False, region=None):
    expire = time.monotonic() + 18
    token = normalize(word)
    frames = 0
    while time.monotonic() < expire:
        rows = words(window, image)
        item = find(rows, token, region=region)
        if item and (not absent or not find(rows, normalize(absent))):
            return item
        frames += 1
        if scroll and frames % 3 == 0:
            run("xdotool", "mousemove", "--window", window, "760", "650", "click", "5")
        time.sleep(.18)
    observed = " ".join(row["text"] for row in rows if row["text"])
    raise RuntimeError(f"Expected {word!r}, absent={absent!r}; last window text: {observed}")


def subfolder_word(rows):
    # Small neighboring words can be joined by sparse OCR. Accept only the
    # switch's exact distinctive label, with its actual adjacent words.
    accepted = {
        "subfolders", "includesubfolders",
        "subfolderson", "includesubfolderson",
        "subfoldersoff", "includesubfoldersoff",
    }
    return next((row for row in rows if normalize(row["text"] or "") in accepted), None)


def click_subfolders(window, image):
    deadline = time.monotonic() + 18
    enlarged = image.with_name("subfolder-ocr.png")
    rows = recovery = []
    while time.monotonic() < deadline:
        rows = words(window, image)
        row = subfolder_word(rows)
        if row:
            click(window, row)
            return
        # Keep the original capture unchanged for diagnostics. The larger,
        # normalized image is only used to locate a real, visible switch.
        run("convert", str(image), "-colorspace", "Gray", "-auto-level",
            "-resize", "200%", str(enlarged))
        recovery = image_words(enlarged)
        row = subfolder_word(recovery)
        if row:
            click(window, row, scale=2)
            return
        time.sleep(.18)
    observed = " ".join(row["text"] for row in rows if row["text"])
    recovered = " ".join(row["text"] for row in recovery if row["text"])
    raise RuntimeError(f"Expected visible subfolder switch; native OCR: {observed}; "
                       f"enlarged OCR: {recovered}")


def click(window, row, *, scale=1):
    x = (int(row["left"]) + int(row["width"]) // 2) // scale
    y = (int(row["top"]) + int(row["height"]) // 2) // scale
    run("xdotool", "mousemove", "--window", window, str(x), str(y), "click", "1")


def check_page_scroll(window, image):
    def title(row):
        return (185 < int(row["left"]) < 570
                and int(row["top"]) < 90 and int(row["height"]) >= 20)

    def sidebar(row):
        return int(row["left"]) < 160

    def scroll_down():
        run("xdotool", "mousemove", "--window", window, "877", "432",
            *(["click", "5"] * 13))
        time.sleep(.35)

    run("xdotool", "windowsize", "--sync", window, "890", "550")
    wait_for(window, image, "Overview", region=title)
    wait_for(window, image, "Logical")
    scroll_down()
    if find(words(window, image), "overview", region=title):
        raise RuntimeError("Could not scroll Overview away from its heading before navigating")
    click(window, wait_for(window, image, "Files", region=sidebar))
    heading = wait_for(window, image, "Files", region=title)
    wait_for(window, image, "North.txt")

    def check_fixed_header(rows):
        current = find(rows, "files", region=title)
        if not current or abs(int(current["top"]) - int(heading["top"])) > 3:
            raise RuntimeError("Files heading moved when the wheel was over its rows")

    # The one virtual list must move while the surrounding explorer stays put.
    scroll_down()
    rows = words(window, image)
    check_fixed_header(rows)
    if find(rows, "northtxt"):
        raise RuntimeError("First file stayed visible after scrolling down inside the list")
    run("xdotool", "mousemove", "--window", window, "877", "432",
        *(["click", "4"] * 18))
    wait_for(window, image, "North.txt")
    check_fixed_header(words(window, image))
    run("xdotool", "key", "--delay", "100", "shift+Tab", "Return")
    wait_for(window, image, "Overview", region=title)

def check_folder_hotkey_focus(window, image):
    click(window, wait_for(window, image, "Atlas"))
    click(window, wait_for(window, image, "Boreal"))
    wait_for(window, image, "North.txt", absent="Beacon.txt")
    run("xdotool", "key", "alt+Up")
    wait_for(window, image, "Beacon.txt", absent="North.txt")
    run("xdotool", "key", "alt+Up")
    wait_for(window, image, "South.txt", absent="Beacon.txt")
    run("xdotool", "key", "ctrl+f")
    run("xdotool", "type", "quartz")
    wait_for(window, image, "matches")

    run("xdotool", "key", "ctrl+a", "BackSpace")
    click(window, wait_for(window, image, "Atlas"))
    wait_for(window, image, "Boreal")
    run("xdotool", "key", "ctrl+f", "alt+Up")
    wait_for(window, image, "South.txt", absent="Beacon.txt")
    # If search owned focus before moving up, it should still accept typing.
    run("xdotool", "type", "quartz")
    wait_for(window, image, "matches")


def fixture_digest(root):
    return [
        (str(p.relative_to(root)), hashlib.sha256(p.read_bytes()).hexdigest() if p.is_file() else None)
        for p in sorted(root.rglob("*"))
    ]


def save_frame(image, directory, outcome):
    if directory is None or not image.is_file():
        return
    try:
        with image.open("rb") as source, (directory / f"{outcome}.png").open("xb") as output:
            shutil.copyfileobj(source, output)
    except OSError as error:
        print(f"Could not save synthetic Explorer frame: {error}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--screenshots", type=Path,
                        help="save the last synthetic window frame to a new or empty directory")
    args = parser.parse_args()
    if args.screenshots is not None:
        try:
            if args.screenshots.is_symlink():
                parser.error("--screenshots must not be a symbolic link")
            args.screenshots.mkdir(parents=True, exist_ok=True)
            if any(args.screenshots.iterdir()):
                parser.error("--screenshots directory must be empty")
        except OSError as error:
            parser.error(f"could not prepare --screenshots directory: {error}")
    with tempfile.TemporaryDirectory(prefix="pira-explorer-") as tmp:
        temp = Path(tmp)
        root = temp / "fixture"
        for rel, size in {
            "Atlas/Beacon.txt": 4096, "Atlas/Boreal/North.txt": 8192,
            "Atlas/Boreal/Winter.png": 2048, "South.txt": 1024,
        }.items():
            file = root / rel
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(b"x" * size)
        # More rows than fit at the minimum viewport, ordered after the
        # original navigation fixtures by the default descending size sort.
        overflow = root / "ScrollFixture"
        overflow.mkdir()
        for i in range(72):
            (overflow / f"ScrollRow{i:02d}.txt").write_bytes(b"s" * (128 + i))
        before = fixture_digest(root)
        env = {
            **os.environ,
            "HOME": str(temp),
            "XDG_CONFIG_HOME": str(temp / "config"),
            "XDG_CACHE_HOME": str(temp / "cache"),
            "XDG_DATA_HOME": str(temp / "data"),
            "LIBGL_ALWAYS_SOFTWARE": "1",
        }
        env.pop("WAYLAND_DISPLAY", None)
        image = temp / "screen.png"
        with (temp / "desktop.log").open("w+") as log:
            app = subprocess.Popen([str(args.binary.resolve()), str(root)], env=env,
                                   stdout=log, stderr=subprocess.STDOUT)
            try:
                window = ""
                for _ in range(60):
                    result = subprocess.run(
                        ["xdotool", "search", "--all", "--onlyvisible",
                         "--pid", str(app.pid), "--name", "^Pira$"],
                        capture_output=True, text=True, timeout=4,
                    )
                    if result.stdout.strip():
                        window = result.stdout.splitlines()[0]
                        break
                    if app.poll() is not None:
                        break
                    time.sleep(.2)
                if not window:
                    raise RuntimeError("Pira did not open an X11 window")
                run("xdotool", "windowfocus", "--sync", window)
                check_page_scroll(window, image)
                run("xdotool", "windowsize", "--sync", window, "1160", "850")
                # Folder exploration is the first Overview panel; the
                # independent composition band can now be below this viewport.
                click(window, wait_for(window, image, "Atlas", scroll=True))
                run("xdotool", "mousemove", "--window", window, "1120", "300",
                    "click", "4", "click", "4", "click", "4")
                wait_for(window, image, "Beacon.txt", absent="North.txt")
                click_subfolders(window, image)
                wait_for(window, image, "North.txt", absent="South.txt")
                wait_for(window, image, "Beacon.txt", absent="South.txt")
                run("xdotool", "key", "ctrl+f")
                run("xdotool", "type", "winter")
                wait_for(window, image, "Winter.png", absent="Beacon.txt")
                run("xdotool", "key", "ctrl+a", "BackSpace")
                click_subfolders(window, image)
                wait_for(window, image, "Beacon.txt", absent="North.txt")
                click(window, wait_for(window, image, "Boreal"))
                wait_for(window, image, "North.txt", absent="Beacon.txt")
                click(window, wait_for(window, image, "Back"))
                wait_for(window, image, "Beacon.txt", absent="North.txt")
                run("xdotool", "key", "alt+Right")
                wait_for(window, image, "North.txt", absent="Beacon.txt")
                run("xdotool", "key", "ctrl+f", "alt+Left")
                wait_for(window, image, "Beacon.txt", absent="North.txt")
                run("xdotool", "type", "quartz")
                wait_for(window, image, "matches")
                run("xdotool", "key", "ctrl+a", "BackSpace")
                click(window, wait_for(window, image, "Forward"))
                wait_for(window, image, "North.txt", absent="Beacon.txt")
                run("xdotool", "key", "ctrl+f")
                run("xdotool", "type", "winter")
                wait_for(window, image, "Winter.png", absent="North.txt")
                run("xdotool", "key", "ctrl+a", "BackSpace")
                wait_for(window, image, "North.txt")
                click(window, wait_for(window, image, "categories"))
                click(window, wait_for(window, image, "Document"))
                wait_for(window, image, "North.txt", absent="Winter.png")
                click(window, wait_for(window, image, "Document"))
                click(window, wait_for(window, image, "categories"))
                wait_for(window, image, "Winter.png")
                click(window, wait_for(window, image, "Up"))
                wait_for(window, image, "Beacon.txt", absent="North.txt")
                click(window, wait_for(window, image, "Root"))
                wait_for(window, image, "South.txt", absent="Beacon.txt")
                check_folder_hotkey_focus(window, image)
                if fixture_digest(root) != before:
                    raise RuntimeError("Explorer changed the synthetic scan fixture")
                save_frame(image, args.screenshots, "success")
            except Exception:
                save_frame(image, args.screenshots, "failure")
                log.seek(0)
                print(log.read())
                raise
            finally:
                if app.poll() is None:
                    app.terminate()
                    try:
                        app.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        app.kill()
                        app.wait(timeout=5)
    print("Overview scroll and fixed Files viewport, wheel down/up, keyboard return, Explorer drill-down, history, subfolder search, category, parent and root passed without fixture changes.")


if __name__ == "__main__":
    main()
