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
    rows = image_words(image)
    # Sparse OCR can omit the actual first file while preserving its size
    # and kind, including after closing its context menu. Recover only the
    # exact fixture name from the same captured pixels, never from a stale
    # frame or a breadcrumb. Absence checks need the same robust witness.
    if scroll_anchor_candidate(rows):
        if anchor := recover_scroll_anchor(rows, image_words(image, psm=6)):
            rows.append(anchor)
    return rows


def image_words(image, *, psm=11):
    result = run("tesseract", str(image), "stdout", "--psm", str(psm), "tsv",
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
        if token == "selected" and re.fullmatch(r"[1-9][0-9]*selected", normalize(text)):
            return row
    return None



def find_filename(rows, word, *, region=None):
    """Exact filename from one OCR word or two contiguous same-row words.

    Tesseract can split the punctuation in small monospace filenames (e.g.
    South. txt). Do not use fuzzy matching or join across different rows.
    """
    token = normalize(word)
    if hit := find(rows, token, region=region):
        return hit
    if "." not in word or word.endswith("."):
        return None
    stem, ext = word.rsplit(".", 1)
    stem, ext = normalize(stem), normalize(ext)
    if not stem or not ext:
        return None
    for first in rows:
        if region is not None and not region(first):
            continue
        raw = (first["text"] or "").strip()
        if not raw.endswith(".") or normalize(raw) != stem:
            continue
        x, y = int(first["left"]), int(first["top"])
        right = x + int(first["width"])
        center = y + int(first["height"]) / 2
        for second in rows:
            if region is not None and not region(second):
                continue
            sx, sy = int(second["left"]), int(second["top"])
            if (normalize(second["text"] or "") == ext and sx > x and
                    -3 <= sx - right <= 12 and
                    abs(sy + int(second["height"]) / 2 - center) <= 5):
                # Preserve the first token as the click target but report the
                # combined exact name to any caller using OCR text again.
                return dict(first, text=raw + second["text"], width=str(sx + int(second["width"]) - x))
    return None


def is_scroll_fixture_name(text):
    # Exact short synthetic names avoid ambiguous l/t ligatures in OCR.
    return re.fullmatch(r"item(?:[0-6][0-9]|7[01])txt", normalize(text)) is not None


def scroll_anchor_candidate(rows):
    """Find the fixture's actual size cell, not a generic OCR near-match."""
    if find(rows, "anchortxt") or not any(
        is_scroll_fixture_name(row["text"] or "") for row in rows
    ):
        return None
    category = indexed_category_header(rows)
    if not category:
        return None
    def exact_size(size):
        token = normalize(size["text"] or "")
        if token == "256b":
            return True
        if token != "256":
            return False
        # The compact layout's sparse OCR may split "256 B" into two
        # overlapping glyph boxes; require the unit adjacent on this row.
        right = int(size["left"]) + int(size["width"])
        center_y = int(size["top"]) + int(size["height"]) / 2
        return any(normalize(unit["text"] or "") == "b"
                   and int(unit["left"]) > int(size["left"])
                   and -12 <= int(unit["left"]) - right <= 12
                   and abs(int(unit["top"]) + int(unit["height"]) / 2 - center_y) <= 6
                   for unit in rows)

    return next((size for size in rows if exact_size(size)
                 and int(size["top"]) > int(category["top"])
                 and int(size["left"]) > int(category["left"])
                 and any(normalize(kind["text"] or "") == "document"
                         and abs(int(kind["top"]) - int(size["top"])) <= 5
                         and int(category["left"]) - 30 <= int(kind["left"]) < int(size["left"])
                         for kind in rows)), None)


def recover_scroll_anchor(rows, dense):
    """Require exact name, real row alignment, and the indexed name column."""
    size = scroll_anchor_candidate(rows)
    if size is None:
        return None
    category = indexed_category_header(rows)
    return next((row for row in dense if normalize(row["text"] or "") == "anchortxt"
                 and 185 < int(row["left"]) < int(category["left"])
                 and abs(int(row["top"]) - int(size["top"])) <= 5), None)

def wait_for(window, image, word, *, absent=None, scroll=False, region=None):
    expire = time.monotonic() + 18
    frames = 0
    while time.monotonic() < expire:
        rows = words(window, image)
        item = find_filename(rows, word, region=region)
        if not item and is_scroll_fixture_name(word):
            # OCR must read the exact same filename in the current frame.
            # Dense segmentation is a second reading, not a fuzzy match.
            item = find_filename(image_words(image, psm=6), word, region=region)
        if item and (not absent or not find_filename(rows, absent)):
            return item
        frames += 1
        if scroll and frames % 3 == 0:
            run("xdotool", "mousemove", "--window", window, "760", "650", "click", "5")
        time.sleep(.18)
    observed = " ".join(row["text"] for row in rows if row["text"])
    raise RuntimeError(f"Expected {word!r}, absent={absent!r}; last window text: {observed}")


def copy_path_target(rows):
    """Never confuse the row's Copy path with the new Copy summary action."""
    for row in rows:
        x, y = int(row["left"]), int(row["top"])
        if x <= 200:
            continue
        text = normalize(row["text"] or "")
        if text == "copypath":
            return row
        if text != "copy":
            continue
        edge = x + int(row["width"])
        if any(normalize(other["text"] or "") == "path"
               and -2 <= int(other["left"]) - edge <= 16
               and abs(int(other["top"]) - y) <= 5 for other in rows):
            return row
    return None


def wait_cleanup_copy_path(window, image):
    expire = time.monotonic() + 18
    frames = 0
    while time.monotonic() < expire:
        if target := copy_path_target(words(window, image)):
            return target
        frames += 1
        if frames % 2 == 0:
            # Group summaries occupy a little more space at compact size;
            # scroll only within the main panel to expose expanded actions.
            run("xdotool", "mousemove", "--window", window, "760", "445", "click", "5")
        time.sleep(.18)
    raise RuntimeError("Expected the exact Copy path action, not Copy summary")



def cleanup_disk_space_target(rows):
    """Find the exact current Check disk space action, including split OCR."""
    expected = "checkdiskspace"
    eligible = [r for r in rows if int(r["left"]) > 185 and normalize(r["text"] or "")]
    for first in eligible:
        text = normalize(first["text"] or "")
        if text == expected:
            return first
        if text not in ("check", "checkdisk"):
            continue
        combined = text
        previous = first
        center = int(first["top"]) + int(first["height"]) / 2
        for _ in range(2):
            right = int(previous["left"]) + int(previous["width"])
            adjacent = sorted((r for r in eligible if r is not previous and
                               int(r["left"]) > int(previous["left"]) and
                               -2 <= int(r["left"]) - right <= 16 and
                               abs(int(r["top"]) + int(r["height"]) / 2 - center) <= 5),
                              key=lambda r: int(r["left"]))
            if not adjacent:
                break
            previous = adjacent[0]
            combined += normalize(previous["text"] or "")
            if combined == expected:
                return first
            if not expected.startswith(combined):
                break
    return None


def wait_cleanup_disk_space(window, image):
    expire = time.monotonic() + 18
    while time.monotonic() < expire:
        if target := cleanup_disk_space_target(words(window, image)):
            return target
        time.sleep(.18)
    raise RuntimeError("Expected the exact Check disk space action")


def up_button_target(rows):
    """Allow the rendered up-arrow glyph fused with Up, only beside Forward."""
    for forward in rows:
        if normalize(forward["text"] or "") != "forward" or int(forward["left"]) <= 185:
            continue
        y = int(forward["top"])
        edge = int(forward["left"]) + int(forward["width"])
        for target in rows:
            if (normalize(target["text"] or "") in ("up", "tup")
                    and abs(int(target["top"]) - y) <= 5
                    and 4 <= int(target["left"]) - edge <= 55):
                return target
    return None


def wait_up_button(window, image):
    expire = time.monotonic() + 18
    while time.monotonic() < expire:
        if target := up_button_target(words(window, image)):
            return target
        time.sleep(.18)
    raise RuntimeError("Expected the Up button beside Forward")


def click_overview_sidebar(window, image):
    """Read only the rendered sidebar, enlarging small text when needed."""
    crop = image.with_name("sidebar-ocr.png")
    expire = time.monotonic() + 18
    while time.monotonic() < expire:
        rows = words(window, image)
        if row := find(rows, "overview", region=lambda r: int(r["left"]) < 165):
            click(window, row)
            return
        # Real 1160x850 Zeus capture omitted the small Overview word from
        # sparse full-frame OCR; its exact label is present in this crop.
        run("convert", str(image), "-crop", "165x310+0+0", "+repage",
            "-colorspace", "Gray", "-normalize", "-resize", "300%", str(crop))
        if row := find(image_words(crop), "overview"):
            click(window, row, scale=3)
            return
        time.sleep(.18)
    raise RuntimeError("Expected Overview in the rendered sidebar")


def treemap_tile(image, footer):
    """Recognize Atlas inside the painted chart, never the same-named legend."""
    left = max(0, int(footer["left"]) - 2)
    top = max(0, int(footer["top"]) - 248)
    crop = image.with_name("treemap-label-ocr.png")
    run("convert", str(image), "-crop", f"240x100+{left}+{top}", "+repage",
        "-colorspace", "Gray", "-normalize", "-resize", "300%", str(crop))
    row = find(image_words(crop), "atlas")
    if row is None:
        raise RuntimeError("Treemap Atlas label was not readable inside the chart crop")
    return (left + (int(row["left"]) + int(row["width"]) // 2) // 3,
            top + (int(row["top"]) + int(row["height"]) // 2) // 3)


def treemap_files_action(image, switch):
    """Isolate and read the bright breadcrumb action in the dark fixture."""
    left = max(0, int(switch["left"]) - 24)
    top = int(switch["top"]) + 20
    width, height = 800, 65
    data = run("convert", str(image), "-crop", f"{width}x{height}+{left}+{top}",
               "+repage", "-depth", "8", "rgb:-", capture_output=True).stdout
    if len(data) != width * height * 3:
        raise RuntimeError("Unexpected breadcrumb crop geometry")
    # The primary action fill spans at least 90 pixels; OCR the individual
    # control instead of trying to read light and dark controls as one line.
    choices = []
    for y in range(height):
        row = data[y * width * 3:(y + 1) * width * 3]
        for m in re.finditer(rb"(?:\xe8\xe8\xe8){90,180}", row):
            if m.start() % 3 == 0 and m.end() % 3 == 0:
                choices.append((m.end() - m.start(), m.start() // 3, m.end() // 3, y))
    if not choices:
        raise RuntimeError("Could not locate a bright primary breadcrumb action")
    _, start, end, _ = max(choices)
    x = left + start
    crop = image.with_name("treemap-breadcrumb-ocr.png")
    run("convert", str(image), "-crop", f"{end-start}x{height}+{x}+{top}", "+repage",
        "-colorspace", "Gray", "-normalize", "-resize", "300%", str(crop))
    words = image_words(crop)
    if not all(find(words, token) for token in ("view", "files", "here")):
        raise RuntimeError("The bright breadcrumb control was not View files here")
    return x + (end - start) // 2, top + height // 2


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



def click_all_categories(window, image):
    """Recognize the expanded first chip, whose neighbors confuse full-frame OCR."""
    deadline = time.monotonic() + 18
    crop = image.with_name("category-chip-ocr.png")
    while time.monotonic() < deadline:
        rows = words(window, image)
        include = find(rows, "include", region=lambda row: int(row["left"]) > 185)
        if include and find(rows, "fonts") and find(rows, "image"):
            # First expanded chip starts below the visible subfolder switch.
            x, y = int(include["left"]) - 11, int(include["top"]) + 30
            run("convert", str(image), "-crop", f"100x32+{x}+{y}", "+repage",
                "-resize", "400%", str(crop))
            recovered = image_words(crop, psm=7)
            if find(recovered, "all") and find(recovered, "categories"):
                run("xdotool", "mousemove", "--window", window, str(x + 50),
                    str(y + 16), "click", "1")
                return
        time.sleep(.18)
    raise RuntimeError("Expected exact visible All categories chip in expanded filters")

def click(window, row, *, scale=1):
    x = (int(row["left"]) + int(row["width"]) // 2) // scale
    y = (int(row["top"]) + int(row["height"]) // 2) // scale
    run("xdotool", "mousemove", "--window", window, str(x), str(y), "click", "1")


def rail_thumb(image):
    """Find the solid thumb and track at the right edge of the file pane."""
    raw = run("convert", str(image), "-crop", "33x375+848+175",
              "-depth", "8", "rgb:-", capture_output=True).stdout
    if len(raw) != 33 * 375 * 3:
        raise RuntimeError("Unexpected size for file rail observation")
    for x in range(33):
        for thumb, track in ((b"\x56\x56\x56", b"\xd7\xd6\xcf"),
                             (b"\xb0\xb0\xb0", b"\x34\x34\x31")):
            column = [raw[i:i+3] for i in range(x * 3, len(raw), 33 * 3)]
            for top in (y for y, rgb in enumerate(column)
                        if rgb == thumb and (not y or column[y-1] != thumb)):
                end = top
                while end < len(column) and column[end] == thumb:
                    end += 1
                if end - top >= 20 and column[end:end+8] == [track] * 8:
                    return 848 + x, 175 + top
    raise RuntimeError("Could not locate a solid thumb and track in Files")


def check_rail_grab(window, image):
    wait_for(window, image, "Anchor.txt")
    x, top = rail_thumb(image)
    run("xdotool", "mousemove", "--window", window, str(x), str(top + 3),
        "mousedown", "1")
    try:
        if not find(words(window, image), "anchortxt"):
            raise RuntimeError("Pressing the edge of the thumb jumped away before drag")
        run("xdotool", "mousemove", "--window", window, str(x - 24), str(top + 70))
        for _ in range(8):
            rows = words(window, image)
            if not find(rows, "anchortxt") and any(
                is_scroll_fixture_name(row["text"] or "") for row in rows
            ):
                break
        else:
            raise RuntimeError("Scrollbar drag stopped when the pointer left the rail")
    finally:
        run("xdotool", "mouseup", "1")
    run("xdotool", "mousemove", "--window", window, str(x), str(top + 3))
    if find(words(window, image), "anchortxt"):
        raise RuntimeError("Scrollbar followed pointer after an off-rail release")
    run("xdotool", "click", "1")
    wait_for(window, image, "Anchor.txt")
    print("Off-center thumb grab, off-rail drag and release passed.", flush=True)


def indexed_category_header(rows):
    """Locate the real indexed column band, independent of responsive widths."""
    for category in rows:
        if normalize(category["text"] or "") != "category" or int(category["left"]) <= 185:
            continue
        y = int(category["top"])
        x = int(category["left"])
        logical = next((row for row in rows if
                        normalize(row["text"] or "").startswith("logical")
                        and int(row["left"]) > x
                        # Sparse OCR can place LOGICAL on the top edge of
                        # the 29px control when it joins the adjacent sort
                        # glyph (real CI capture: y224 vs CATEGORY y234).
                        # The outer two labels still have to share a baseline.
                        and abs(int(row["top"]) - y) <= 14), None)
        if logical and any(normalize(row["text"] or "") == "modified"
                           and int(row["left"]) > int(logical["left"])
                           and abs(int(row["top"]) - y) <= 6 for row in rows):
            return category
    return None


def wait_indexed_header(window, image):
    expiry = time.monotonic() + 18
    while time.monotonic() < expiry:
        rows = words(window, image)
        if column := indexed_category_header(rows):
            return column
        time.sleep(.18)
    raise RuntimeError("Expected the aligned Category, Logical size and Modified header band")


def check_page_scroll(window, image):
    def title(row):
        return (185 < int(row["left"]) < 570
                and int(row["top"]) < 90 and int(row["height"]) >= 20)

    def sidebar(row):
        return int(row["left"]) < 160

    # Go directly to Files. The fixed-header check compares positions around
    # wheel events inside that pane, not OCR text on an unrelated page.
    run("xdotool", "windowsize", "--sync", window, "890", "550")
    wait_for(window, image, "Logical")
    click(window, wait_for(window, image, "Files", region=sidebar))
    heading = wait_for(window, image, "Files", region=title)
    click(window, wait_for(window, image, "Folders"))
    # Keep the synthetic folder name short enough for compact mono-font OCR.
    # Require its exact folder row and the root witness before selecting it.
    click(window, wait_indexed_folder(window, image, "Overflow", content="South.txt"))
    wait_for(window, image, "Anchor.txt")
    column = wait_indexed_header(window, image)

    def check_fixed_header(rows):
        current = find(rows, "files", region=title)
        current_column = indexed_category_header(rows)
        if not current or abs(int(current["top"]) - int(heading["top"])) > 3:
            raise RuntimeError("Files heading moved when the wheel was over its rows")
        if not current_column or any(abs(int(current_column[key]) - int(column[key])) > 3
                                     for key in ("left", "top")):
            raise RuntimeError("Files column headings moved when the wheel was over its rows")

    # Group mode is opt-in. Right-click reviews a single file after clearing
    # the group. Do not click Trash on this read-only smoke path.
    first = wait_for(window, image, "Anchor.txt")
    visible = words(window, image)
    second = next((row for row in visible if
                   is_scroll_fixture_name(row["text"] or "")
                   and 0 < int(row["top"]) - int(first["top"]) < 100), None)
    if not second:
        raise RuntimeError("Expected a second visible file for multi-selection")
    # Read a blank part of the row so a delayed tooltip cannot satisfy
    # the test merely by drawing over the original text.
    row_y = int(first["top"]) + int(first["height"]) // 2
    # Blank end of the flexible name cell, before the responsive Category header.
    row_x = int(column["left"]) - 16
    def row_pixel():
        run("import", "-window", window, str(image), stdout=subprocess.DEVNULL)
        return run("convert", str(image), "-crop", f"1x1+{row_x}+{row_y}",
                   "txt:-", capture_output=True, text=True).stdout
    run("xdotool", "mousemove", "--window", window, "110", str(row_y))
    idle = row_pixel()
    hover_started = time.monotonic()
    run("xdotool", "mousemove", "--window", window, str(row_x), str(row_y))
    active = row_pixel()
    hover_elapsed = time.monotonic() - hover_started
    if idle == active:
        # Give the compositor one extra frame, not a tooltip-sized sleep.
        active = row_pixel()
        hover_elapsed = time.monotonic() - hover_started
    if idle == active:
        raise RuntimeError("Hover did not paint the indexed file row")
    print(f"File row hover paint observed within {hover_elapsed:.3f}s (capture included).", flush=True)
    click(window, first)
    wait_for(window, image, "selected")
    # Selection bar can move the list; locate the second row again.
    second = wait_for(window, image, second["text"])
    run("xdotool", "keydown", "Control_L")
    try:
        click(window, second)
    finally:
        run("xdotool", "keyup", "Control_L")
    for _ in range(10):
        observed = words(window, image)
        if "2selected" in normalize(" ".join(row["text"] for row in observed)):
            break
        time.sleep(.15)
    else:
        raise RuntimeError("Control+click did not select two files")
    click(window, wait_for(window, image, "Clear"))
    first = wait_for(window, image, "Anchor.txt")
    run("xdotool", "mousemove", "--window", window,
        str(int(first["left"]) + 4), str(int(first["top"]) + 4), "click", "3")
    wait_for(window, image, "Trash")
    run("xdotool", "key", "Escape")
    wait_for(window, image, "Anchor.txt", absent="Trash")
    # The rail belongs to the file pane, not to its fixed headings.
    run("xdotool", "mousemove", "--window", window, "868", "480", "click", "1")
    for _ in range(10):
        observed = words(window, image)
        if not find(observed, "anchortxt") and any(
            is_scroll_fixture_name(row["text"] or "") for row in observed
        ):
            check_fixed_header(observed)
            break
        time.sleep(.15)
    else:
        raise RuntimeError("Clicking the Files scrollbar did not move the file rows")
    print("Right click, Ctrl-click and scrollbar downward jump passed.", flush=True)
    # Return through the track itself; wheel ticks move a platform-dependent
    # distance and should be tested separately from the rail's full-range jump.
    run("xdotool", "mousemove", "--window", window, "868", str(int(first["top"]) - 8), "click", "1")
    wait_for(window, image, "Anchor.txt")
    print("Scrollbar returned to the top.", flush=True)

    # Leave the pointer over one row region for both directions and for
    # additional upward events at the upper boundary.
    run("xdotool", "mousemove", "--window", window, "700", "470")
    run("xdotool", "click", "--repeat", "13", "5")
    time.sleep(.35)
    rows = words(window, image)
    check_fixed_header(rows)
    if find(rows, "anchortxt") or not any(
        is_scroll_fixture_name(row["text"] or "") for row in rows
    ):
        raise RuntimeError("The rows inside the Files viewport did not scroll down")
    run("xdotool", "click", "--repeat", "20", "4")
    wait_for(window, image, "Anchor.txt")
    run("xdotool", "click", "--repeat", "4", "4")
    rows = words(window, image)
    check_fixed_header(rows)
    if not find(rows, "anchortxt"):
        raise RuntimeError("Upward wheel events at the list boundary moved the Files content")
    check_rail_grab(window, image)
    click(window, wait_for(window, image, "Root"))


def indexed_folder_word(rows, word):
    """Return an actual folder row, never a breadcrumb or file path."""
    label = normalize(word)
    kinds = [row for row in rows if normalize(row["text"] or "") == "folder"]
    for row in rows:
        if normalize(row["text"] or "") != label:
            continue
        x, y = int(row["left"]), int(row["top"])
        if y < 180:
            continue
        mid_y = y + int(row["height"]) / 2
        if any(int(kind["left"]) - x > 120
               and abs(int(kind["top"]) + int(kind["height"]) / 2 - mid_y) <= 7
               for kind in kinds):
            return row
    return None


def wait_indexed_folder(window, image, word, *, content=None):
    expiry = time.monotonic() + 18
    previous = None
    rows = []
    while time.monotonic() < expiry:
        rows = words(window, image)
        texts = " ".join(row["text"] for row in rows if row["text"])
        pending = any(phrase in normalize(texts)
                      for phrase in ("updatingfileresults", "preparingresults", "nomatchingfiles"))
        row = indexed_folder_word(rows, word)
        if not row and not pending and image is not None:
            # Exact name and Folder role in the same captured frame. Sparse
            # OCR can mistake a final lowercase l for t (CI Boreal/Boreat).
            # Dense OCR is an independent reading, never a fuzzy match.
            row = indexed_folder_word(image_words(image, psm=6), word)
        if row and not pending and (content is None or find_filename(rows, content)):
            point = (int(row["left"]), int(row["top"]))
            if previous and all(abs(a - b) <= 3 for a, b in zip(previous, point, strict=True)):
                return row
            previous = point
        else:
            previous = None
        time.sleep(.18)
    observed = " ".join(row["text"] for row in rows if row["text"])
    raise RuntimeError(f"Expected stable indexed folder {word!r} with {content!r}; last window text: {observed}")


def check_folder_hotkey_focus(window, image):
    click(window, wait_for(window, image, "Atlas"))
    click(window, wait_indexed_folder(window, image, "Boreal", content="Beacon.txt"))
    wait_for(window, image, "North.txt", absent="Beacon.txt")
    run("xdotool", "key", "alt+Up")
    wait_for(window, image, "Beacon.txt", absent="North.txt")
    run("xdotool", "key", "alt+Up")
    wait_for(window, image, "South.txt", absent="Beacon.txt")
    run("xdotool", "key", "ctrl+f")
    run("xdotool", "type", "quartz")
    wait_for(window, image, "matching", region=lambda row: int(row["left"]) > 185)

    run("xdotool", "key", "ctrl+a", "BackSpace")
    click(window, wait_indexed_folder(window, image, "Atlas", content="South.txt"))
    wait_for(window, image, "Beacon.txt", absent="South.txt")
    wait_indexed_folder(window, image, "Boreal", content="Beacon.txt")
    run("xdotool", "key", "ctrl+f", "alt+Up")
    wait_for(window, image, "South.txt", absent="Beacon.txt")
    # If search owned focus before moving up, it should still accept typing.
    run("xdotool", "type", "quartz")
    wait_for(window, image, "matching", region=lambda row: int(row["left"]) > 185)


def folder_switch_target(rows):
    """Locate the exact All files switch, even when OCR fuses its words."""
    def toolbar(row):
        return int(row["left"]) > 850 and 60 < int(row["top"]) < 110

    if fused := find(rows, "allfiles", region=toolbar):
        return fused
    first = find(rows, "all", region=toolbar)
    last = find(rows, "files", region=toolbar)
    if first and last and 0 < int(last["left"]) - int(first["left"]) < 45 and abs(int(last["top"]) - int(first["top"])) <= 5:
        return {**first, "width": str(int(last["left"]) + int(last["width"]) - int(first["left"]))}
    return None


def check_properties_escape_focus(window, image):
    def modal_content(row):
        return 290 < int(row["left"]) < 890 and int(row["top"]) > 160

    def menu_item(row):
        return int(row["left"]) > 870 and 105 < int(row["top"]) < 260

    def motion_switch(row):
        return int(row["left"]) < 175

    def open_menu_by_pointer():
        # The compact 34px folder-actions trigger sits just right of the
        # indexed location switch. Verify anchored menu before activating it.
        deadline = time.monotonic() + 18
        while time.monotonic() < deadline:
            if switch := folder_switch_target(words(window, image)):
                x = int(switch["left"]) + int(switch["width"]) + 28
                y = int(switch["top"]) + int(switch["height"]) // 2
                run("xdotool", "mousemove", "--window", window, str(x), str(y), "click", "1")
                return
            time.sleep(.18)
        raise RuntimeError("Expected the indexed All files switch beside folder actions")

    def properties_from_menu(*, keyboard=False):
        deadline = time.monotonic() + 18
        item = None
        while time.monotonic() < deadline:
            rows = words(window, image)
            copy = find(rows, "copy", region=menu_item)
            if copy:
                item = find(rows, "properties", region=menu_item)
                if not item:
                    # A focused border can confuse sparse OCR. Read the first
                    # row from the same captured pixels, near the Copy row.
                    x, y = int(copy["left"]) - 10, int(copy["top"]) - 49
                    crop = image.with_name("menu-properties-crop.png")
                    run("convert", str(image), "-crop", f"170x28+{x}+{y}", "+repage",
                        "-resize", "300%", "-colorspace", "gray", str(crop))
                    found = find(image_words(crop, psm=7), "properties")
                    if found:
                        item = {"left": str(x + int(found["left"]) // 3),
                                "top": str(y + int(found["top"]) // 3),
                                "width": str(max(1, int(found["width"]) // 3)),
                                "height": str(max(1, int(found["height"]) // 3))}
            if item:
                break
            time.sleep(.18)
        if not item:
            raise RuntimeError("Properties not visibly rendered in first folder menu row")
        if keyboard:
            run("xdotool", "key", "Return")
        else:
            click(window, item)
        wait_for(window, image, "Location", region=modal_content)

    # Escape restores the compact trigger; Return opens its menu, focused on
    # Properties. Another Return opens General, not the old Permissions tab.
    for reduced in (False, True):
        if reduced:
            click(window, wait_for(window, image, "Reduce", region=motion_switch))
        open_menu_by_pointer()
        properties_from_menu()
        click(window, wait_for(window, image, "Permissions", region=modal_content))
        wait_for(window, image, "Owner", absent="Location", region=modal_content)
        run("xdotool", "key", "--delay", "8", "Escape", "Return")
        properties_from_menu(keyboard=True)
        run("xdotool", "key", "Escape")
        wait_for(window, image, "South.txt", absent="Location")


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
    parser.add_argument("--properties-only", action="store_true",
                        help="check native Properties in an independent fresh session")
    parser.add_argument("--treemap-only", action="store_true",
                        help="check the native indexed Treemap in a fresh session")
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
        # Force the expanded full path to wrap below the non-destructive actions.
        cleanup_relative = "CacheFixture/__pycache__/" + "generated_" * 14 + "marker.cpython-312.pyc"
        for rel, size in {
            "Atlas/Beacon.txt": 4096, "Atlas/Boreal/North.txt": 8192,
            "Atlas/Boreal/Winter.png": 2048, "South.txt": 1024,
            cleanup_relative: 3000,
            "CacheFixture/.cache/UnverifiedBrowserBinary": 5000,
        }.items():
            file = root / rel
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(b"x" * size)
        if args.treemap_only:
            # Give Atlas a clearly readable rectangle rather than selecting a
            # legend label or relying on OCR in a sub-pixel tile.
            (root / "Atlas/Beacon.txt").write_bytes(b"b" * (1024 * 1024))
        # Test wheel motion in its own directly indexed folder so this never
        # depends on whether the root view includes descendants.
        overflow = root / "Overflow"
        overflow.mkdir()
        (overflow / "Anchor.txt").write_bytes(b"a" * 256)
        for i in range(72):
            (overflow / f"Item{i:02d}.txt").write_bytes(b"s" * (128 + i))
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
        if args.treemap_only:
            config = temp / "config" / "pira"
            config.mkdir(parents=True)
            (config / "appearance.json").write_text('{"theme_mode":"dark","motion":false}')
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
                if args.treemap_only:
                    run("xdotool", "windowsize", "--sync", window, "1160", "850")
                    click(window, wait_for(window, image, "Treemap", scroll=True,
                                           region=lambda row: int(row["left"]) > 185))
                    footer = wait_for(window, image, "Rectangle")
                    x, y = treemap_tile(image, footer)
                    run("xdotool", "mousemove", "--window", window, str(x), str(y), "click", "1")
                    wait_for(window, image, "below")
                    save_frame(image, args.screenshots, "treemap-drilled-scope")
                    switch = wait_for(window, image, "Rings", region=lambda row:
                                      int(row["left"]) > 185)
                    click(window, switch)
                    wait_for(window, image, "outer")
                    x, y = treemap_files_action(image, switch)
                    run("xdotool", "mousemove", "--window", window, str(x), str(y), "click", "1")
                    wait_for(window, image, "Beacon.txt", absent="South.txt")
                    print("Treemap opens Atlas and mode switching preserves the indexed scope.", flush=True)
                elif args.properties_only:
                    run("xdotool", "windowsize", "--sync", window, "1160", "850")
                    click(window, wait_for(window, image, "Files",
                                           region=lambda row: int(row["left"]) < 160))
                    click(window, wait_for(window, image, "Folders", region=lambda row:
                                           int(row["left"]) > 185 and int(row["top"]) < 160))
                    wait_for(window, image, "South.txt", absent="Beacon.txt")
                    check_properties_escape_focus(window, image)
                else:
                    check_page_scroll(window, image)
                    run("xdotool", "windowsize", "--sync", window, "880", "550")
                    click(window, wait_for(window, image, "Cleanup", region=lambda row: int(row["left"]) < 165))
                    wait_for(window, image, "Unverified", absent="UnverifiedBrowserBinary")
                    cleanup_summary = normalize(" ".join(
                        row["text"] for row in words(window, image) if row["text"]
                    ))
                    if "viewingallsuggestions1of1" not in cleanup_summary or "python" not in cleanup_summary:
                        raise RuntimeError(f"Expected exactly one CPython Cleanup candidate; observed {cleanup_summary}")
                    # Narrow rows intentionally elide long names. Expand the
                    # visible suggestion and verify the exact clipboard data,
                    # not the OCR rendition of the compact filename.
                    click(window, wait_for(window, image, "Show", region=lambda row:
                                           int(row["left"]) > 680 and 230 < int(row["top"]) < 470))
                    click(window, wait_cleanup_copy_path(window, image))
                    expected = root / cleanup_relative
                    for _ in range(10):
                        result = subprocess.run(
                            ["xclip", "-selection", "clipboard", "-o"],
                            capture_output=True, timeout=3,
                        )
                        if result.returncode == 0 and result.stdout == os.fsencode(expected):
                            break
                        time.sleep(.15)
                    else:
                        raise RuntimeError("Cleanup did not copy the exact approved fixture path")
                    print("Cleanup shows only the recognized fixture and copies its exact path.", flush=True)
                    click(window, wait_cleanup_disk_space(window, image))
                    # Both controls above must be usable in the compact view.
                    # The expanded panel may scroll; allow room for its outcome.
                    run("xdotool", "windowsize", "--sync", window, "1160", "850")
                    wait_for(window, image, "allocated", region=lambda row: int(row["left"]) > 185)
                    wait_for(window, image, "filesystem", region=lambda row: int(row["left"]) > 185)
                    save_frame(image, args.screenshots, "cleanup-space-inspected")
                    click_overview_sidebar(window, image)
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
                    click(window, wait_indexed_folder(window, image, "Boreal", content="Beacon.txt"))
                    wait_for(window, image, "North.txt", absent="Beacon.txt")
                    click(window, wait_for(window, image, "Back"))
                    wait_for(window, image, "Beacon.txt", absent="North.txt")
                    run("xdotool", "key", "alt+Right")
                    wait_for(window, image, "North.txt", absent="Beacon.txt")
                    run("xdotool", "key", "ctrl+f", "alt+Left")
                    wait_for(window, image, "Beacon.txt", absent="North.txt")
                    run("xdotool", "type", "quartz")
                    wait_for(window, image, "matching", region=lambda row: int(row["left"]) > 185)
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
                    click_all_categories(window, image)
                    wait_for(window, image, "Winter.png")
                    click(window, wait_up_button(window, image))
                    wait_for(window, image, "Beacon.txt", absent="North.txt")
                    click(window, wait_for(window, image, "Root"))
                    wait_for(window, image, "South.txt", absent="Beacon.txt")
                    check_folder_hotkey_focus(window, image)
                    run("xdotool", "key", "ctrl+a", "BackSpace")
                    wait_for(window, image, "South.txt")
                    # Palette results and aliases are tested by the native
                    # AT-SPI harness with dialog-scoped roles and exact text.
                    # Here retain the visual shortcut and cancellation check.
                    run("xdotool", "key", "ctrl+k")
                    wait_for(window, image, "section", region=lambda row: int(row["left"]) > 300)
                    run("xdotool", "key", "Escape")
                    wait_for(window, image, "South.txt")
                    print("Navigation palette opened visually and Escape preserved the Explorer.", flush=True)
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
    if args.treemap_only:
        print("Native folder area map and read-only mode switching passed.")
    elif args.properties_only:
        print("Properties, permissions, Escape and immediate re-entry passed in both motion modes.")
    else:
        print("Fixed Files viewport, drill-down, history, search, category and parent/root passed.")


if __name__ == "__main__":
    main()
