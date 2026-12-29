"""Offline native draft staging contract, with an in-memory GitHub API."""
import importlib.util
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("draft", ROOT / "scripts/release/native-installer-draft.py")
draft = importlib.util.module_from_spec(spec)
spec.loader.exec_module(draft)
PACKAGING = "a" * 40


class FakeAPI:
    def __init__(self, release_id=123):
        self.release_id = release_id
        self.release = {"id": release_id, "tag_name": draft.TAG, "target_commitish": draft.SOURCE,
                        "draft": True, "prerelease": True, "published_at": None,
                        "immutable": False, "author": {"login": "sudosz"}}
        self.assets = []
        self.posts = []
        self.corrupt = False

    def __call__(self, url, data=None, size=None):
        if data is not None:
            self.posts.append(url)
            self.assert_upload(url)
            from urllib.parse import parse_qs, urlsplit
            import hashlib
            name = parse_qs(urlsplit(url).query)["name"][0]
            contents = data.read()
            assert len(contents) == size
            asset = {"id": len(self.assets) + 1, "name": name, "size": size,
                     "digest": "sha256:" + (("0" * 64) if self.corrupt else hashlib.sha256(contents).hexdigest()),
                     "state": "uploaded"}
            self.assets.append(asset)
            return asset.copy()
        if "/assets?" in url:
            assert url == draft.API + f"/releases/{self.release_id}/assets?per_page=100"
            return [x.copy() for x in self.assets]
        assert url == draft.API + f"/releases/{self.release_id}"
        return self.release.copy()

    def assert_upload(self, url):
        assert url.startswith(draft.UPLOADS + f"/releases/{self.release_id}/assets?name=")


def fixture(directory, target):
    package = draft.TARGETS[target]
    (directory / package).write_bytes(b"fixture-only, not an installer")
    (directory / "SHA256SUMS").write_text(f"{draft.digest(directory / package)}  {package}\n")
    (directory / "INSTALLER-PROVENANCE.json").write_text(json.dumps({
        "schema": "pira-native-wrapper-rehearsal-v1", "version": draft.VERSION,
        "source_commit": draft.SOURCE, "packaging_commit": PACKAGING, "target": target,
        "native_distribution_signature": False, "portable_sha256": "b" * 64,
        "signed_release_manifest_sha256": "c" * 64, "files": {"payload": "d" * 64},
    }))
    build = {"commit": draft.SOURCE, "profile": "release", "architecture": "x64",
             "arch": target.removeprefix("macos-"), "version": draft.VERSION}
    (directory / "BUILD-INFO.json").write_text(json.dumps(build))


class DraftPolicy(unittest.TestCase):
    def test_owner_exact_commit_and_branch_guard(self):
        env = {"GITHUB_REPOSITORY": draft.REPO, "GITHUB_REF": draft.BRANCH, "GITHUB_ACTOR": "sudosz",
               "GITHUB_SHA": PACKAGING, "PIRA_APPROVED_COMMIT": PACKAGING, "PIRA_DRAFT_ID": "123"}
        with patch.dict(os.environ, env, clear=True):
            self.assertEqual(draft.approved_id(), 123)
        for key, value in [("GITHUB_REF", "refs/heads/main"), ("GITHUB_REPOSITORY", "wrong/fork"),
                           ("GITHUB_ACTOR", "other"), ("PIRA_APPROVED_COMMIT", "b"*40),
                           ("PIRA_DRAFT_ID", ""), ("PIRA_DRAFT_ID", "0")]:
            with patch.dict(os.environ, {**env, key: value}, clear=True):
                with self.assertRaises(ValueError):
                    draft.approved_id()

    def test_wrong_draft_refused_before_any_upload(self):
        for key, value in [("draft", False), ("published_at", "today"), ("prerelease", False),
                           ("immutable", True), ("id", 321), ("tag_name", "v0.1.0-alpha.4"),
                           ("target_commitish", "b"*40), ("author", {"login":"other"})]:
            api = FakeAPI()
            api.release[key] = value
            with self.assertRaises(ValueError):
                draft.preflight(123, api)
            self.assertEqual(api.posts, [])

    def test_unrelated_assets_refused(self):
        api = FakeAPI()
        api.assets = [{"name": "unrelated"}]
        with self.assertRaises(ValueError):
            draft.preflight(123, api)

    def test_verify_each_target_exact_paths_and_metadata(self):
        names = set()
        for target in draft.TARGETS:
            with TemporaryDirectory() as d:
                directory = Path(d)
                fixture(directory, target)
                files = draft.verify_output(target, directory, PACKAGING)
                self.assertEqual(len(files), 4)
                for path, name, size, sha in files:
                    self.assertNotIn(name, names)
                    names.add(name)
                    self.assertEqual(path.stat().st_size, size)
                    self.assertEqual(draft.digest(path), sha)
        self.assertEqual(len(names), 12)

    def test_verify_rejects_tamper_wrong_commit_and_extra(self):
        with TemporaryDirectory() as d:
            directory = Path(d)
            fixture(directory, "windows-x64")
            with self.assertRaises(ValueError):
                draft.verify_output("windows-x64", directory, "b" * 40)
            (directory / "extra").write_text("extra")
            with self.assertRaises(ValueError):
                draft.verify_output("windows-x64", directory, PACKAGING)
            (directory / "extra").unlink()
            (directory / draft.TARGETS["windows-x64"]).write_bytes(b"modified")
            with self.assertRaises(ValueError):
                draft.verify_output("windows-x64", directory, PACKAGING)

    def test_upload_independent_targets_and_no_overwrite(self):
        api = FakeAPI()
        with TemporaryDirectory() as d:
            directory = Path(d)
            for target in draft.TARGETS:
                child = directory / target
                child.mkdir()
                fixture(child, target)
                files = draft.verify_output(target, child, PACKAGING)
                draft.upload(123, files, api)
                current = len(api.posts)
                with self.assertRaises(ValueError):
                    draft.upload(123, files, api)
                self.assertEqual(len(api.posts), current)
        self.assertEqual(len(api.assets), 12)
        self.assertTrue(api.release["draft"])

    def test_digest_mismatch_stops_without_next_upload(self):
        api = FakeAPI()
        api.corrupt = True
        with TemporaryDirectory() as d:
            directory = Path(d)
            fixture(directory, "windows-x64")
            files = draft.verify_output("windows-x64", directory, PACKAGING)
            with self.assertRaises(ValueError):
                draft.upload(123, files, api)
        self.assertEqual(len(api.posts), 1)


    def test_windows_correction_preserves_verified_mac_inventory(self):
        api = FakeAPI(draft.RETRY_DRAFT_ID)
        api.assets = [{"id": i + 1, "name": n, "size": size, "digest": "sha256:" + sha,
                       "state": "uploaded"}
                      for i, (n, (size, sha)) in enumerate(draft.PRESERVED_MAC_ASSETS.items())]
        baseline = [a.copy() for a in api.assets]
        with patch.dict(os.environ, {"GITHUB_REF": draft.WINDOWS_RETRY_BRANCH}, clear=True):
            with TemporaryDirectory() as d:
                directory = Path(d)
                fixture(directory, "windows-x64")
                files = draft.verify_output("windows-x64", directory, PACKAGING)
                draft.upload(draft.RETRY_DRAFT_ID, files, api)
                self.assertEqual(api.assets[:8], baseline)
                self.assertEqual(len(api.assets), 12)
                self.assertEqual(len(api.posts), 4)
            api.assets[0]["digest"] = "sha256:" + "0" * 64
            with self.assertRaises(ValueError):
                draft.preflight(draft.RETRY_DRAFT_ID, api)

    def test_windows_correction_refuses_mac_or_other_draft(self):
        with patch.dict(os.environ, {"GITHUB_REF": draft.WINDOWS_RETRY_BRANCH}, clear=True):
            with TemporaryDirectory() as d:
                directory = Path(d)
                fixture(directory, "macos-arm64")
                files = draft.verify_output("macos-arm64", directory, PACKAGING)
                api = FakeAPI(draft.RETRY_DRAFT_ID)
                with self.assertRaises(ValueError):
                    draft.upload(draft.RETRY_DRAFT_ID, files, api)
                self.assertEqual(api.posts, [])
            with self.assertRaises(ValueError):
                draft.preflight(123, FakeAPI())


if __name__ == "__main__":
    unittest.main()
