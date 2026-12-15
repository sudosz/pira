#!/usr/bin/env python3
"""Exercise live native Explorer controls on a disposable Linux/X11 fixture."""
import argparse
import csv
import hashlib
import io
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=12, **kwargs)


def words(window, image):
    run("import", "-window", window, str(image), stdout=subprocess.DEVNULL)
    result = run("tesseract", str(image), "stdout", "--psm", "11", "tsv",
                 capture_output=True, text=True, encoding="utf-8")
    return list(csv.DictReader(io.StringIO(result.stdout), delimiter="\t"))


def normalize(text):
    return re.sub(r"[^a-z0-9]", "", text.casefold())


def find(rows, token):
    for row in rows:
        text = row["text"] or ""
        if any(normalize(part) == token for part in re.split(r"[/\\]", text)):
            return row
    return None


def wait_for(window, image, word, *, absent=None, scroll=False):
    expire = time.monotonic() + 18
    token = normalize(word)
    frames = 0
    while time.monotonic() < expire:
        rows = words(window, image)
        item = find(rows, token)
        if item and (not absent or not find(rows, normalize(absent))):
            return item
        frames += 1
        if scroll and frames % 3 == 0:
            run("xdotool", "mousemove", "--window", window, "760", "650", "click", "5")
        time.sleep(.18)
    observed = " ".join(row["text"] for row in rows if row["text"])
    raise RuntimeError(f"Expected {word!r}, absent={absent!r}; last window text: {observed}")


def click(window, row):
    x = int(row["left"]) + int(row["width"]) // 2
    y = int(row["top"]) + int(row["height"]) // 2
    run("xdotool", "mousemove", "--window", window, str(x), str(y), "click", "1")


def fixture_digest(root):
    return [
        (str(p.relative_to(root)), hashlib.sha256(p.read_bytes()).hexdigest() if p.is_file() else None)
        for p in sorted(root.rglob("*"))
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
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
        before = fixture_digest(root)
        env = {**os.environ, "HOME": str(temp), "XDG_CONFIG_HOME": str(temp / "config"),
               "LIBGL_ALWAYS_SOFTWARE": "1"}
        env.pop("WAYLAND_DISPLAY", None)
        image = temp / "screen.png"
        with (temp / "desktop.log").open("w+") as log:
            app = subprocess.Popen([str(args.binary.resolve()), str(root)], env=env,
                                   stdout=log, stderr=subprocess.STDOUT)
            try:
                window = ""
                for _ in range(60):
                    result = subprocess.run(
                        ["xdotool", "search", "--onlyvisible", "--name", "^Pira$"],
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
                run("xdotool", "windowsize", "--sync", window, "1160", "850")
                run("xdotool", "windowfocus", "--sync", window)
                # Folder exploration is the first Overview panel; the
                # independent composition band can now be below this viewport.
                click(window, wait_for(window, image, "Atlas", scroll=True))
                run("xdotool", "mousemove", "--window", window, "1120", "300",
                    "click", "4", "click", "4", "click", "4")
                wait_for(window, image, "Beacon.txt", absent="South.txt")
                click(window, wait_for(window, image, "Boreal"))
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
                if fixture_digest(root) != before:
                    raise RuntimeError("Explorer changed the synthetic scan fixture")
            except Exception:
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
    print("Overview to Files drill-down, child scope, search, category, parent and root passed without fixture changes.")


if __name__ == "__main__":
    main()
