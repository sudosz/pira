#!/usr/bin/env python3
"""Rehearse a thin debug macOS app bundle without distribution signing."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import plistlib
import re
import shutil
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


def require(check, error):
    if not check:
        raise ValueError(error)


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def git(*args):
    return run("git", "-C", ROOT, *args, capture_output=True).stdout


def assert_macho(path, arch):
    with path.open("rb") as f:
        header = f.read(32)
    require(len(header) == 32, f"Missing Mach-O header: {path}")
    magic, cpu, _, kind, _, _, _, _ = struct.unpack("<8I", header)
    require(
        magic == 0xFEEDFACF and cpu == ARCHES[arch] and kind == 2,
        f"Expected a thin {arch} Mach-O executable: {path}",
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
            run("git", "-C", ROOT, "archive", "--format=tar", "--prefix=pira-source/", commit, stdout=tracked)
            tracked.seek(0)
            run("tar", "-xf", "-", "-C", work, stdin=tracked)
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


def inspect_source(path, commit):
    exact = {"pira-source/LICENSE": "LICENSE", "pira-source/Cargo.lock": "Cargo.lock"}
    config = "pira-source/.cargo/config.toml"
    seen = set()
    vendored = False
    with tarfile.open(path, "r|gz") as archive:
        for member in archive:
            parts = PurePosixPath(member.name).parts
            require(bool(parts) and parts[0] == "pira-source" and ".." not in parts, "Invalid source path")
            require(member.isfile() or member.isdir(), "Source archive contains a non-file entry")
            if member.name in exact or member.name == config:
                require(member.name not in seen and member.isfile(), f"Unexpected source entry: {member.name}")
                seen.add(member.name)
                with archive.extractfile(member) as raw:
                    contents = raw.read()
                if member.name == config:
                    require(b'directory = "vendor"' in contents, "Missing offline Cargo vendor configuration")
                else:
                    require(contents == git("show", f"{commit}:{exact[member.name]}"), "Wrong corresponding source")
            vendored |= bool(re.fullmatch(r"pira-source/vendor/[^/]+/Cargo\.toml", member.name) and member.isfile())
    require(vendored and seen == set(exact) | {config}, "Missing Cargo source or lock/license entries")


def inspect(out, name, commit, arch, version, work):
    require((out / "SHA256SUMS").read_text(encoding="ascii") == manifest(out, name), "Mismatched SHA-256 manifest")
    info = json.loads((out / INFO).read_bytes())
    expected_info = {
        "commit": commit, "arch": arch, "profile": "debug", "version": version,
        "source": SOURCE, "distribution_signed": False,
    }
    require(all(info.get(key) == value for key, value in expected_info.items()), "Unexpected build metadata")
    expected = set(EXECUTABLES) | {PLIST, INFO} | set(NOTICES)
    with tarfile.open(out / name, "r:gz") as archive:
        members = archive.getmembers()
        require(set(item.name for item in members) == expected and len(members) == len(expected), "Unexpected bundle layout")
        for item in members:
            require(item.isfile() and item.mode == (0o755 if item.name in EXECUTABLES else 0o644), "Unexpected file mode or type")
            path = work / item.name
            path.parent.mkdir(parents=True, exist_ok=True)
            with archive.extractfile(item) as source, path.open("xb") as dest:
                shutil.copyfileobj(source, dest)
            path.chmod(item.mode)
    require(plistlib.loads((work / PLIST).read_bytes()) == plist(version), "Unexpected Info.plist")
    require((work / INFO).read_bytes() == (out / INFO).read_bytes(), "Bundle metadata differs from checked metadata")
    for binary in EXECUTABLES:
        assert_macho(work / binary, arch)
    for notice, original in NOTICES.items():
        require((work / notice).read_bytes() == git("show", f"{commit}:{original}"), f"Wrong notice: {notice}")
    inspect_source(out / SOURCE, commit)
    print(f"Verified the {arch} portable debug bundle, metadata, notices and exact corresponding source.")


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
    parser.add_argument("mode", choices=("pack", "inspect", "verify"))
    parser.add_argument("directory", type=Path)
    parser.add_argument("commit")
    parser.add_argument("arch", choices=ARCHES)
    parser.add_argument("--binaries", type=Path, default=ROOT / "target/debug")
    args = parser.parse_args()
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
            inspect(args.directory, name, args.commit, args.arch, version, work)
            if args.mode == "verify":
                verify_native(work, args.arch, version)


if __name__ == "__main__":
    main()
