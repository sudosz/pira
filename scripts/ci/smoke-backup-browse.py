#!/usr/bin/env python3
"""Exercise only a private, freshly created local restic repository."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile


def inventory(folder):
    return {str(p.relative_to(folder)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in folder.rglob("*") if p.is_file()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("cli", type=Path)
    args = parser.parse_args()
    cli = args.cli.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="pira-backup-browse-") as tmp:
        stage = Path(tmp)
        stage.chmod(0o700)
        repo, source, home = (stage / name for name in ("repo", "source", "home"))
        for folder in (repo, source, home):
            folder.mkdir(mode=0o700)
        (source / "empty").mkdir()
        (source / "nested").mkdir()
        (source / "nested" / "گزارش.txt").write_bytes(b"abc")
        (source / "link").symlink_to("nested")
        password = stage / "password"
        password.write_text("synthetic fixture password")
        password.chmod(0o600)
        env = {key: value for key, value in os.environ.items()
               if not key.upper().startswith("RESTIC_")}
        env.update(HOME=str(home), XDG_CONFIG_HOME=str(home / "config"),
                   XDG_CACHE_HOME=str(home / "cache"))
        restic = ["restic", "--no-cache", "--repo", str(repo), "--password-file", str(password)]
        def run(command):
            return subprocess.run(command, env=env, capture_output=True, text=True,
                                  check=True, timeout=90).stdout
        run(restic + ["init"])
        run(restic + ["backup", "--one-file-system", "--", str(source)])
        id_, = [item["id"] for item in json.loads(run(restic + ["--no-lock", "--json", "snapshots"]))]
        before_repo = inventory(repo)
        before_source = inventory(source)
        def command(folder):
            return [str(cli), "backup", "--repository", str(repo), "--password-file", str(password),
                    "browse", id_, str(folder)]
        listing = json.loads(run(command(source)))
        assert listing["snapshot"] == id_
        assert listing["folder"] == str(source)
        assert listing["recursive"] is False and listing["file_contents_read"] is False
        assert listing["recovery_verified"] is False
        assert [(row["name"], row["kind"]) for row in listing["entries"]] == [
            ("empty", "folder"), ("nested", "folder"), ("link", "symbolic_link")]
        rows = json.loads(run(command(source / "nested")))["entries"]
        assert rows == [{"name": "گزارش.txt", "path": str(source / "nested" / "گزارش.txt"),
                         "kind": "file", "logical_bytes": 3}]
        assert json.loads(run(command(source / "empty")))["entries"] == []
        for path, expected in [(source / "missing", "snapshot directory not found"),
                               (source / "link", "not a directory")]:
            result = subprocess.run(command(path), env=env, capture_output=True, text=True, timeout=45)
            assert result.returncode != 0 and expected in result.stderr, "unsafe or ambiguous reply"
            assert not result.stdout.strip()
        assert inventory(repo) == before_repo, "repository inventory or bytes changed"
        assert inventory(source) == before_source, "source fixture changed"
        print("Native restic snapshot browse: exact child metadata, mixed-script name, empty/missing and link distinction, unchanged repository bytes and inventory.")


if __name__ == "__main__":
    main()
