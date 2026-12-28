#!/usr/bin/env python3
"""Exercise Explorer OCR targeting on synthetic frames without X11."""
import runpy
import unittest
from pathlib import Path
from unittest.mock import patch

SMOKE = runpy.run_path(str(Path(__file__).with_name("smoke-explorer-linux.py")))
PICK = SMOKE["indexed_folder_word"]
WAIT = SMOKE["wait_indexed_folder"]


def row(word, left, top):
    return {"text": word, "left": str(left), "top": str(top),
            "height": "12", "width": "45"}


class ExplorerTarget(unittest.TestCase):
    def test_only_a_folder_row_is_clickable(self):
        breadcrumb = row("Atlas", 190, 65)
        file_path = row("Atlas", 650, 280)
        folder_kind = row("Folder", 430, 280)
        self.assertIsNone(PICK([breadcrumb, file_path, folder_kind], "Atlas"))
        folder = row("Atlas", 245, 280)
        self.assertEqual(PICK([breadcrumb, file_path, folder_kind, folder], "Atlas"), folder)

    def test_scroll_fixture_requires_exact_stable_folder_row(self):
        folder = row("Overflow", 245, 280)
        kind = row("Folder", 430, 280)
        root_file = row("South.txt", 245, 310)
        self.assertEqual(PICK([folder, kind, root_file], "Overflow"), folder)
        self.assertIsNone(PICK([row("OverfIow", 245, 280), kind, root_file], "Overflow"))
        self.assertIsNone(PICK([row("Overflow", 245, 65), kind], "Overflow"))
        self.assertIsNone(PICK([folder, row("Document", 430, 280)], "Overflow"))

    def test_dense_folder_read_recovers_exact_same_frame_only(self):
        # Actual CI frame: sparse psm11 read Boreat, dense psm6 read Boreal;
        # both readings showed the current real Folder row at y=286.
        boreat = dict(row("Boreat", 259, 286), width="49", height="10")
        boreal = dict(boreat, text="Boreal")
        kind = dict(row("Folder", 585, 286), width="35", height="9")
        beacon = row("Beacon.txt", 259, 330)
        sparse = [boreat, kind, beacon]
        rich = [boreal, kind]
        self.assertIsNone(PICK(sparse, "Boreal"))
        self.assertEqual(PICK(rich, "Boreal"), boreal)
        self.assertIsNone(PICK([boreal, dict(kind, top="345")], "Boreal"))
        with patch.dict(WAIT.__globals__, {"words": lambda *_: sparse,
                                           "image_words": lambda _, psm: rich}):
            self.assertEqual(WAIT("synthetic", Path("same-frame.png"), "Boreal", content="Beacon.txt"), boreal)

    def test_split_filename_witness_is_exact_and_same_row(self):
        find_filename = SMOKE["find_filename"]
        first = dict(row("South.", 245, 310), width="40")
        ext = dict(row("txt", 287, 311), width="25")
        self.assertEqual(find_filename([first, ext], "South.txt")["text"], "South.txt")
        self.assertIsNone(find_filename([first, dict(ext, top="340")], "South.txt"))
        self.assertIsNone(find_filename([first, dict(ext, left="700")], "South.txt"))
        self.assertIsNone(find_filename([first, dict(ext, text="zip")], "South.txt"))
        self.assertIsNone(find_filename([dict(first, text="North."), ext], "South.txt"))
        stable = [row("Overflow", 245, 280), row("Folder", 430, 280), first, ext]
        with patch.dict(WAIT.__globals__, {"words": lambda *_: next(frames)}):
            frames = iter([stable, stable])
            self.assertEqual(WAIT("synthetic", None, "Overflow", content="South.txt"), stable[0])

    def test_responsive_header_witness_requires_aligned_columns(self):
        header = SMOKE["indexed_category_header"]
        stray = row("Category", 540, 105)
        category = row("caTEGoRY", 435, 235)
        logical = row("LOGICAL", 565, 236)
        modified = row("MODIFIED", 669, 235)
        self.assertEqual(header([stray, category, logical, modified]), category)
        self.assertIsNone(header([stray, logical, modified]))
        self.assertIsNone(header([category, logical, row("MODIFIED", 669, 281)]))
        self.assertIsNone(header([category, row("LOGICAL", 402, 235), modified]))
        # Sparse OCR bounding boxes include the sort glyph; the rendered
        # header remains one band (observed from the actual CI frame).
        self.assertEqual(header([category, row("LOGICAL", 562, 224), modified]), category)
        self.assertIsNone(header([category, row("LOGICAL", 562, 260), modified]))
        self.assertIsNone(header([category, logical, row("MODIFIED", 669, 224)]))

    def test_copy_path_never_targets_summary_or_unrelated_path(self):
        target = SMOKE["copy_path_target"]
        summary = row("Copy", 730, 122)
        summary_end = row("summary", 777, 122)
        copy = row("Copy", 230, 350)
        path = row("path", 278, 351)
        self.assertEqual(target([summary, summary_end, copy, path]), copy)
        self.assertIsNone(target([summary, summary_end, copy, row("path", 278, 395)]))
        self.assertIsNone(target([summary, row("path", 640, 122)]))
        joined = row("Copy path", 230, 350)
        self.assertEqual(target([summary, summary_end, joined]), joined)

    def test_disk_space_action_requires_exact_current_label_and_same_row(self):
        target = SMOKE["cleanup_disk_space_target"]
        whole = row("Check disk space", 380, 420)
        check = dict(row("Check", 380, 420), width="32")
        disk = dict(row("disk", 416, 421), width="24")
        space = row("space", 445, 420)
        self.assertEqual(target([whole]), whole)
        self.assertEqual(target([check, disk, space]), check)
        self.assertEqual(target([check, row("disk space", 416, 420)]), check)
        self.assertIsNone(target([row("Inspect", 380, 420)]))
        self.assertIsNone(target([check, disk, dict(space, top="455")]))
        self.assertIsNone(target([check, disk, dict(space, left="720")]))
        self.assertIsNone(target([check, disk, row("usage", 445, 420)]))
        self.assertIsNone(target([row("Check disk space", 40, 420)]))

    def test_up_icon_fusion_requires_toolbar_neighbor(self):
        target = SMOKE["up_button_target"]
        forward = row("Forward", 287, 80)
        fused = row("tUp", 360, 80)
        unrelated = row("tUp", 360, 220)
        self.assertEqual(target([forward, fused, unrelated]), fused)
        self.assertEqual(target([forward, row("Up", 357, 81)]), row("Up", 357, 81))
        self.assertIsNone(target([fused, unrelated]))
        self.assertIsNone(target([forward, unrelated, row("Up", 690, 80)]))

    def test_single_ocr_word_can_include_the_selection_count(self):
        find = SMOKE["find"]
        whole = row("1selected", 50, 25)
        self.assertEqual(find([whole], "selected"), whole)
        self.assertIsNone(find([row("unselected", 50, 25), row("0selected", 50, 26)],
                               "selected"))

    def test_scroll_fixture_name_requires_exact_known_filename(self):
        check = SMOKE["is_scroll_fixture_name"]
        self.assertTrue(check("Item71.txt"))
        self.assertTrue(check("Item00.txt"))
        self.assertFalse(check("Item72.txt"))
        self.assertFalse(check("ltem71.txt"))
        self.assertFalse(check("Item71.zip"))
        self.assertFalse(check("Item71.txt.bak"))

    def test_scroll_anchor_recovery_needs_visible_exact_matching_row(self):
        recover = SMOKE["recover_scroll_anchor"]
        rows = [row("Category", 399, 234), row("LOGICAL", 580, 224),
                row("MODIFIED", 659, 234), row("Document", 399, 280),
                row("256B", 606, 279), row("Item71.txt", 236, 317)]
        anchor = row("Anchor.txt", 236, 279)
        self.assertEqual(recover(rows, [anchor]), anchor)
        self.assertIsNone(recover(rows, [row("Anchor.txt", 236, 80)]))
        self.assertIsNone(recover(rows, [row("Anchor.txt", 700, 279)]))
        self.assertIsNone(recover(rows, [row("NotAnchor.txt", 236, 279)]))
        self.assertIsNone(recover(rows[:-2], [anchor]))
        self.assertIsNone(recover(rows + [anchor], [anchor]))

    def test_scroll_anchor_recovery_recognizes_split_size_on_same_row(self):
        recover = SMOKE["recover_scroll_anchor"]
        # Exact compact Zeus capture: 256 at x634/y282, B at x665/y274;
        # the dense pass sees Anchor.txt at x236/y282.
        number = dict(row("256", 634, 282), width="40", height="11")
        unit = dict(row("B", 665, 274), width="7", height="28")
        rows = [row("CATEGORY", 495, 237), row("LOGICAL...", 589, 237),
                row("MODIFIED", 687, 237), row("Document", 489, 283),
                number, row("Item71.txt", 236, 317)]
        anchor = row("Anchor.txt", 236, 282)
        self.assertEqual(recover(rows + [unit], [anchor]), anchor)
        self.assertIsNone(recover(rows, [anchor]))
        self.assertIsNone(recover(rows + [dict(unit, top="310")], [anchor]))
        self.assertIsNone(recover(rows + [dict(unit, left="720")], [anchor]))
        self.assertIsNone(recover(rows + [unit], [row("Anchor.txt", 236, 317)]))
        self.assertIsNone(recover(rows + [unit], [row("Anchor.tx", 236, 282)]))

    def test_folder_switch_target_requires_actual_toolbar_location(self):
        target = SMOKE["folder_switch_target"]
        fused = row("Allfiles", 1052, 80)
        self.assertEqual(target([fused]), fused)
        split = [row("All", 1052, 80), row("files", 1070, 80)]
        self.assertEqual(target(split)["left"], "1052")
        self.assertIsNone(target([row("All", 1052, 80), row("files", 1070, 240)]))
        self.assertIsNone(target([row("Allfiles", 235, 280)]))

    def test_stale_frame_cannot_confirm_a_target(self):
        stable = [row("Atlas", 245, 280), row("Folder", 430, 280), row("South.txt", 245, 310)]
        stale = stable + [row("No matching files", 245, 340)]
        moved = [row("Atlas", 255, 280), *stable[1:]]
        with patch.dict(WAIT.__globals__, {"words": lambda *_: next(frames)}):
            frames = iter([stale, stable, moved, stable, stable])
            self.assertEqual(WAIT("synthetic", None, "Atlas", content="South.txt"), stable[0])
            self.assertEqual(list(frames), [])


if __name__ == "__main__":
    unittest.main()
