#!/usr/bin/env python3
"""Exercise the Debian release control policy without dpkg, keys or install."""

import io
from pathlib import Path
import sys
import tarfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "release"))
from deb_control import TAR_LIMIT, check_control_tar

CONTROL = (
    b"Package: pira\nVersion: 0.1.0~alpha.1\nArchitecture: amd64\n"
    b"Maintainer: Pira maintainers\nDescription: Synthetic policy test\n"
    b" with a long description\n"
)


def archive(*entries):
    blob = io.BytesIO()
    with tarfile.open(fileobj=blob, mode="w:") as output:
        for name, mode, data, kind in entries:
            member = tarfile.TarInfo(name)
            member.type = kind
            member.mode = mode
            member.size = len(data)
            output.addfile(member, io.BytesIO(data))
    return blob.getvalue()


def file_entry(name="./control", data=CONTROL, mode=0o644):
    return (name, mode, data, tarfile.REGTYPE)


class ControlPolicy(unittest.TestCase):
    def test_plain_control_with_reviewed_runtime_dependencies(self):
        check_control_tar(archive(
            ("./", 0o755, b"", tarfile.DIRTYPE),
            file_entry(data=CONTROL + b"Recommends: fonts-dejavu-core, libvulkan1, mesa-vulkan-drivers\n"),
        ))

    def test_hook_or_package_trigger_is_rejected(self):
        for name in ("./postinst", "./prerm", "./triggers", "./conffiles", "./md5sums"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "unexpected Debian control member"):
                check_control_tar(archive(file_entry(), file_entry(name, b"fixture")))

    def test_risky_or_mismatched_relation_cannot_be_declared(self):
        for line in (b"Replaces: other\n", b"Conflicts: other\n", b"Depends: other\n",
                     b"PACKAGE: other\n", b"Pre-Depends: other\n"):
            with self.subTest(line=line), self.assertRaisesRegex(ValueError, "field|dependency"):
                check_control_tar(archive(file_entry(data=CONTROL + line)))

    def test_links_duplicates_paths_and_modes_are_refused(self):
        for entries in (
            (("./control", 0o644, b"", tarfile.SYMTYPE),),
            (file_entry(), file_entry("control")),
            (file_entry("../control"),),
            (file_entry(mode=0o755),),
        ):
            with self.subTest(entries=entries), self.assertRaisesRegex(ValueError, "unexpected Debian control member"):
                check_control_tar(archive(*entries))

    def test_trailing_data_multiple_stanzas_and_oversize_are_refused(self):
        with self.assertRaisesRegex(ValueError, "terminator"):
            check_control_tar(archive(file_entry()) + b"unexpected data")
        with self.assertRaisesRegex(ValueError, "one Debian control stanza"):
            check_control_tar(archive(file_entry(data=CONTROL + b"\nSection: utils\n")))
        with self.assertRaisesRegex(ValueError, "size policy"):
            check_control_tar(b"\0" * (TAR_LIMIT + 1))


if __name__ == "__main__":
    unittest.main(verbosity=2)
