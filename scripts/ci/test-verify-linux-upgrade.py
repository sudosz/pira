#!/usr/bin/env python3
"""Test the read-only upgrade review with real Debian control archives."""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[2]
VERIFY = ROOT / "scripts/ci/verify-linux-upgrade.sh"
COMMIT = "a" * 40
LOCK = hashlib.sha256((ROOT / "Cargo.lock").read_bytes()).hexdigest()
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
DEB_VERSION = VERSION.replace("-alpha.", "~alpha.")
OLDER = "0.0.0~alpha.0"


def make_deb(stage, output, version, package="pira", arch="amd64"):
    control = stage / "DEBIAN/control"
    control.parent.mkdir(parents=True, exist_ok=True)
    control.write_text(
        f"Package: {package}\nVersion: {version}\nArchitecture: {arch}\n"
        "Maintainer: Pira tests <fixture@example.invalid>\nDescription: Upgrade review fixture.\n"
    )
    subprocess.run(
        ["dpkg-deb", "--root-owner-group", "--build", str(stage), str(output)],
        check=True, capture_output=True, timeout=15,
    )


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def expect(baseline, pin, bundle, error=None, phase="review"):
    result = subprocess.run(
        ["bash", str(VERIFY), phase, str(baseline), pin, str(bundle), COMMIT],
        capture_output=True, text=True, timeout=10, check=False,
        env={**os.environ, "PIRA_TEST_DISPOSABLE": "0"},
    )
    if error is None:
        assert result.returncode == 0 and f"{OLDER} -> {DEB_VERSION}" in result.stdout, result
    else:
        assert result.returncode != 0 and error in result.stderr, result


def main():
    with tempfile.TemporaryDirectory(prefix="pira-upgrade-review-") as workdir:
        work = Path(workdir)
        bundle = work / "candidate"
        bundle.mkdir()
        baseline = work / "baseline.deb"
        current = bundle / f"pira-{VERSION}-linux-amd64.deb"
        portable = bundle / f"pira-{VERSION}-linux-amd64.tar.gz"
        source = bundle / "Pira-Source.tar.zst"
        info = bundle / "BUILD-INFO.txt"
        sums = bundle / "SHA256SUMS"

        def write_sums():
            sums.write_text("".join(
                f"{digest(path)}  {path.name}\n"
                for path in (current, portable, info, source)
            ))

        portable.write_text("synthetic portable")
        source.write_text("synthetic source")
        info.write_text(
            f"commit={COMMIT}\narchitecture=amd64\nprofile=release\n"
            f"rust=rustc fixture\ncargo_lock_sha256={LOCK}\n"
        )
        make_deb(work / "baseline-stage", baseline, OLDER)
        make_deb(work / "candidate-stage", current, DEB_VERSION)
        write_sums()
        expect(baseline, digest(baseline), bundle)
        expect(baseline, digest(baseline), bundle, "disposable Ubuntu", phase="accept")
        expect(baseline, "0" * 64, bundle, "hash differs")
        expect(current, digest(current), bundle, "strictly older")
        make_deb(work / "baseline-stage", baseline, "9999.0.0")
        expect(baseline, digest(baseline), bundle, "strictly older")
        make_deb(work / "baseline-stage", baseline, OLDER, package="other")
        expect(baseline, digest(baseline), bundle, "Both packages must be Pira")
        make_deb(work / "baseline-stage", baseline, OLDER, arch="arm64")
        expect(baseline, digest(baseline), bundle, "Both packages must be Pira")
        make_deb(work / "baseline-stage", baseline, OLDER)
        make_deb(work / "candidate-stage", current, "9999.0.0")
        expect(baseline, digest(baseline), bundle, "checksum manifest")
        write_sums()
        expect(baseline, digest(baseline), bundle, "current workspace version")
    print("Linux upgrade review: one accepted pair, eight rejected cases; no package installed.")


if __name__ == "__main__":
    main()
