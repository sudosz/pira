#!/usr/bin/env python3
"""Exercise the actual unsigned Linux install preflight without running APT."""
import hashlib
from pathlib import Path
import subprocess
import tempfile
import tomllib

from importlib.util import module_from_spec, spec_from_file_location

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / "scripts/ci"
REVIEW = SCRIPTS / "verify-linux-install.sh"
SPEC = spec_from_file_location("payload_fixture", SCRIPTS / "test-verify-linux-payload.py")
assert SPEC is not None and SPEC.loader is not None
PAYLOAD_FIXTURE = module_from_spec(SPEC)
SPEC.loader.exec_module(PAYLOAD_FIXTURE)
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
DEB_VERSION = VERSION.replace("-alpha.", "~alpha.")
ARCH = subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()
PREFIX = f"pira-{VERSION}-linux-{ARCH}"
COMMIT = "a" * 40


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def prepare_bundle(work, issue=None):
    stage, bundle = work / "stage", work / "bundle"
    stage.mkdir(mode=0o755)
    bundle.mkdir()
    module = PAYLOAD_FIXTURE.PAYLOAD
    for folder in module.DIRECTORIES - {""}:
        (stage / folder).mkdir(parents=True, exist_ok=True)
        (stage / folder).chmod(0o755)
    for name in module.FILES:
        source = module.COPIED_SOURCES.get(name)
        data = (ROOT / source).read_bytes() if source else name.encode()
        if issue == "payload" and name == "usr/bin/pira":
            data = b"not the portable counterpart"
        path = stage / name
        path.write_bytes(data)
        path.chmod(0o644 if source else 0o755)
    control = stage / "DEBIAN"
    control.mkdir(mode=0o755)
    fields = control / "control"
    fields.write_text(
        f"Package: pira\nVersion: {'0.0.0' if issue == 'version' else DEB_VERSION}\n"
        f"Architecture: {ARCH}\nMaintainer: Pira tests\nDescription: Synthetic package\n"
    )
    fields.chmod(0o644)
    if issue == "hook":
        hook = control / "postinst"
        hook.write_text("#!/bin/sh\nexit 99\n")
        hook.chmod(0o755)

    deb = bundle / f"{PREFIX}.deb"
    portable = bundle / f"{PREFIX}.tar.gz"
    info = bundle / "BUILD-INFO.txt"
    source = bundle / "Pira-Source.tar.zst"
    subprocess.run(["dpkg-deb", "--root-owner-group", "--build", str(stage), str(deb)],
                   check=True, capture_output=True, timeout=15)
    portable.write_bytes(PAYLOAD_FIXTURE.fixture(PREFIX).read())
    info.write_text(
        f"commit={COMMIT}\narchitecture={ARCH}\nprofile=release\nrust=rustc fixture\n"
        f"cargo_lock_sha256={digest(ROOT / 'Cargo.lock')}\n"
    )
    source.write_text("synthetic source archive placeholder (inventory checked only)\n")
    (bundle / "SHA256SUMS").write_text("".join(
        f"{digest(path)}  {path.name}\n" for path in (deb, portable, info, source)
    ))
    if issue == "hash":
        portable.write_bytes(b"modified after writing its digest")
    if issue == "link":
        outside = work / deb.name
        deb.rename(outside)
        deb.symlink_to(outside)
    return bundle


def expect(issue=None, error=None):
    with tempfile.TemporaryDirectory(prefix="pira-install-preflight-test-") as directory:
        bundle = prepare_bundle(Path(directory), issue)
        result = subprocess.run(
            ["bash", str(REVIEW), "review", str(bundle), COMMIT],
            capture_output=True, text=True, timeout=20,
        )
        if error is None:
            assert result.returncode == 0 and "without installing" in result.stdout, result
        else:
            assert result.returncode != 0 and error in result.stderr, result


if __name__ == "__main__":
    expect()
    expect("hook", "including hooks")
    expect("payload", "Debian and portable files differ")
    expect("version", "workspace version")
    expect("hash", "checksum manifest")
    expect("link", "nonempty regular file")
    print("Unsigned install preflight: one accepted bundle and five refusals; no package installed.")
