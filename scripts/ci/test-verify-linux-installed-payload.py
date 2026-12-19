#!/usr/bin/env python3
"""Run the install/upgrade byte verifier on a disposable real .deb."""

import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile

VERIFY = Path(__file__).with_name("verify-linux-installed-payload.py")
FILES = (
    "usr/bin/pira",
    "usr/bin/pira-desktop",
    "usr/share/applications/io.github.sudosz.pira.desktop",
    "usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg",
)


def main():
    with tempfile.TemporaryDirectory(prefix="pira-installed-payload-test-") as directory:
        work = Path(directory)
        stage, installed = work / "stage", work / "installed"
        package = work / "fixture.deb"
        control = stage / "DEBIAN/control"
        control.parent.mkdir(parents=True)
        # The containing TemporaryDirectory stays private. dpkg nevertheless
        # requires the package's internal DEBIAN directory to be at least 0755,
        # even when the CI consumer runs with its deliberate umask 077.
        control.parent.chmod(0o755)
        control.write_text(
            "Package: pira\nVersion: 0.0.0\nArchitecture: all\n"
            "Maintainer: Pira tests <fixture@example.invalid>\nDescription: Disposable fixture\n"
        )
        for i, name in enumerate(FILES, 1):
            # Cross a comparator chunk boundary while keeping the fixture small.
            data = bytes([i]) * (70 * 1024) + name.encode()
            for root in (stage, installed):
                file = root / name
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_bytes(data)

        def build(output):
            result = subprocess.run(
                ["dpkg-deb", "--root-owner-group", "--build", str(stage), str(output)],
                check=False, capture_output=True, text=True, timeout=20,
            )
            if result.returncode:
                raise RuntimeError(f"Could not build the fixture package: {result.stderr.strip()}")

        def expect(deb, error=None):
            result = subprocess.run(
                [sys.executable, str(VERIFY), str(deb), str(installed)],
                capture_output=True, text=True, timeout=20, check=False,
            )
            if error is None:
                assert result.returncode == 0, result
            else:
                assert result.returncode != 0 and error in result.stderr, result

        build(package)
        baseline = {name: hashlib.sha256((installed / name).read_bytes()).digest() for name in FILES}
        expect(package)
        assert {name: hashlib.sha256((installed / name).read_bytes()).digest() for name in FILES} == baseline

        suspect = installed / FILES[-1]
        original = suspect.read_bytes()
        suspect.write_bytes(original[:-1] + b"!")
        expect(package, "Installed bytes do not match")
        suspect.unlink()
        expect(package, "No such file or directory")
        suspect.symlink_to(stage / FILES[-1])
        expect(package, "Too many levels of symbolic links")
        suspect.unlink()
        suspect.write_bytes(original)

        (stage / FILES[-1]).unlink()
        incomplete = work / "missing.deb"
        build(incomplete)
        expect(incomplete, "Missing required package members")
        corrupt = work / "truncated.deb"
        corrupt.write_bytes(package.read_bytes()[:-32])
        expect(corrupt, "unexpected end")

    print("Installed payload stream: 1 accepted, 5 refused; no installation and no unpacked tar.")


if __name__ == "__main__":
    main()
