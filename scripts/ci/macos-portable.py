#!/usr/bin/env python3
"""Rehearse a thin macOS app bundle without distribution signing."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile

from portable_review import (
    BoundedDecompression, checked_json, inspect_source, MAX_ARTIFACT, MAX_METADATA,
    snapshot_pinned,
)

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
        "apps/desktop/fonts/JetBrainsMono-OFL.txt",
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
        "CFBundleVersion": "1",  # Exact build identity is in BUILD-INFO.json.
    }


def sha256(path):
    checksum = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024 * 1024), b""):
            checksum.update(block)
    return checksum.hexdigest()


def manifest(out, name):
    return "".join(f"{sha256(out / filename)}  {filename}\n" for filename in (name, SOURCE, INFO))


def pack(out, name, commit, arch, version, binary_dir, profile="debug"):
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
            "commit": commit, "arch": arch, "profile": profile, "version": version,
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


def inspect(out, name, commit, arch, version, work, *, exact_checkout=False, profile="debug"):
    # Review has already hashed all members while taking its private copy.
    if not exact_checkout:
        require((out / "SHA256SUMS").read_text(encoding="ascii") == manifest(out, name),
                "Mismatched SHA-256 manifest")
    info_bytes = (out / INFO).read_bytes()
    require(len(info_bytes) <= MAX_METADATA, "Oversized build metadata")
    info = checked_json(info_bytes)
    expected_info = {
        "commit": commit, "arch": arch, "profile": profile, "version": version,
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
    print(f"Verified the {arch} portable {profile} bundle, metadata, notices and corresponding source.")


def review(out, name, commit, arch, version, work, pin, profile="debug"):
    snapshot = snapshot_pinned(out, (name, SOURCE, INFO), INFO, work, pin)
    inspect(snapshot, name, commit, arch, version, work / "verified", exact_checkout=True, profile=profile)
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
    print("Extracted CLI and desktop argument handling passed.")


def verify_gui(work):
    # Only hosted release-candidate CI; never launch a window during offline review.
    require(os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted",
            "The native GUI probe requires a disposable hosted runner")
    fixture = work / "synthetic GUI profile"
    fixture.mkdir(mode=0o700)
    env = {**os.environ, "HOME": str(fixture), "TMPDIR": str(fixture)}
    # CoreGraphics exposes window geometry and owner PID; no screen recording,
    # keyboard injection, accessibility permission or other application's data.
    with tempfile.TemporaryFile() as logs:
        app = subprocess.Popen([work / DESKTOP, "--transfer"], cwd=fixture,
                               env=env, stdout=logs, stderr=logs)
        try:
            run("swift", ROOT / "scripts/ci/smoke-macos-window.swift", str(app.pid), timeout=55)
            require(app.poll() is None, "Desktop exited during its native window probe")
        finally:
            if app.poll() is None:
                app.terminate()
                try:
                    app.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    app.kill()
                    app.wait(timeout=5)
    print("macOS native GUI: PASS (exact packaged Transfer window mapped; no interaction or file operation).")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("pack", "inspect", "verify", "review"))
    parser.add_argument("directory", type=Path)
    parser.add_argument("commit")
    parser.add_argument("arch", choices=ARCHES)
    parser.add_argument("--profile", choices=("debug", "release"), default="debug")
    parser.add_argument("--binaries", type=Path)
    parser.add_argument("--inventory-sha256", help="Independently approved SHA-256 of SHA256SUMS (review only)")
    args = parser.parse_args()
    if (args.mode == "review") != (args.inventory_sha256 is not None):
        parser.error("--inventory-sha256 is required in review mode and unavailable in other modes")
    require(bool(re.fullmatch(r"[a-f0-9]{40}", args.commit)), "Expected a full commit SHA")
    require(git("rev-parse", "HEAD").decode().strip() == args.commit, "Wrong checkout for the requested commit")
    version = re.search(rb'^version = "([0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+)"$', git("show", f"{args.commit}:Cargo.toml"), re.M)
    require(version is not None, "Only alpha versions are eligible for this rehearsal")
    version = version[1].decode()
    name = f"Pira-macOS-{args.arch}-{args.profile}.tar.gz"
    if args.mode == "pack":
        pack(args.directory.resolve(), name, args.commit, args.arch, version, (args.binaries or ROOT / "target" / args.profile).resolve(), args.profile)
    else:
        with tempfile.TemporaryDirectory(prefix="pira-mac-test-") as tmp:
            work = Path(tmp)
            if args.mode == "review":
                review(args.directory, name, args.commit, args.arch, version, work, args.inventory_sha256, args.profile)
            else:
                inspect(args.directory, name, args.commit, args.arch, version, work, profile=args.profile)
                if args.mode == "verify":
                    verify_native(work, args.arch, version)
                    if args.profile == "release":
                        verify_gui(work)
                    else:
                        print("macOS native GUI: NOT TESTED (debug rehearsal).")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, EOFError, tarfile.TarError, subprocess.SubprocessError) as error:
        raise SystemExit(f"macOS artifact check failed: {error}") from None
