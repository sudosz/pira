#!/usr/bin/env python3
"""Test package-review smoke assertions without a desktop or host inventory."""
import contextlib
import io
import runpy
from pathlib import Path
import unittest
from unittest.mock import patch

source = runpy.run_path(str(Path(__file__).with_name("smoke-atspi-linux.py")))
check = source["check_package_review"]


class ToolsFixture:
    def __init__(self, provider, orphan_count=0, empty_notice=True):
        self.provider = provider
        self.orphan_count = orphan_count
        self.empty_notice = empty_notice
        self.clicks = []

    def find(self, label):
        labels = {"List installed packages"}
        if self.clicks == ["List installed packages"]:
            labels.add(f"Installed packages · {self.provider}")
            if self.provider == "pacman":
                labels.add("Review orphan candidates")
        if self.clicks == ["List installed packages", "Review orphan candidates"]:
            labels.add("Orphan candidates · pacman")
            if self.orphan_count == 0 and self.empty_notice:
                labels.add("No orphan candidates reported by pacman.")
        return label if label in labels else None

    def statuses(self):
        if len(self.clicks) == 1:
            return ["22 results"]
        if len(self.clicks) == 2:
            return [f"{self.orphan_count} results"]
        return []


class PackageReviewTests(unittest.TestCase):
    def drive(self, fixture):
        def immediate(callback, name):
            result = callback()
            if not result:
                raise AssertionError(name)
            return result

        with patch.dict(check.__globals__, wait=immediate), contextlib.redirect_stdout(io.StringIO()):
            check(fixture.provider, fixture.find, fixture.clicks.append, fixture.statuses)

    def test_dpkg_has_no_orphan_action(self):
        fixture = ToolsFixture("dpkg")
        self.drive(fixture)
        self.assertEqual(fixture.clicks, ["List installed packages"])

    def test_pacman_requires_separate_action_for_empty_and_nonempty_results(self):
        for count in (0, 3):
            with self.subTest(count=count):
                fixture = ToolsFixture("pacman", count)
                self.drive(fixture)
                self.assertEqual(fixture.clicks,
                                 ["List installed packages", "Review orphan candidates"])

    def test_empty_count_without_empty_message_fails(self):
        with self.assertRaisesRegex(AssertionError, "no-orphans"):
            self.drive(ToolsFixture("pacman", empty_notice=False))

    def test_inventory_cannot_appear_before_action(self):
        fixture = ToolsFixture("pacman")
        fixture.clicks.append("List installed packages")
        with self.assertRaisesRegex(AssertionError, "ran on navigation"):
            self.drive(fixture)


if __name__ == "__main__":
    unittest.main()
