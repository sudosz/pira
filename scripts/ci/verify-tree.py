#!/usr/bin/env python3
"""Guard the public tree and Actions policy before CI jobs fan out."""

import pathlib
import re
import subprocess

root = pathlib.Path(__file__).resolve().parents[2]
tracked = subprocess.check_output(
    ["git", "ls-files", "-z"], cwd=root
).decode().split("\0")
forbidden = {"knowledge_base.md", "docs/status.md"}
violations = sorted(path for path in tracked if path.lower() in forbidden)
assert not violations, f"Local-only project docs are tracked: {violations}"

workflow_files = sorted((root / ".github" / "workflows").glob("*.yml"))
assert workflow_files, "No workflow files found"
for path in workflow_files:
    text = path.read_text()
    assert not re.search(r"^\s*(pull_request_target|workflow_run):", text, re.M), (
        f"{path.name}: privileged indirect triggers require a separate design review"
    )
    for action in re.findall(r"^\s*(?:-\s*)?uses:\s*(\S+)", text, re.M):
        if not action.startswith("./"):
            assert re.fullmatch(r"[^@]+@[a-f0-9]{40}", action), (
                f"{path.name}: Action is not pinned to an immutable SHA: {action}"
            )

print(f"Public-doc and immutable action checks passed for {len(workflow_files)} workflows.")
