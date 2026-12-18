#!/usr/bin/env python3
"""Rehearse a thin debug macOS app bundle without distribution signing."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import plistlib
import re
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[2]
APP = "Pira.app/Contents"
DESKTOP = f"{APP}/MacOS/pira-desktop"
PLIST = f"{APP}/Info.plist"
CLI = "pira"
INFO = "BUILD-INFO.json"
SOURCE = "Pira-Source.tar.gz"
NOTICES = {
    f"notices/{Path(name).name}": name for name in (
        "README.md", "CHANGELOG.md", "LICENSE", "LICENSE-APACHE",
        "docs/licenses/MIT-legacy.txt", "docs/licensing.md",
        "apps/desktop/fonts/Inter-OFL.txt", "apps/desktop/fonts/Vazirmatn-OFL.txt",
    )
}
EXECUTABLES = (DESKTOP, CLI)
ARCHES = {"x86_64": 0x01000007, "arm64": 0x0100000C}
MAX_ARTIFACT = 1024**3
MAX_SOURCE_EXPANSION = 4 * MAX_ARTIFACT
MAX_METADATA = 64 * 1024
MAX_SOURCE_MEMBERS = 200_000


def require(check, error):
    if not check:
        raise ValueError(error)


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def git(*args):
    return run("git", "-C", ROOT, *args, capture_output=True).stdout


def assert_macho(path, arch):
    with path.open("rb") as f:
        assert_macho_header(f.read(32), arch, path)


def assert_macho_header(header, arch, name):
    require(len(header) == 32, f"Missing Mach-O header: {name}")
    magic, cpu, _, kind, _, _, _, _ = struct.unpack("<8I", header)
    require(
        magic == 0xFEEDFACF and cpu == ARCHES[arch] and kind == 2,
        f"Expected a thin {arch} Mach-O executable: {name}",
    )


def plist(version):
    numbers = version.split("-alpha.")[0]
    return {
        "CFBundleIdentifier": "io.github.sudosz.pira",
        "CFBundleName": "Pira",
        "CFBundleDisplayName": "Pira",
        "CFBundleExecutable": "pira-desktop",
        "CFBundlePackageType": "APPL",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleShortVersionString": numbers,
        "CFBundleVersion": "1",  # Exact debug build identity is in BUILD-INFO.json.
    }


def sha256(path):
    checksum = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024 * 1024), b""):
            checksum.update(block)
    return checksum.hexdigest()


def manifest(out, name):
    return "".join(f"{sha256(out / filename)}  {filename}\n" for filename in (name, SOURCE, INFO))


def pack(out, name, commit, arch, version, binary_dir):
    require(not out.exists(), "Expected an unused artifact output directory")
    binaries = {DESKTOP: binary_dir / "pira-desktop", CLI: binary_dir / "pira"}
    for binary in binaries.values():
        assert_macho(binary, arch)
        require(os.access(binary, os.X_OK), f"Missing executable bit: {binary}")
    epoch = int(git("show", "-s", "--format=%ct", commit))
    with tempfile.TemporaryDirectory(prefix="pira-mac-", dir=out.parent) as tmp:
        work = Path(tmp)
        artifact = work / "artifact"
        artifact.mkdir()
        source = work / "pira-source"
        with tempfile.TemporaryFile() as tracked:
            run("git", "-C", ROOT, "-c", "core.autocrlf=false", "-c", "core.eol=lf", "-c", "tar.umask=0022",
                "archive", "--format=tar", "--prefix=pira-source/", commit, stdout=tracked)
            tracked.seek(0)
            run("tar", "-xf", "-", "-C", work, stdin=tracked, umask=0o022)
        config = source / ".cargo" / "config.toml"
        require(not config.exists() and not config.with_suffix("").exists(), "Unexpected Cargo configuration")
        config.parent.mkdir(exist_ok=True)
        with config.open("wb") as f:
            run("cargo", "vendor", "--locked", "--versioned-dirs", "vendor", cwd=source, stdout=f)
        run("cargo", "metadata", "--offline", "--locked", "--format-version", "1", cwd=source, stdout=subprocess.DEVNULL)
        run("tar", "-czf", artifact / SOURCE, "-C", work, source.name, env={**os.environ, "COPYFILE_DISABLE": "1"})
        info = {
            "commit": commit, "arch": arch, "profile": "debug", "version": version,
            "source": SOURCE, "distribution_signed": False,
            "rust": run("rustc", "--version", capture_output=True, text=True, cwd=ROOT).stdout.strip(),
        }
        (artifact / INFO).write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")
        plist_path = work / "Info.plist"
        plist_path.write_bytes(plistlib.dumps(plist(version)))
        files = {**binaries, PLIST: plist_path, INFO: artifact / INFO}
        files.update({key: source / relative for key, relative in NOTICES.items()})
        with tarfile.open(artifact / name, "w:gz") as bundle:
            for filename, file in sorted(files.items()):
                entry = bundle.gettarinfo(str(file), filename)
                require(entry.isfile(), f"Not a regular file: {file}")
                entry.uid = entry.gid = 0
                entry.uname = entry.gname = ""
                entry.mode = 0o755 if filename in EXECUTABLES else 0o644
                entry.mtime = epoch
                with file.open("rb") as contents:
                    bundle.addfile(entry, contents)
        (artifact / "SHA256SUMS").write_text(manifest(artifact, name), encoding="ascii")
        artifact.rename(out)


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


def inspect(out, name, commit, arch, version, work, *, exact_checkout=False):
    # Review has already hashed all members while taking its private copy.
    if not exact_checkout:
        require((out / "SHA256SUMS").read_text(encoding="ascii") == manifest(out, name),
                "Mismatched SHA-256 manifest")
    info_bytes = (out / INFO).read_bytes()
    require(len(info_bytes) <= MAX_METADATA, "Oversized build metadata")
    info = checked_json(info_bytes)
    expected_info = {
        "commit": commit, "arch": arch, "profile": "debug", "version": version,
        "source": SOURCE, "distribution_signed": False,
    }
    require(isinstance(info, dict) and all(info.get(key) == value for key, value in expected_info.items())
            and info["distribution_signed"] is False, "Unexpected build metadata")
    expected = set(EXECUTABLES) | {PLIST, INFO} | set(NOTICES)
    seen = set()
    small_entries = {}
    with gzip.open(out / name, "rb") as raw:
        bounded = BoundedDecompression(raw, 2 * MAX_ARTIFACT + 16 * MAX_METADATA)
        with tarfile.open(fileobj=bounded, mode="r|") as archive:
            for item in archive:
                require(item.name in expected and item.name not in seen, "Unexpected bundle layout")
                seen.add(item.name)
                require(item.isfile() and item.mode == (0o755 if item.name in EXECUTABLES else 0o644),
                        "Unexpected file mode or type")
                limit = MAX_ARTIFACT if item.name in EXECUTABLES else MAX_METADATA
                require(0 < item.size <= limit, "Unexpected bundle member size")
                with archive.extractfile(item) as source:
                    if exact_checkout:
                        # The offline review never extracts an app or CLI.
                        if item.name in EXECUTABLES:
                            assert_macho_header(source.read(32), arch, item.name)
                        else:
                            small_entries[item.name] = source.read()
                    else:
                        path = work / item.name
                        path.parent.mkdir(parents=True, exist_ok=True)
                        with path.open("xb") as dest:
                            shutil.copyfileobj(source, dest)
                        path.chmod(item.mode)
        bounded.finish()
    require(seen == expected, "Unexpected bundle layout")

    def contents(entry):
        return small_entries[entry] if exact_checkout else (work / entry).read_bytes()

    require(plistlib.loads(contents(PLIST)) == plist(version), "Unexpected Info.plist")
    require(contents(INFO) == info_bytes, "Bundle metadata differs from checked metadata")
    if not exact_checkout:
        for binary in EXECUTABLES:
            assert_macho(work / binary, arch)
    for notice, original in NOTICES.items():
        require(contents(notice) == git("show", f"{commit}:{original}"), f"Wrong notice: {notice}")
    inspect_source(out / SOURCE, commit, exact_checkout=exact_checkout)
    print(f"Verified the {arch} portable debug bundle, metadata, notices and corresponding source.")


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


def review(out, name, commit, arch, version, work, pin):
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
        entries = (name, SOURCE, INFO)
        lines = inventory.decode("ascii").splitlines(keepends=True)
        require(len(lines) == len(entries), "Unexpected inventory")
        for line, entry in zip(lines, entries):
            match = re.fullmatch(r"([a-f0-9]{64})  " + re.escape(entry) + r"\n", line)
            require(match, "Unexpected inventory name, order or format")
            with open_regular_at(directory, entry) as source, (snapshot / entry).open("xb") as dest:
                limit = MAX_METADATA if entry == INFO else MAX_ARTIFACT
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
    inspect(snapshot, name, commit, arch, version, work / "verified", exact_checkout=True)
    print("Pinned offline review passed. No application or installer ran; native signing is not verified.")


def verify_native(work, arch, version):
    require(sys.platform == "darwin" and platform.machine() == arch, "Executable smoke checks require native matching macOS")
    run("plutil", "-lint", work / PLIST)
    for binary in EXECUTABLES:
        measured = run("lipo", "-archs", work / binary, capture_output=True, text=True).stdout.strip()
        require(measured == arch, f"Unexpected native executable architecture: {measured}")
    fixture = work / "synthetic fixture"
    fixture.mkdir()
    sample = fixture / "report.txt"
    sample.write_bytes(b"fixture")
    args = dict(cwd=fixture, timeout=15, capture_output=True, text=True, env={**os.environ, "HOME": str(work)})
    reported = run(work / CLI, "--version", **args).stdout.strip()
    require(reported == f"pira {version}", f"Unexpected CLI version: {reported}")
    scan = json.loads(run(work / CLI, "scan", fixture, **args).stdout)
    require(
        scan["logical_bytes"] == 7 and scan["error_count"] == 0 and not scan["truncated"]
        and not scan["cancelled"] and len(scan["files"]) == 1
        and scan["files"][0]["category"] == "document" and sample.read_bytes() == b"fixture",
        "Extracted CLI failed the read-only fixture scan",
    )
    # Exercise the actual bundled binary's OS loader and Rust argument path.
    # A known incomplete invocation exits before GPUI or any file access.
    desktop = subprocess.run([work / DESKTOP, "--organize"], **args)
    require(
        desktop.returncode == 2 and "Usage: pira-desktop --organize FOLDER FILE..." in desktop.stderr,
        f"Unexpected desktop probe (exit {desktop.returncode}): {desktop.stderr}",
    )
    print("Extracted CLI and desktop argument handling passed. A GUI window was not opened.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("pack", "inspect", "verify", "review"))
    parser.add_argument("directory", type=Path)
    parser.add_argument("commit")
    parser.add_argument("arch", choices=ARCHES)
    parser.add_argument("--binaries", type=Path, default=ROOT / "target/debug")
    parser.add_argument("--inventory-sha256", help="Independently approved SHA-256 of SHA256SUMS (review only)")
    args = parser.parse_args()
    if (args.mode == "review") != (args.inventory_sha256 is not None):
        parser.error("--inventory-sha256 is required in review mode and unavailable in other modes")
    require(bool(re.fullmatch(r"[a-f0-9]{40}", args.commit)), "Expected a full commit SHA")
    require(git("rev-parse", "HEAD").decode().strip() == args.commit, "Wrong checkout for the requested commit")
    version = re.search(rb'^version = "([0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+)"$', git("show", f"{args.commit}:Cargo.toml"), re.M)
    require(version is not None, "Only alpha versions are eligible for this rehearsal")
    version = version[1].decode()
    name = f"Pira-macOS-{args.arch}-debug.tar.gz"
    if args.mode == "pack":
        pack(args.directory.resolve(), name, args.commit, args.arch, version, args.binaries.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="pira-mac-test-") as tmp:
            work = Path(tmp)
            if args.mode == "review":
                review(args.directory, name, args.commit, args.arch, version, work, args.inventory_sha256)
            else:
                inspect(args.directory, name, args.commit, args.arch, version, work)
                if args.mode == "verify":
                    verify_native(work, args.arch, version)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, EOFError, tarfile.TarError, subprocess.SubprocessError) as error:
        raise SystemExit(f"macOS artifact check failed: {error}") from None
