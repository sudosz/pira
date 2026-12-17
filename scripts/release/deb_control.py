"""Fail-closed policy for Pira's Debian control archive (no extraction)."""

import argparse
import io
import os
import re
import selectors
import subprocess
import sys
import tarfile
import time

TAR_LIMIT = 64 * 1024
CONTROL_LIMIT = 4096
REQUIRED = {"package", "version", "architecture", "maintainer", "description"}
OPTIONAL = {"section", "priority", "homepage", "depends", "recommends"}
RELATIONS = {
    "depends": "libc6 (>= 2.39), libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0",
    "recommends": "fonts-dejavu-core, libvulkan1, mesa-vulkan-drivers",
}


def check_control(control):
    fields = {}
    previous = None
    for line in control.decode("utf-8").rstrip("\n").split("\n"):
        if not line:
            raise ValueError("expected one Debian control stanza")
        if any(ord(char) < 32 or ord(char) == 127 for char in line):
            raise ValueError("invalid Debian control field")
        if line.startswith(" "):
            if previous != "description":
                raise ValueError("only Description may have continuation lines")
            continue
        name, colon, value = line.partition(":")
        key = name.lower()
        if (
            not colon or not re.fullmatch(r"[A-Za-z][A-Za-z0-9-]*", name)
            or key not in REQUIRED | OPTIONAL or key in fields
        ):
            raise ValueError("unexpected or duplicate Debian control field")
        value = value.strip()
        if not value:
            raise ValueError("invalid Debian control field")
        if key in RELATIONS and value != RELATIONS[key]:
            raise ValueError("Debian dependency policy differs")
        fields[key] = value
        previous = key
    if not REQUIRED <= fields.keys():
        raise ValueError("Debian control file lacks required fields")
    if fields["package"] != "pira":
        raise ValueError("unexpected Debian package name")


def check_control_tar(raw):
    """Accept exactly one control file and, optionally, the archive root."""
    if not 0 < len(raw) <= TAR_LIMIT:
        raise ValueError("Debian control archive exceeds size policy")
    root = False
    control = None
    next_offset = 0
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as archive:
        for entry in archive:
            if (
                entry.offset != next_offset or entry.offset_data != entry.offset + 512
                or entry.pax_headers
            ):
                raise ValueError("unexpected Debian control archive extension")
            next_offset = entry.offset_data + (entry.size + 511) // 512 * 512
            if entry.isdir() and entry.name in {".", "./"} and not root and entry.size == 0:
                root = True
            elif (
                entry.name in {"control", "./control"} and control is None
                and entry.type in {tarfile.REGTYPE, tarfile.AREGTYPE}
                and 0 < entry.size <= CONTROL_LIMIT and entry.mode == 0o644
            ):
                with archive.extractfile(entry) as member:
                    control = member.read()
            else:
                raise ValueError("unexpected Debian control member (including hooks)")
    if len(raw) < next_offset + 1024 or any(raw[next_offset:]):
        raise ValueError("invalid Debian control archive terminator")
    if control is None:
        raise ValueError("Debian control file is missing")
    check_control(control)


def check_package_control(package):
    """Read bounded control bytes via dpkg-deb; never execute package contents."""
    with subprocess.Popen(
        ["dpkg-deb", "--ctrl-tarfile", package], stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env={**os.environ, "LC_ALL": "C"},
    ) as process:
        try:
            buffer = bytearray()
            deadline = time.monotonic() + 10
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                while len(buffer) <= TAR_LIMIT:
                    left = deadline - time.monotonic()
                    if left <= 0 or not selector.select(left):
                        raise ValueError("Debian control read timed out")
                    chunk = os.read(process.stdout.fileno(), 8192)
                    if not chunk:
                        break
                    buffer.extend(chunk)
            if len(buffer) > TAR_LIMIT:
                raise ValueError("Debian control archive exceeds size policy")
            if process.wait(timeout=max(0, deadline - time.monotonic())):
                raise ValueError("unable to read the Debian control archive")
            check_control_tar(buffer)
        finally:
            if process.poll() is None:
                process.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package")
    args = parser.parse_args()
    try:
        check_package_control(args.package)
    except (ValueError, OSError, subprocess.SubprocessError, tarfile.TarError) as error:
        return f"Debian control verification failed: {error}"
    print("Verified Pira Debian control metadata; no package hooks accepted.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
