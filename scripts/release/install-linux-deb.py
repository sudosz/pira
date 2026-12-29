#!/usr/bin/env python3
"""Review or install an exact, immutable signed Pira Debian release (amd64)."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import urllib.parse
import urllib.request

from linux_deb import COMMIT, VERSION, open_regular, read_small, require, run

PIN = "b2d5194909e30a5709bf0a77793c111049d7775ca3b173cb1fc5c80601812705"
REPO = "sudosz/pira"
HOSTS = {"github.com", "api.github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"}
SPEC = importlib.util.spec_from_file_location("pira_verify", Path(__file__).with_name("verify-linux-deb.py"))
VERIFY = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(VERIFY)


class HTTPSOnly(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        check_url(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def check_url(url):
    p = urllib.parse.urlsplit(url)
    require(p.scheme == "https" and p.hostname in HOSTS and p.port in (None, 443)
            and p.username is None and p.password is None, "unexpected download URL")


def fetch(url, dest, limit):
    check_url(url)
    req = urllib.request.Request(url, headers={"User-Agent": "Pira-signed-install/1", "Accept": "application/vnd.github+json" if urllib.parse.urlsplit(url).hostname == "api.github.com" else "application/octet-stream"})
    opener = urllib.request.build_opener(HTTPSOnly())
    size = 0
    with opener.open(req, timeout=25) as response, dest.open("xb") as dst:
        check_url(response.geturl())
        while chunk := response.read(min(1024 * 1024, limit + 1)):
            size += len(chunk)
            require(size <= limit, "download exceeded expected size")
            dst.write(chunk)
    require(size > 0, "empty download")


def copy_local(src, dest, limit):
    size = 0
    with open_regular(src) as f, dest.open("xb") as dst:
        while chunk := f.read(min(1024 * 1024, limit + 1)):
            size += len(chunk)
            require(size <= limit, "local file exceeded expected size")
            dst.write(chunk)
    require(size > 0, "empty local file")


def release_metadata(raw, version, commit):
    m = json.loads(raw, object_pairs_hook=VERIFY.unique_keys)
    require(isinstance(m, dict) and m.get("tag_name") == f"v{version}" and m.get("draft") is False
            and m.get("immutable") is True and m.get("target_commitish") == commit
            and m.get("prerelease") is ("-alpha." in version), "release is not the selected immutable version/commit")
    assets = m.get("assets")
    require(isinstance(assets, list), "release assets missing")
    result = {}
    for a in assets:
        require(isinstance(a, dict) and isinstance(a.get("name"), str) and a["name"] not in result,
                "duplicate or malformed release asset")
        result[a["name"]] = a
    return result


def review(work, args):
    version, commit = args.version, args.commit
    asset = f"pira-{version}-linux-amd64.deb"
    prefix = f"https://github.com/{REPO}/releases/download/v{version}/"
    assets = None
    if args.bundle is None:
        metadata = work / "release.json"
        fetch(f"https://api.github.com/repos/{REPO}/releases/tags/v{version}", metadata, 256 * 1024)
        assets = release_metadata(metadata.read_text(), version, commit)

    def obtain(name, limit):
        target = work / name
        if args.bundle is not None:
            copy_local(args.bundle / name, target, limit)
        else:
            entry = assets.get(name, {})
            require(entry.get("browser_download_url") == prefix + name and entry.get("state") == "uploaded",
                    f"release asset missing: {name}")
            fetch(prefix + name, target, limit)
        return target

    manifest = obtain("manifest.json", 8192)
    signature = obtain("manifest.sig", 64)
    key = obtain("pira-release-ed25519.der", 44)
    raw = read_small(manifest, 8192)
    checkdir = work / "signature-review"
    checkdir.mkdir()
    VERIFY.verify_signature(checkdir, raw, read_small(signature, 64), read_small(key, 44), PIN)
    size, digest = VERIFY.check_manifest(raw, SimpleNamespace(version=version, commit=commit, artifact=Path(asset)))
    if assets is not None:
        require(assets.get(asset, {}).get("digest") == f"sha256:{digest}" and assets[asset].get("size") == size,
                "GitHub package digest/size differs from signed manifest")
    package = obtain(asset, size)
    VERIFY.check_package(checkdir, package, digest, version, expected_size=size)
    # Return the private, verified snapshot rather than reopening the input.
    # The verifier names it candidate.deb; APT only needs a .deb suffix.
    verified = checkdir / "candidate.deb"
    with verified.open("rb") as checked:
        require(hashlib.file_digest(checked, "sha256").hexdigest() == digest, "verified snapshot altered")
    print(f"Verified Pira {version} ({commit}) SHA-256 {digest}.", flush=True)
    return verified


def installed_version():
    result = subprocess.run(["dpkg-query", "-W", "-f=${db:Status-Status}\\t${Version}", "pira"],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, check=False)
    if result.returncode == 1:
        return None
    require(result.returncode == 0, "unable to query installed package")
    status, sep, version = result.stdout.partition("\t")
    require(sep and status in {"installed", "config-files", "not-installed"}, "Pira package is in an incomplete state; repair it with APT first")
    return version if status == "installed" else None


def install(work, verified, version):
    require(os.geteuid() == 0, "Apply requires an explicit administrator invocation; review works without root")
    target = version.replace("-alpha.", "~alpha.")
    current = installed_version()
    if current == target:
        print(f"Pira {version} is already installed; no changes.")
        return
    if current is not None:
        comparison = subprocess.run(["dpkg", "--compare-versions", current, "lt", target], check=False)
        require(comparison.returncode == 0, "Refusing downgrade or uncertain version ordering")
    # Root-owned scratch, accessible to APT's unprivileged download user, not writable by it.
    require(work.stat().st_uid == 0 and verified.parent.stat().st_uid == 0 and verified.stat().st_uid == 0,
            "installation snapshot is not owned by the administrator")
    work.chmod(0o711)
    verified.parent.chmod(0o711)
    verified.chmod(0o644)
    # No automatic removal, downgrade, forced install or noninteractive confirmation.
    subprocess.run(["apt-get", "--no-remove", "install", str(verified)], check=True)
    require(installed_version() == target, "APT did not install the selected Pira version")
    print(f"Pira {version} installed; user settings and data were not changed by this helper.")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--version", required=True)
    p.add_argument("--commit", required=True)
    p.add_argument("--allow-alpha", action="store_true")
    p.add_argument("--apply", action="store_true", help="explicitly install/update the verified package using APT")
    p.add_argument("--bundle", type=Path, help="review a local signed release bundle instead of downloading it")
    args = p.parse_args()
    try:
        require(VERSION.fullmatch(args.version) and COMMIT.fullmatch(args.commit), "select an exact numeric version and commit")
        require("-alpha." not in args.version or args.allow_alpha, "alpha releases require --allow-alpha")
        require(platform.system() == "Linux" and run(["dpkg", "--print-architecture"], "Debian package tools required").strip() == b"amd64", "only Debian-family Linux amd64 is supported")
        require(not args.apply or os.geteuid() == 0, "Apply requires an explicit administrator invocation")
        # The package used by APT stays in root-owned /tmp; ignore a caller-controlled TMPDIR.
        with TemporaryDirectory(prefix="pira-signed-install-", dir="/tmp" if args.apply else None) as folder:
            work = Path(folder)
            verified = review(work, args)
            if args.apply:
                install(work, verified, args.version)
            else:
                print("Review only; nothing installed. Use --apply with an administrator invocation to install or update.")
    except (OSError, ValueError, subprocess.SubprocessError, json.JSONDecodeError) as err:
        print(f"Pira install refused: {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
