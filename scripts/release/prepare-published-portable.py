#!/usr/bin/env python3
"""Stage authenticated, immutable Alpha.4 payload for native installer rehearsal."""
import argparse
import importlib.util
import json
import platform
import subprocess
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory
from types import SimpleNamespace

SPEC = importlib.util.spec_from_file_location("pira_portable", Path(__file__).with_name("install-portable.py"))
PORTABLE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PORTABLE)
VERSION = "0.1.0-alpha.4"
COMMIT = "d330c13828fecb23badfb53c9edabbecf35c2b2b"


def macos_signature(key, manifest, signature):
    subprocess.run(["/usr/bin/swift", str(Path(__file__).with_name("verify-ed25519-macos.swift")),
                    str(key), str(manifest), str(signature)], check=True, timeout=60)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--target", choices=PORTABLE.TARGETS, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--packaging-commit", required=True)
    # This exists for an offline reproduction, never for hosted workflow.
    p.add_argument("--bundle", type=Path)
    args = p.parse_args()
    PORTABLE.require(PORTABLE.COMMON.COMMIT.fullmatch(args.packaging_commit), "exact packaging commit required")
    PORTABLE.require(not args.output.exists() and not args.output.is_symlink(), "output already exists")
    selected = SimpleNamespace(version=VERSION, commit=COMMIT, target=args.target, bundle=args.bundle)
    with TemporaryDirectory(prefix="pira-native-wrapper-") as d:
        work = Path(d)
        artifact, digest = PORTABLE.download(work, selected, macos_signature if platform.system() == "Darwin" else None)
        payload = work / "payload"; payload.mkdir()
        PORTABLE.extract(artifact, payload, selected)
        args.output.mkdir(mode=0o700)
        shutil.copytree(payload, args.output / "payload")
        files = PORTABLE.tree_hashes(payload)
        PORTABLE.require(PORTABLE.tree_hashes(args.output / "payload") == files, "staged payload differs")
        receipt = {"schema": "pira-native-wrapper-rehearsal-v1", "version": VERSION, "source_commit": COMMIT,
                   "packaging_commit": args.packaging_commit, "target": args.target,
                   "portable_asset": artifact.name, "portable_sha256": digest,
                   "signed_release_manifest_sha256": PORTABLE.digest(work / "release-manifest.json"),
                   "files": files, "native_distribution_signature": False}
        (args.output / "INSTALLER-PROVENANCE.json").write_text(json.dumps(receipt, sort_keys=True, separators=(",", ":")) + "\n")
        print(f"Verified signed immutable Pira {VERSION} {args.target}; staged {len(files)} files for packaging.")


if __name__ == "__main__":
    main()
