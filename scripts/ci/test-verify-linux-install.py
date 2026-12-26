#!/usr/bin/env python3
"""Exercise the actual unsigned Linux install preflight without running APT."""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

from importlib.util import module_from_spec, spec_from_file_location

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / "scripts/ci"
REVIEW = SCRIPTS / "verify-linux-install.sh"
CIRCLE = SCRIPTS / "circle-debian-install.sh"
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


def prepare_bundle(work, issue=None, commit=COMMIT):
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
        f"commit={commit}\narchitecture={ARCH}\nprofile=release\nrust=rustc fixture\n"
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


def expect_circle_preflight():
    """Real review, with an inert Docker substitute to inspect dispatch."""
    commit = subprocess.check_output(["git", "-C", str(ROOT), "rev-parse", "HEAD"], text=True).strip()
    guards = {k: v for k, v in os.environ.items() if k != "PIRA_TEST_DISPOSABLE"}
    blocked = subprocess.run(
        ["bash", str(REVIEW), "accept", "/nonexistent", commit],
        env=guards, capture_output=True, text=True, timeout=15,
    )
    assert blocked.returncode != 0 and "explicitly disposable" in blocked.stderr, blocked
    if ARCH != "amd64":
        return  # CircleCI lane is deliberately amd64 only.
    with tempfile.TemporaryDirectory(prefix="pira-apt-lane-test-") as directory:
        work = Path(directory)
        bundle = prepare_bundle(work, commit=commit)
        capture = work / "dispatch"
        substitute = work / "docker"
        substitute.write_text(
            '#!/bin/sh\nset -e\n[ -z "$DOCKER_HOST$DOCKER_CONTEXT" ]\n'
            'printf "%s\\n" "$@" > "$PIRA_TEST_DISPATCH"\n'
        )
        substitute.chmod(0o700)
        env = {
            **guards,
            "PATH": str(work) + os.pathsep + os.environ["PATH"],
            "PIRA_TEST_DISPATCH": str(capture),
            "CIRCLECI": "true", "CIRCLE_BRANCH": "main",
            "CIRCLE_SHA1": commit, "DOCKER_CONTEXT": "not-local",
            "DOCKER_HOST": "tcp://not-local.invalid",
        }

        def run(**override):
            return subprocess.run(
                ["bash", str(CIRCLE), str(bundle)], env={**env, **override},
                capture_output=True, text=True, timeout=20,
            )

        result = run(CIRCLE_BRANCH="review-branch")
        assert result.returncode != 0 and "exact main" in result.stderr, result
        assert not capture.exists()
        result = run(CIRCLE_SHA1="0" * 40)
        assert result.returncode != 0 and "exact main" in result.stderr, result
        assert not capture.exists()
        result = run()
        assert result.returncode == 0, result
        args = capture.read_text().splitlines()
        assert args[:7] == ["--host", "unix:///var/run/docker.sock", "run", "--rm",
                            "--platform", "linux/amd64", "--env"], args
        mounts = [args[i + 1] for i, arg in enumerate(args) if arg == "--mount"]
        assert mounts == [f"type=bind,source={ROOT},target=/pira-source,readonly",
                          f"type=bind,source={bundle},target=/candidate,readonly"], mounts
        assert "PIRA_TEST_DISPOSABLE=1" in args
        assert any("@sha256:" in arg for arg in args)
        assert any('verify-linux-install.sh accept /candidate "$1"' in arg for arg in args)
        assert args[-2:] == ["--", commit]
        capture.unlink()
        (bundle / f"{PREFIX}.deb").write_bytes(b"not the reviewed bytes")
        result = run()
        assert result.returncode != 0 and "checksum manifest" in result.stderr, result
        assert not capture.exists()


if __name__ == "__main__":
    expect()
    expect("hook", "including hooks")
    expect("payload", "Debian and portable files differ")
    expect("version", "workspace version")
    expect("hash", "checksum manifest")
    expect("link", "nonempty regular file")
    expect_circle_preflight()
    print("Unsigned install/lifecycle preflight passed; no container or package was started.")
