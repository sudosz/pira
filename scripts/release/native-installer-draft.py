#!/usr/bin/env python3
"""Verify native wrapper receipts; optionally upload exact files to an existing draft.

No release creation, publication, asset deletion, replacement, or Actions artifacts.
The SHA-pinned owner review branch and companion draft must both be explicit.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import urllib.error
import urllib.parse
import urllib.request

REPO = "sudosz/pira"
BRANCH = "refs/heads/review/native-installers-alpha4"
WINDOWS_RETRY_BRANCH = "refs/heads/review/native-installers-alpha4-windows"
TAG = "v0.1.0-alpha.4-installers.1"
SOURCE = "d330c13828fecb23badfb53c9edabbecf35c2b2b"
VERSION = "0.1.0-alpha.4"
TARGETS = {
    "windows-x64": "Pira-" + VERSION + "-windows-x64.msi",
    "macos-x86_64": "Pira-" + VERSION + "-macOS-x86_64.dmg",
    "macos-arm64": "Pira-" + VERSION + "-macOS-arm64.dmg",
}
HEX = re.compile(r"[0-9a-f]{64}")
COMMIT = re.compile(r"[0-9a-f]{40}")
API = "https://api.github.com/repos/" + REPO
UPLOADS = "https://uploads.github.com/repos/" + REPO
# Independently streamed and verified from companion draft 502948208 after
# native run 52601927406. The Windows-only path must never replace these.
PRESERVED_MAC_ASSETS = {
    "macos-arm64-BUILD-INFO.json": (248, "a1046befa0a51457aab71f6b6bd1870d69b846c84651cec915faba0604856d2f"),
    "macos-arm64-INSTALLER-PROVENANCE.json": (1684, "4d958a9823ced97a1002da5dda064d8a983508f679de9a266945f618ccfc8c82"),
    "macos-arm64-SHA256SUMS": (101, "882fafd0a4a8f0d259f71cebe5b22afd8548e3129fa61494be90948c8c7adab7"),
    "macos-x86_64-BUILD-INFO.json": (249, "077dc7b8e84be8ef1ac03f38062771175e1311acc3d6e1bc127f67e0456cd21b"),
    "macos-x86_64-INSTALLER-PROVENANCE.json": (1686, "58930de7eb9823e294d2dca7d032b1f61326ec0e23f9b64837e663df2b28b04e"),
    "macos-x86_64-SHA256SUMS": (102, "719d7b381d9641aef4b87da439a1dc6eec79d4145c5754dad4ced35767d38d28"),
    "Pira-0.1.0-alpha.4-macOS-arm64.dmg": (10789684, "e541b6854fad81e50eb00b245302c4c3ede17b3a3413aa011636e734e2c8881a"),
    "Pira-0.1.0-alpha.4-macOS-x86_64.dmg": (11430793, "c58ab9eb7fbd8adfd89a4cc1dc3ada8621c30576d4c5b05683e7bd54290a02f4"),
}
RETRY_DRAFT_ID = 502948208


def require(value, message):
    if not value:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def reviewed_commit():
    commit = os.environ.get("GITHUB_SHA", "")
    require(COMMIT.fullmatch(commit), "exact packaging commit required")
    return commit


def approved_id():
    """Only explicit owner-configured draft/commit; never use published release."""
    require(os.environ.get("GITHUB_REPOSITORY") == REPO, "unexpected repository")
    require(os.environ.get("GITHUB_REF") in (BRANCH, WINDOWS_RETRY_BRANCH), "unexpected review branch")
    require(os.environ.get("GITHUB_ACTOR") == "sudosz", "unexpected workflow actor")
    require(os.environ.get("PIRA_APPROVED_COMMIT") == reviewed_commit(), "reviewed commit mismatch")
    raw = os.environ.get("PIRA_DRAFT_ID", "")
    require(re.fullmatch(r"[1-9][0-9]{0,18}", raw), "explicit numeric existing draft required")
    if os.environ.get("GITHUB_REF") == WINDOWS_RETRY_BRANCH:
        require(int(raw) == RETRY_DRAFT_ID, "Windows correction requires original verified Mac draft")
    return int(raw)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def request(url, data=None, size=None):
    """Fixed GitHub API hosts only; never redirect or expose token in output."""
    parsed = urllib.parse.urlsplit(url)
    require(parsed.scheme == "https" and parsed.netloc in ("api.github.com", "uploads.github.com"),
            "unexpected release endpoint")
    token = os.environ.get("GH_TOKEN", "")
    require(token, "missing job-local upload authorization")
    headers = {
        "Accept": "application/vnd.github+json",
        "Authorization": "Bearer " + token,
        "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": "pira-native-installer-staging",
    }
    method = "GET"
    if data is not None:
        method = "POST"
        headers["Content-Type"] = "application/octet-stream"
        headers["Content-Length"] = str(size)
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with urllib.request.build_opener(NoRedirect()).open(req, timeout=180) as response:
            payload = response.read(2_000_001)
            require(len(payload) <= 2_000_000, "release API response too large")
            return json.loads(payload)
    except urllib.error.HTTPError as error:
        # Never output response body, headers or signed URLs.
        raise RuntimeError(f"GitHub release API returned {error.code}") from None


def preflight(release_id, api=request):
    release = api(f"{API}/releases/{release_id}")
    require(
        release.get("id") == release_id
        and release.get("tag_name") == TAG
        and release.get("target_commitish") == SOURCE
        and release.get("draft") is True
        and release.get("prerelease") is True
        and release.get("published_at") is None
        and release.get("immutable") is False
        and release.get("author", {}).get("login") == "sudosz",
        "not the authorized unpublished companion draft",
    )
    assets = api(f"{API}/releases/{release_id}/assets?per_page=100")
    require(isinstance(assets, list) and len(assets) < 100 and
            len({a.get("name") for a in assets}) == len(assets),
            "unexpected or ambiguous draft inventory")
    # Reject unrelated existing assets; other target jobs may add their files.
    allowed = {n for target in TARGETS for n in expected_names(target)}
    require(all(a.get("name") in allowed for a in assets), "unrelated companion draft assets found")
    if os.environ.get("GITHUB_REF") == WINDOWS_RETRY_BRANCH:
        require(release_id == RETRY_DRAFT_ID, "Windows correction draft differs")
        require(all(any(confirmed(a, name, size, sha) for a in assets)
                    for name, (size, sha) in PRESERVED_MAC_ASSETS.items()),
                "previously verified Mac assets missing or changed")
    return assets


def expected_names(target):
    return [TARGETS[target], f"{target}-SHA256SUMS", f"{target}-INSTALLER-PROVENANCE.json",
            f"{target}-BUILD-INFO.json"]


def verify_output(target, directory, commit):
    """Bind the produced native file to source, target, packaging commit and receipt."""
    package = TARGETS[target]
    originals = [package, "SHA256SUMS", "INSTALLER-PROVENANCE.json", "BUILD-INFO.json"]
    require(directory.is_dir() and not directory.is_symlink(), "native output directory missing or linked")
    entries = sorted(directory.iterdir(), key=lambda p: p.name)
    print("Native output inventory:")
    for entry in entries:
        kind = "link" if entry.is_symlink() else "file" if entry.is_file() else "directory" if entry.is_dir() else "other"
        print(f"Native output entry: {json.dumps(entry.name)} ({entry.lstat().st_size} bytes, {kind})")
    require({p.name for p in entries} == set(originals), "unexpected native output inventory")
    for name in originals:
        path = directory / name
        limit = 2**31 - 1 if name == package else 256_000
        require(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size <= limit,
                "invalid native output file")
    provenance = json.loads((directory / originals[2]).read_text(encoding="utf-8-sig"))
    require(
        provenance.get("schema") == "pira-native-wrapper-rehearsal-v1"
        and provenance.get("version") == VERSION
        and provenance.get("source_commit") == SOURCE
        and provenance.get("packaging_commit") == commit
        and provenance.get("target") == target
        and provenance.get("native_distribution_signature") is False
        and HEX.fullmatch(str(provenance.get("portable_sha256", "")))
        and HEX.fullmatch(str(provenance.get("signed_release_manifest_sha256", "")))
        and isinstance(provenance.get("files"), dict)
        and bool(provenance["files"])
        and all(HEX.fullmatch(str(v)) for v in provenance["files"].values()),
        "native wrapper provenance differs",
    )
    build = json.loads((directory / originals[3]).read_text(encoding="utf-8-sig"))
    require(build.get("commit") == SOURCE and build.get("profile") == "release",
            "portable build metadata differs")
    if target == "windows-x64":
        require(build.get("architecture") == "x64", "Windows architecture differs")
    else:
        require(build.get("arch") == target.removeprefix("macos-") and build.get("version") == VERSION,
                "macOS architecture or version differs")
    names = expected_names(target)
    result = []
    for local_name, asset_name in zip(originals, names):
        path = directory / local_name
        result.append((path, asset_name, path.stat().st_size, digest(path)))
    require((directory / originals[1]).read_text(encoding="ascii").strip() ==
            f"{result[0][3]}  {package}", "native package checksum differs")
    return result


def confirmed(asset, name, size, sha):
    return (asset.get("name") == name and asset.get("state") == "uploaded"
            and asset.get("size") == size and asset.get("digest") == "sha256:" + sha
            and isinstance(asset.get("id"), int))


def upload(release_id, files, api=request):
    names = {name for _, name, _, _ in files}
    if os.environ.get("GITHUB_REF") == WINDOWS_RETRY_BRANCH:
        require(release_id == RETRY_DRAFT_ID and names == set(expected_names("windows-x64")),
                "Windows correction must stage exactly the four Windows assets")
    existing = preflight(release_id, api)
    require(not names.intersection(a.get("name") for a in existing),
            "target assets already exist; no overwrite or replacement")
    for path, name, size, sha in files:
        current = preflight(release_id, api)
        require(not any(a.get("name") == name for a in current), "asset already exists")
        query = urllib.parse.urlencode({"name": name})
        url = f"{UPLOADS}/releases/{release_id}/assets?{query}"
        with path.open("rb") as handle:
            asset = api(url, data=handle, size=size)
        require(confirmed(asset, name, size, sha), "upload receipt digest or size mismatch")
        inventory = preflight(release_id, api)
        require(any(confirmed(a, name, size, sha) and a["id"] == asset["id"] for a in inventory),
                "uploaded asset inventory confirmation failed")
        print(f"Draft asset verified: {name} sha256:{sha} ({size} bytes)")
    final = preflight(release_id, api)
    require(all(any(confirmed(a, n, s, h) for a in final) for _, n, s, h in files),
            "draft lost verified output")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=TARGETS)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--preflight", action="store_true")
    parser.add_argument("--upload", action="store_true")
    args = parser.parse_args()
    if args.preflight:
        require(not args.upload and args.target is None and args.output is None, "invalid preflight arguments")
        preflight(approved_id())
        print("Verified owner-created unpublished companion draft.")
        return
    require(args.target and args.output, "target and native output required")
    files = verify_output(args.target, args.output, reviewed_commit())
    for _, name, size, sha in files:
        print(f"Native wrapper output: {name} sha256:{sha} ({size} bytes)")
    if args.upload:
        upload(approved_id(), files)


if __name__ == "__main__":
    main()
