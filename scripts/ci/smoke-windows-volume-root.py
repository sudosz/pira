#!/usr/bin/env python3
"""Read one fixed NTFS root only on the disposable native Windows CI worker.

No files, folders, mounts or drive mappings are created or changed. Never
print directory names. The exact known Windows directory is the positive
identity witness; a synthetic test of malformed records is not sufficient.
"""
import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

def validate(report, drive, witness):
    if (report.get("scope") != drive or report.get("experimental") is not True
            or report.get("traversal_supported") is not False
            or report.get("content_read") is not False
            or type(report.get("limited")) is not bool):
        raise ValueError("unexpected root scope or capability flags")
    entries = report.get("entries")
    if not isinstance(entries, list) or not 1 <= len(entries) <= 256:
        raise ValueError("unexpected bounded root listing count")
    unit_names = []
    for row in entries:
        units = row.get("name_utf16")
        if (not isinstance(units, list) or not 1 <= len(units) <= 255
                or any(type(x) is not int or not 0 <= x <= 65535 or x in (0, 47, 58, 92)
                       for x in units)
                or row.get("kind_hint") not in ("directory", "file", "inert")
                or units in ([46], [46, 46])):
            raise ValueError("malformed or navigational root record")
        unit_names.append(tuple(units))
    if len(set(unit_names)) != len(unit_names):
        raise ValueError("duplicate exact root entries")
    raw = witness.encode("utf-16-le")
    expected = tuple(int.from_bytes(raw[i:i+2], "little") for i in range(0, len(raw), 2))
    if report["limited"]:
        raise ValueError("CI root exceeds the bounded first page; no positive witness assumed")
    matches = [r for r in entries if tuple(r["name_utf16"]) == expected]
    if len(matches) != 1 or matches[0]["kind_hint"] not in ("directory", "inert"):
        raise ValueError("Windows directory missing or misclassified")
    return len(entries)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--disposable-ci", action="store_true", required=True)
    args = parser.parse_args()
    if sys.platform != "win32" or os.environ.get("CIRCLECI") != "true" or os.environ.get("CIRCLE_JOB") != "native-copy-windows":
        parser.error("native-copy-windows disposable CircleCI worker only")
    system_drive = os.environ.get("SystemDrive", "").upper()
    system_root = Path(os.environ.get("SystemRoot", ""))
    if (not re.fullmatch(r"[A-Z]:", system_drive) or str(system_root.parent).upper() != system_drive + "\\"
            or not system_root.is_dir() or not system_root.name):
        parser.error("expected one direct Windows system directory")
    drive = system_drive + "\\"
    # SystemRoot may use different casing than the directory record. Compare
    # against its exact name from a bounded, independent metadata-only query.
    witness = None
    with os.scandir(drive) as records:
        for index, record in enumerate(records):
            if index >= 256:
                break
            if record.name.casefold() == system_root.name.casefold():
                witness = record.name
                break
    if witness is None:
        parser.error("independent root query did not find the known system directory")
    # No shell and no stdout/stderr from the app printed even if it fails.
    proc = subprocess.run([str(args.binary.resolve(strict=True)), "live-volume-root", drive],
                          capture_output=True, timeout=30)
    if proc.returncode:
        # Only print a fixed, sanitized error category; never directory names.
        reasons = (
            (b"direct, unambiguous local volume mapping", "volume mapping"),
            (b"Volume mapping changed", "volume mapping changed"),
            (b"Selected drive mapping changed", "volume mapping changed"),
            (b"ordinary non-reparse directory", "root attributes"),
            (b"does not identify the selected volume root", "handle identity"),
            (b"supports NTFS only", "unsupported filesystem"),
            (b"Malformed", "malformed records"),
        )
        reason = next((label for fragment, label in reasons if fragment in proc.stderr), "unspecified")
        code = re.search(rb"(?:os error |code: )(\d{1,10})", proc.stderr)
        if code:
            reason += f"; OS code {code.group(1).decode('ascii')}"
        mask = re.search(rb"attrs=0x[0-9a-f]{8}, tag=0x[0-9a-f]{8}", proc.stderr)
        if mask:
            reason += "; " + mask.group(0).decode("ascii")
        raise SystemExit(f"native Windows root provider failed (exit {proc.returncode}; {reason})")
    try:
        count = validate(json.loads(proc.stdout), drive, witness)
    except (ValueError, TypeError, AttributeError) as err:
        raise SystemExit(f"native Windows root provider contract failed: {type(err).__name__}") from None
    print(f"Native Windows fixed NTFS root: {count} bounded UTF-16 records, known system-directory witness, no child traversal or content requested.")

if __name__ == "__main__":
    main()
