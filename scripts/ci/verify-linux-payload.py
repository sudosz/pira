#!/usr/bin/env python3
"""Compare both Linux binary payloads, before extracting or running either."""
import hashlib
from pathlib import Path
import re
import subprocess
import sys
import tarfile

ROOT = Path(__file__).resolve().parents[2]
BINARIES = {"usr/bin/pira", "usr/bin/pira-desktop"}
DOC = "usr/share/doc/pira"
COPIED_SOURCES = {
    "usr/share/applications/io.github.sudosz.pira.desktop": "packaging/linux/io.github.sudosz.pira.desktop",
    "usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg": "packaging/linux/io.github.sudosz.pira.svg",
    **{f"{DOC}/{name}": name for name in ("README.md", "CHANGELOG.md", "LICENSE", "LICENSE-APACHE")},
    f"{DOC}/MIT-legacy.txt": "docs/licenses/MIT-legacy.txt",
    f"{DOC}/licensing.md": "docs/licensing.md",
    f"{DOC}/Inter-OFL.txt": "apps/desktop/fonts/Inter-OFL.txt",
    f"{DOC}/Vazirmatn-OFL.txt": "apps/desktop/fonts/Vazirmatn-OFL.txt",
}
FILES = BINARIES | COPIED_SOURCES.keys()
DIRECTORIES = {""} | {
    str(parent) for path in FILES for parent in Path(path).parents if parent != Path(".")
}
MAX_BINARY_BYTES = 128 * 1024 * 1024


def inspect(stream, prefix):
    seen = set()
    digests = {}
    with tarfile.open(fileobj=stream, mode="r|*") as archive:
        for member in archive:
            raw = member.name
            if raw == prefix:
                name = ""
            elif raw.startswith(prefix + "/"):
                name = raw[len(prefix) + 1 :]
            else:
                raise ValueError(f"Unexpected archive path: {raw!r}")
            if name in seen or member.uid != 0 or member.gid != 0:
                raise ValueError(f"Repeated member or wrong owner: {raw!r}")
            seen.add(name)
            if member.isdir():
                if name not in DIRECTORIES or member.mode != 0o755 or member.size != 0:
                    raise ValueError(f"Unexpected directory or mode: {raw!r}")
                continue
            if (member.type not in (tarfile.REGTYPE, tarfile.AREGTYPE)
                    or member.sparse is not None or name not in FILES):
                raise ValueError(f"Unexpected file or archive member type: {raw!r}")
            expected_mode = 0o755 if name in BINARIES else 0o644
            expected_source = COPIED_SOURCES.get(name)
            limit = MAX_BINARY_BYTES if expected_source is None else (ROOT / expected_source).stat().st_size
            if member.mode != expected_mode or not 0 < member.size <= limit:
                raise ValueError(f"Unexpected file mode or size: {raw!r}")
            source = archive.extractfile(member)
            if source is None:
                raise ValueError(f"Unreadable archive file: {raw!r}")
            with source:
                digest = hashlib.file_digest(source, "sha256").digest()
            if expected_source is not None:
                expected = hashlib.sha256((ROOT / expected_source).read_bytes()).digest()
                if digest != expected:
                    raise ValueError(f"Packaged file differs from the checkout: {name}")
            digests[name] = digest
    if seen != DIRECTORIES | FILES:
        raise ValueError(f"Missing payload members: {sorted((DIRECTORIES | FILES) - seen)!r}")
    return digests


def verify(deb, portable):
    prefix = portable.name.removesuffix(".tar.gz")
    if re.fullmatch(r"pira-[0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+-linux-(amd64|arm64)", prefix) is None:
        raise ValueError("Unexpected portable filename.")
    if deb.name != f"{prefix}.deb":
        raise ValueError("Debian and portable filenames must identify the same build.")
    with portable.open("rb") as stream:
        portable_files = inspect(stream, prefix)
    with subprocess.Popen(
        ["dpkg-deb", "--fsys-tarfile", str(deb.resolve())], stdout=subprocess.PIPE
    ) as process:
        assert process.stdout is not None
        try:
            deb_files = inspect(process.stdout, ".")
            # Consume tar padding to let dpkg-deb finish the complete stream.
            while process.stdout.read(64 * 1024):
                pass
        except BaseException:
            process.terminate()
            raise
        if process.wait() != 0:
            raise ValueError("Cannot read the complete Debian payload.")
    compare(portable_files, deb_files)


def compare(portable_files, deb_files):
    if portable_files != deb_files:
        mismatches = sorted(name for name in FILES if portable_files[name] != deb_files[name])
        raise ValueError(f"Debian and portable files differ: {', '.join(mismatches)}")


if __name__ == "__main__":
    try:
        if len(sys.argv) != 3:
            raise ValueError("Usage: verify-linux-payload.py DEB PORTABLE.tar.gz")
        verify(Path(sys.argv[1]), Path(sys.argv[2]))
    except (OSError, ValueError, tarfile.TarError) as error:
        sys.exit(str(error))
