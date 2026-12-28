#!/usr/bin/env python3
"""Exercise unsigned archive layout and content checks without installing Pira."""
import importlib.util
import io
from pathlib import Path
import tarfile
import unittest

# Loading the existing CI verifier also makes its sibling release helpers available.

SCRIPTS = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("linux_payload", SCRIPTS / "verify-linux-payload.py")
assert SPEC is not None and SPEC.loader is not None
PAYLOAD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PAYLOAD)
from deb_payload import check_payload  # noqa: E402
PREFIX = "pira-0.1.0-alpha.1-linux-amd64"


def fixture(prefix, transform=lambda members: members):
    members = []
    for name in sorted(PAYLOAD.DIRECTORIES):
        info = tarfile.TarInfo(prefix + (f"/{name}" if name else ""))
        info.type = tarfile.DIRTYPE
        info.mode = 0o755
        members.append((info, b""))
    for name in sorted(PAYLOAD.FILES):
        source = PAYLOAD.COPIED_SOURCES.get(name)
        data = (PAYLOAD.ROOT / source).read_bytes() if source else name.encode()
        info = tarfile.TarInfo(f"{prefix}/{name}")
        info.mode = 0o644 if source else 0o755
        info.size = len(data)
        members.append((info, data))
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w:gz") as archive:
        for info, data in transform(members):
            archive.addfile(info, io.BytesIO(data))
    stream.seek(0)
    return stream


class LinuxPayload(unittest.TestCase):
    def test_signed_stream_accepts_only_complete_plain_tar(self):
        import gzip

        valid = gzip.decompress(fixture(".").read())
        check_payload(io.BytesIO(valid))
        for bad in (valid[:512], valid + b"x", valid + bytes(64 * 1024 + 1)):
            with self.subTest(length=len(bad)), self.assertRaises(ValueError):
                check_payload(io.BytesIO(bad))

    def test_signed_stream_rejects_duplicate_directories_before_member_reads(self):
        def duplicate_root(members):
            return members[:1] + members

        import gzip

        raw = gzip.decompress(fixture(".", duplicate_root).read())
        with self.assertRaisesRegex(ValueError, "duplicate member"):
            check_payload(io.BytesIO(raw))

    def test_deb_and_portable_roots_have_equal_manifests(self):
        deb = PAYLOAD.inspect(fixture("."), ".")
        portable = PAYLOAD.inspect(fixture(PREFIX), PREFIX)
        PAYLOAD.compare(portable, deb)

    def test_font_notices_are_exact_required_regular_files(self):
        import gzip
        for filename in ("Inter-OFL.txt", "JetBrainsMono-OFL.txt", "Vazirmatn-OFL.txt"):
            relative = f"usr/share/doc/pira/{filename}"
            self.assertEqual(PAYLOAD.COPIED_SOURCES[relative], f"apps/desktop/fonts/{filename}")
            self.assertIn(relative, PAYLOAD.inspect(fixture(PREFIX), PREFIX))

            def missing(members):
                return [(info, data) for info, data in members if not info.name.endswith("/" + relative)]

            def mutated(members):
                return [(info, bytes([data[0] ^ 1]) + data[1:]) if info.name.endswith("/" + relative)
                        else (info, data) for info, data in members]

            def unexpected(members):
                data = b"not an approved license"
                info = tarfile.TarInfo(f"{PREFIX}/usr/share/doc/pira/Unapproved-OFL.txt")
                info.size = len(data)
                return members + [(info, data)]

            with self.subTest(filename=filename):
                with self.assertRaisesRegex(ValueError, "Missing payload members"):
                    PAYLOAD.inspect(fixture(PREFIX, missing), PREFIX)
                with self.assertRaisesRegex(ValueError, "differs from the checkout"):
                    PAYLOAD.inspect(fixture(PREFIX, mutated), PREFIX)
                with self.assertRaisesRegex(ValueError, "missing required files"):
                    check_payload(io.BytesIO(gzip.decompress(fixture(".", missing).read())))
                with self.assertRaisesRegex(ValueError, "Unexpected file"):
                    PAYLOAD.inspect(fixture(PREFIX, unexpected), PREFIX)

    def test_mismatched_executable_is_rejected(self):
        deb = PAYLOAD.inspect(fixture("."), ".")
        portable = PAYLOAD.inspect(fixture(PREFIX), PREFIX)
        portable["usr/bin/pira"] = b"mismatched fixture digest"
        with self.assertRaisesRegex(ValueError, "Debian and portable files differ: usr/bin/pira"):
            PAYLOAD.compare(portable, deb)

    def test_missing_and_repeated_members(self):
        for transform in (lambda members: members[:-1], lambda members: members + members[-1:]):
            with self.assertRaises(ValueError):
                PAYLOAD.inspect(fixture(PREFIX, transform), PREFIX)

    def test_wrong_copied_notice_is_rejected(self):
        def changed(members):
            info, data = members[-1]
            return members[:-1] + [(info, bytes([data[0] ^ 1]) + data[1:])]

        with self.assertRaisesRegex(ValueError, "differs from the checkout"):
            PAYLOAD.inspect(fixture(PREFIX, changed), PREFIX)

    def test_links_or_unexpected_paths_are_rejected(self):
        for form in ("extra", "link"):
            def changed(members):
                info, data = members[-1]
                if form == "extra":
                    info.name = f"{PREFIX}/unexpected"
                else:
                    info.type = tarfile.SYMTYPE
                    info.linkname = "LICENSE"
                    info.size = 0
                return members[:-1] + [(info, data)]

            with self.assertRaisesRegex(ValueError, "Unexpected file or archive member type"):
                PAYLOAD.inspect(fixture(PREFIX, changed), PREFIX)

    def test_wrong_owner_or_permissions_are_rejected(self):
        for attribute, value in (("uid", 123), ("mode", 0o777)):
            def changed(members):
                setattr(members[-1][0], attribute, value)
                return members

            with self.assertRaises(ValueError):
                PAYLOAD.inspect(fixture(PREFIX, changed), PREFIX)


if __name__ == "__main__":
    unittest.main()
