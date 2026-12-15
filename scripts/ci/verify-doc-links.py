#!/usr/bin/env python3
"""Check tracked repo-relative links in public Markdown without network calls."""

from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import unquote, urlsplit

root = Path(__file__).resolve().parents[2]
tracked = set(subprocess.check_output(["git", "ls-files", "-z"], cwd=root).decode().split("\0"))
inline = re.compile(r"\]\(<?([^\s)>]+)>?(?:\s+\"[^\"]*\")?\)")
fences = re.compile(r"^\s*(`{3,}|~{3,})")
errors = []
for name in sorted(tracked):
    if not name.endswith(".md") or ("/" in name and not name.startswith("docs/")):
        continue
    path = root / name
    fence = ""
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        marker = fences.match(line)
        if marker:
            if not fence:
                fence = marker[1]
            elif marker[1].startswith(fence):
                fence = ""
            continue
        if fence:
            continue
        for target in inline.findall(line):
            link = urlsplit(target)
            if link.scheme or link.netloc or not link.path:
                continue
            dest = (path.parent / unquote(link.path)).resolve()
            if dest.is_relative_to(root):
                relative = dest.relative_to(root).as_posix()
                if relative in tracked or any(p.startswith(relative + "/") for p in tracked):
                    continue
            errors.append(f"{name}:{number}: missing or untracked link target: {target}")
if errors:
    sys.exit("\n".join(errors))
print("Tracked public Markdown links passed.")
