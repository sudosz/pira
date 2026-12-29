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
    require(os.environ.get("GITHUB_REF") == BRANCH, "unexpected review branch")
    require(os.environ.get("GITHUB_ACTOR") == "sudosz", "unexpected workflow actor")
    require(os.environ.get("PIRA_APPROVED_COMMIT") == reviewed_commit(), "reviewed commit mismatch")
    raw = os.environ.get("PIRA_DRAFT_ID", "")
    require(re.fullmatch(r"[1-9][0-9]{0,18}", raw), "explicit numeric existing draft required")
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
    return assets


def expected_names(target):
    return [TARGETS[target], f"{target}-SHA256SUMS", f"{target}-INSTALLER-PROVENANCE.json",
            f"{target}-BUILD-INFO.json"]


def verify_output(target, directory, commit):
    """Bind the produced native file to source, target, packaging commit and receipt."""
    package = TARGETS[target]
    originals = [package, "SHA256SUMS", "INSTALLER-PROVENANCE.json", "BUILD-INFO.json"]
    require(directory.is_dir() and not directory.is_symlink() and
            {p.name for p in directory.iterdir()} == set(originals),
            "unexpected native output inventory")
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
