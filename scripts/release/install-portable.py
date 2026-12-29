#!/usr/bin/env python3
"""Verify an immutable signed Pira portable release; optionally stage per-user files."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
import zipfile

SPEC = importlib.util.spec_from_file_location("pira_debian_helper", Path(__file__).with_name("install-linux-deb.py"))
COMMON = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(COMMON)
require = COMMON.require
PIN = COMMON.PIN
MAX_FILE = 256 * 1024 * 1024
MAX_TOTAL = 510 * 1024 * 1024
TARGETS = {"windows-x64": "Pira-Windows-x64-release.zip", "macos-arm64": "Pira-macOS-arm64-release.tar.gz", "macos-x86_64": "Pira-macOS-x86_64-release.tar.gz"}
NOTICES = {"README.md", "CHANGELOG.md", "LICENSE", "LICENSE-APACHE", "MIT-legacy.txt", "licensing.md", "Inter-OFL.txt", "JetBrainsMono-OFL.txt", "Vazirmatn-OFL.txt"}
WIN_EXE = {"pira.exe", "pira-desktop.exe"}
MAC_EXE = {"pira", "Pira.app/Contents/MacOS/pira-desktop"}


def native_target():
    machine = platform.machine().lower()
    if platform.system() == "Windows" and machine in {"amd64", "x86_64"}:
        return "windows-x64"
    if platform.system() == "Darwin" and machine in {"arm64", "x86_64"}:
        return "macos-" + machine
    return None


def ordinary(path):
    info = path.lstat()
    return stat.S_ISREG(info.st_mode) and not getattr(info, "st_file_attributes", 0) & 0x400


def local_copy(src, dest, limit):
    require(ordinary(src), "local bundle member is not a regular file")
    size = 0
    with src.open("rb") as f, dest.open("xb") as out:
        while chunk := f.read(1024 * 1024):
            size += len(chunk)
            require(size <= limit, "local bundle member exceeds limit")
            out.write(chunk)
    require(size > 0, "local bundle member is empty")


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def signed_artifact(raw, args):
    value = json.loads(raw, object_pairs_hook=COMMON.VERIFY.unique_keys)
    require(isinstance(value, dict) and value.get("schema") == "pira-release-inventory-v1" and value.get("commit") == args.commit
            and value.get("version") == args.version and value.get("public_key_der_sha256") == PIN
            and value.get("ci_run_conclusion") == "success", "signed release identity or qualification differs")
    targets = value.get("targets")
    require(isinstance(targets, list), "signed target inventory missing")
    matches = [x for x in targets if isinstance(x, dict) and x.get("target") == args.target]
    require(len(matches) == 1 and isinstance(matches[0].get("files"), list), "signed target missing or ambiguous")
    expected = TARGETS[args.target]
    files = [x for x in matches[0]["files"] if isinstance(x, dict) and x.get("release_asset") == expected]
    require(len(files) == 1, "signed portable asset missing or ambiguous")
    f = files[0]
    require(f.get("original_bundle_name") == expected and COMMON.VERIFY.SHA256.fullmatch(str(f.get("sha256", "")))
            and type(f.get("size_bytes")) is int and 0 < f["size_bytes"] <= MAX_FILE, "invalid signed asset identity")
    return f["sha256"], f["size_bytes"]


def download(work, args, signature_verifier=None):
    prefix = f"https://github.com/{COMMON.REPO}/releases/download/v{args.version}/"
    assets = None
    if args.bundle is None:
        metadata = work / "release.json"
        COMMON.fetch(f"https://api.github.com/repos/{COMMON.REPO}/releases/tags/v{args.version}", metadata, 256 * 1024)
        assets = COMMON.release_metadata(metadata.read_text(), args.version, args.commit)

    def obtain(name, limit):
        dest = work / name
        if args.bundle is not None:
            local_copy(args.bundle / name, dest, limit)
        else:
            a = assets.get(name, {})
            require(a.get("browser_download_url") == prefix + name and a.get("state") == "uploaded", f"missing release asset {name}")
            COMMON.fetch(prefix + name, dest, limit)
        return dest

    manifest = obtain("release-manifest.json", 65536)
    signature = obtain("release-manifest.sig", 64)
    key = obtain("pira-release-ed25519.der", 44)
    require(digest(key) == PIN and key.stat().st_size == 44 and signature.stat().st_size == 64, "release key or signature differs")
    if signature_verifier is None:
        subprocess.run(["openssl", "pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-rawin", "-inkey", str(key),
                        "-in", str(manifest), "-sigfile", str(signature)], check=True, stdin=subprocess.DEVNULL, timeout=30)
    else:
        signature_verifier(key, manifest, signature)
    h, size = signed_artifact(manifest.read_bytes(), args)
    name = TARGETS[args.target]
    if assets is not None:
        require(assets.get(name, {}).get("digest") == "sha256:" + h and assets[name].get("size") == size, "GitHub digest differs from signed manifest")
    artifact = obtain(name, size)
    require(artifact.stat().st_size == size and digest(artifact) == h, "portable asset differs from signed manifest")
    return artifact, h


def check_executable(path, target):
    with path.open("rb") as f:
        if target == "windows-x64":
            require(f.read(2) == b"MZ", "expected native PE executable")
            f.seek(60); offset = struct.unpack("<I", f.read(4))[0]
            require(64 <= offset <= 1024 * 1024, "invalid PE offset")
            f.seek(offset); require(f.read(6) == b"PE\0\0\x64\x86", "wrong PE machine")
        else:
            header = f.read(8)
            require(len(header) == 8 and header[:4] == b"\xcf\xfa\xed\xfe" and struct.unpack("<I", header[4:])[0] == (0x0100000C if target.endswith("arm64") else 0x01000007), "wrong Mach-O architecture")


def write_member(source, stage, name, size, executable):
    require(0 < size <= (MAX_FILE if executable else 65536), "archive member size outside limit")
    out = stage / name
    out.parent.mkdir(parents=True, exist_ok=True)
    copied = 0
    with out.open("xb") as dest:
        while chunk := source.read(1024 * 1024):
            copied += len(chunk)
            require(copied <= size, "archive member exceeds declared size")
            dest.write(chunk)
    require(copied == size, "truncated archive member")
    if executable:
        out.chmod(0o755)
    else:
        out.chmod(0o644)


def extract(artifact, stage, args):
    windows = args.target == "windows-x64"
    executables = WIN_EXE if windows else MAC_EXE
    expected = executables | {"BUILD-INFO.json"} | (NOTICES if windows else {"notices/" + n for n in NOTICES} | {"Pira.app/Contents/Info.plist"})
    seen, total = set(), 0
    if windows:
        with zipfile.ZipFile(artifact) as z:
            infos = z.infolist()
            require(len(infos) == len(expected), "unexpected ZIP inventory")
            for info in infos:
                name = info.filename; mode = info.external_attr >> 16
                require(name in expected and name not in seen and not info.is_dir() and stat.S_IFMT(mode) in (0, stat.S_IFREG)
                        and not info.external_attr & (0x10 | 0x400) and not info.flag_bits & 1, "unsafe ZIP entry")
                total += info.file_size; require(total <= MAX_TOTAL, "ZIP expansion too large")
                with z.open(info) as src:
                    write_member(src, stage, name, info.file_size, name in executables)
                seen.add(name)
    else:
        with tarfile.open(artifact, "r|gz") as t:
            for info in t:
                name = info.name
                require(name in expected and name not in seen and info.isfile(), "unsafe tar entry")
                total += info.size; require(total <= MAX_TOTAL, "tar expansion too large")
                with t.extractfile(info) as src:
                    write_member(src, stage, name, info.size, name in executables)
                seen.add(name)
    require(seen == expected, "incomplete portable inventory")
    info = json.loads((stage / "BUILD-INFO.json").read_text(encoding="utf-8-sig"), object_pairs_hook=COMMON.VERIFY.unique_keys)
    require(info.get("commit") == args.commit and info.get("profile") == "release", "portable metadata differs")
    require(info.get("architecture") == "x64" if windows else info.get("arch") == args.target.removeprefix("macos-") and info.get("version") == args.version, "portable target/version differs")
    for name in executables:
        check_executable(stage / name, args.target)


def tree_hashes(root):
    result = {}
    for path in root.rglob("*"):
        info = path.lstat()
        require(not path.is_symlink() and not getattr(info, "st_file_attributes", 0) & 0x400, "existing install contains a link")
        if not path.is_dir():
            require(ordinary(path), "existing install contains a non-file")
            result[path.relative_to(root).as_posix()] = digest(path)
    return result


def native_trust(stage, target):
    # Never use a direct bootstrap to bypass native publisher trust. The
    # current unsigned alpha archives can be reviewed, not applied here.
    if target.startswith("macos-"):
        subprocess.run(["/usr/sbin/spctl", "--assess", "--type", "execute", str(stage / "Pira.app")],
                       check=True, stdin=subprocess.DEVNULL, timeout=30)
    else:
        system = Path(os.environ.get("SystemRoot", "C:/Windows"))
        launcher = system / "System32" / "WindowsPowerShell" / "v1.0" / "powershell.exe"
        require(launcher.is_file(), "native Windows publisher trust checker unavailable")
        for filename in sorted(WIN_EXE):
            env = {**os.environ, "PIRA_TRUST_FILE": str(stage / filename)}
            subprocess.run([str(launcher), "-NoProfile", "-NonInteractive", "-Command",
                            "if ((Get-AuthenticodeSignature -LiteralPath $env:PIRA_TRUST_FILE).Status -ne 'Valid') { exit 1 }"],
                           env=env, check=True, stdin=subprocess.DEVNULL, timeout=30)


def apply(stage, args):
    require(native_target() == args.target, "apply requires the matching native platform")
    native_trust(stage, args.target)
    if args.target == "windows-x64":
        local = os.environ.get("LOCALAPPDATA")
        require(local and Path(local).is_absolute(), "LOCALAPPDATA unavailable")
        root = Path(local) / "Programs" / "Pira Alpha"
    else:
        root = Path.home() / "Applications" / "Pira Alpha"
    root.mkdir(parents=True, exist_ok=True)
    require(root.is_dir() and not root.is_symlink() and not getattr(root.lstat(), "st_file_attributes", 0) & 0x400, "invalid install root")
    dest = root / args.version
    if dest.exists() or dest.is_symlink():
        require(dest.is_dir() and not dest.is_symlink() and not getattr(dest.lstat(), "st_file_attributes", 0) & 0x400, "existing install path is not an ordinary directory")
        require(tree_hashes(dest) == tree_hashes(stage), "existing version differs; refusing to overwrite")
        print(f"Already installed: {dest}")
        return
    # Same-volume private staging; publish directory only after all bytes match.
    with TemporaryDirectory(prefix=".pira-install-", dir=root) as temp:
        candidate = Path(temp) / "candidate"
        shutil.copytree(stage, candidate)
        require(tree_hashes(candidate) == tree_hashes(stage), "install copy verification failed")
        candidate.rename(dest)
    print(f"Installed portable files: {dest}. Older versions and user settings were not removed.")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--version", required=True); p.add_argument("--commit", required=True)
    p.add_argument("--target", choices=TARGETS, default=native_target())
    p.add_argument("--allow-alpha", action="store_true"); p.add_argument("--apply", action="store_true")
    p.add_argument("--bundle", type=Path)
    args = p.parse_args()
    try:
        require(COMMON.VERSION.fullmatch(args.version) and COMMON.COMMIT.fullmatch(args.commit), "select exact version and commit")
        require("-alpha." not in args.version or args.allow_alpha, "alpha releases require --allow-alpha")
        require(args.target in TARGETS, "choose the portable target for review")
        require(not args.apply or native_target() == args.target, "apply requires the matching native platform")
        with TemporaryDirectory(prefix="pira-portable-review-") as temp:
            work = Path(temp); artifact, h = download(work, args); stage = work / "stage"; stage.mkdir()
            extract(artifact, stage, args)
            print(f"Verified signed portable {args.target}, {args.version}, SHA-256 {h}.")
            if args.apply:
                apply(stage, args)
            else:
                print("Review only; nothing installed or executed.")
    except (OSError, ValueError, subprocess.SubprocessError, tarfile.TarError, zipfile.BadZipFile, struct.error) as err:
        print(f"Portable install refused: {err}", file=sys.stderr); return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
