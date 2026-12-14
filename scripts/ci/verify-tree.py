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

workflow_dir = root / ".github" / "workflows"
workflow_files = sorted(p for p in workflow_dir.iterdir() if p.suffix in {".yml", ".yaml"})
assert workflow_files, "No workflow files found"
action_files = sorted((root / ".github").rglob("action.yml")) + sorted((root / ".github").rglob("action.yaml"))
uses = re.compile(r"""^\s*(?:-\s*)?['"]?uses['"]?:\s*(\S+)""", re.M)
privileged = re.compile(r"""^\s*['"]?(pull_request_target|workflow_run)['"]?: """.rstrip(), re.M)
for path in [*workflow_files, *action_files]:
    text = path.read_text()
    assert not privileged.search(text), (
        f"{path.name}: privileged indirect triggers require a separate design review"
    )
    for token in uses.findall(text):
        action = token.strip("'\"")
        if not action.startswith("./"):
            assert re.fullmatch(r"[^@]+@[a-f0-9]{40}", action), (
                f"{path.name}: Action is not pinned to an immutable SHA: {action}"
            )

print(f"Public-doc and immutable action checks passed for {len(workflow_files)} workflows and {len(action_files)} local composite files.")
