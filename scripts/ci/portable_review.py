"""Shared bounded, non-executing portable artifact inspection helpers."""
import gzip
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
import tarfile

ROOT = Path(__file__).resolve().parents[2]
MAX_ARTIFACT = 1024**3
MAX_SOURCE_EXPANSION = 4 * MAX_ARTIFACT
MAX_METADATA = 64 * 1024
MAX_SOURCE_MEMBERS = 200_000


def require(check, error):
    if not check:
        raise ValueError(error)


def git(*args):
    return subprocess.run(("git", "-C", ROOT, *args), check=True, capture_output=True).stdout


class BoundedDecompression:
    """Bound decompressed bytes, including tar's internally parsed metadata."""

    def __init__(self, source, limit):
        self.source = source
        self.remaining = limit

    def read(self, count):
        # POSIX tar streaming requests fixed positive-size chunks.
        data = self.source.read(min(count, self.remaining + 1))
        self.remaining -= len(data)
        require(self.remaining >= 0, "Decompressed archive is too large")
        return data

    def finish(self):
        # tar can stop before gzip's trailer. Verify its CRC and bound any
        # remaining data as well, rather than ignoring an appended gzip stream.
        while self.read(64 * 1024):
            pass


def tracked_source(commit):
    expected = {}
    for rec in git("ls-tree", "-r", "-z", commit).split(b"\0"):
        if not rec:
            continue
        fields, name = rec.split(b"\t", 1)
        mode, kind, oid = fields.decode("ascii").split(" ")
        require(kind == "blob" and mode in ("100644", "100755"), "Unexpected tracked source type")
        expected["pira-source/" + name.decode("utf-8")] = (int(mode[-3:], 8), oid)
    return expected


def git_blob(archive, item, oid):
    hasher = hashlib.new({40: "sha1", 64: "sha256"}[len(oid)])
    hasher.update(f"blob {item.size}\0".encode("ascii"))
    with archive.extractfile(item) as contents:
        for chunk in iter(lambda: contents.read(1024 * 1024), b""):
            hasher.update(chunk)
    return hasher.hexdigest()


def inspect_source(path, commit, *, exact_checkout=False):
    # In review mode verify every tracked blob, not only Cargo.lock/LICENSE.
    tracked = tracked_source(commit) if exact_checkout else None
    exact = {"pira-source/LICENSE": "LICENSE", "pira-source/Cargo.lock": "Cargo.lock"}
    config = "pira-source/.cargo/config.toml"
    seen = set()
    vendored = False
    with gzip.open(path, "rb") as raw:
        bounded = BoundedDecompression(raw, MAX_SOURCE_EXPANSION)
        with tarfile.open(fileobj=bounded, mode="r|") as archive:
            for member in archive:
                name = member.name
                relative = PurePosixPath(name)
                parts = relative.parts
                require(
                    1 <= len(parts) and parts[0] == "pira-source"
                    and ".." not in parts and relative.as_posix() == name
                    and "\\" not in name and ":" not in name,
                    "Invalid source path",
                )
                require(member.isfile() or member.isdir(), "Source archive contains a non-file entry")
                require(name not in seen and len(seen) < MAX_SOURCE_MEMBERS,
                        "Duplicate source archive entry or excessive inventory")
                seen.add(name)
                if tracked is not None:
                    if name in tracked:
                        mode, oid = tracked.pop(name)
                        require(member.isfile() and member.mode == mode and git_blob(archive, member, oid) == oid,
                                f"Wrong corresponding source: {name}")
                    elif member.isfile():
                        require(name == config or name.startswith("pira-source/vendor/"),
                                f"Unexpected corresponding source: {name}")
                if name in exact or name == config:
                    require(member.isfile() and 0 < member.size <= MAX_ARTIFACT,
                            f"Unexpected source entry: {name}")
                    # A streaming archive cannot rewind a tracked blob. Its
                    # bytes were already checked above in exact-checkout mode.
                    if name == config or tracked is None:
                        if name == config:
                            require(member.size <= MAX_METADATA, "Oversized Cargo vendor config")
                        with archive.extractfile(member) as item:
                            contents = item.read()
                        if name == config:
                            require(b'directory = "vendor"' in contents, "Missing offline Cargo vendor configuration")
                        else:
                            require(contents == git("show", f"{commit}:{exact[name]}"), "Wrong corresponding source")
                vendored |= bool(re.fullmatch(r"pira-source/vendor/[^/]+/Cargo\.toml", name) and member.isfile())
        bounded.finish()
    require(tracked is None or not tracked, "Missing tracked source files")
    require(vendored and seen >= set(exact) | {config}, "Missing Cargo source or lock/license entries")


def checked_json(data):
    def mapping(pairs):
        result = {}
        for name, value in pairs:
            require(name not in result, "Duplicate build metadata key")
            result[name] = value
        return result

    return json.loads(data, object_pairs_hook=mapping)


def open_regular_at(directory, name):
    try:
        fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
    except OSError as error:
        raise ValueError(f"Cannot open bundle member without following links: {name}") from error
    try:
        require(stat.S_ISREG(os.fstat(fd).st_mode), f"Expected a regular file: {name}")
        return os.fdopen(fd, "rb")
    except BaseException:
        os.close(fd)
        raise


def snapshot_pinned(out, entries, metadata_name, work, pin, *, allow_crlf=False):
    require(re.fullmatch(r"[a-f0-9]{64}", pin), "Expected exact lowercase inventory SHA-256")
    snapshot = work / "snapshot"
    snapshot.mkdir(mode=0o700)
    try:
        directory = os.open(out, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    except OSError as error:
        raise ValueError("Cannot open candidate directory without following links") from error
    try:
        with open_regular_at(directory, "SHA256SUMS") as source:
            inventory = source.read(MAX_METADATA + 1)
        require(0 < len(inventory) <= MAX_METADATA and hashlib.sha256(inventory).hexdigest() == pin,
                "Inventory does not match approved SHA-256")
        lines = inventory.decode("ascii").splitlines(keepends=True)
        require(len(lines) == len(entries), "Unexpected inventory")
        for line, entry in zip(lines, entries):
            ending = r"\r?\n" if allow_crlf else r"\n"
            match = re.fullmatch(r"([a-f0-9]{64})  " + re.escape(entry) + ending, line)
            require(match, "Unexpected inventory name, order or format")
            with open_regular_at(directory, entry) as source, (snapshot / entry).open("xb") as dest:
                limit = MAX_METADATA if entry == metadata_name else MAX_ARTIFACT
                size = os.fstat(source.fileno()).st_size
                require(0 < size <= limit, "Unexpected candidate file size")
                digest = hashlib.sha256()
                copied = 0
                for chunk in iter(lambda: source.read(1024 * 1024), b""):
                    copied += len(chunk)
                    require(copied <= size, "Candidate size changed")
                    digest.update(chunk)
                    dest.write(chunk)
                require(copied == size and digest.hexdigest() == match[1],
                        f"Candidate does not match pinned inventory: {entry}")
    finally:
        os.close(directory)
    return snapshot
