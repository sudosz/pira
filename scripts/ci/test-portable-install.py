"""Portable bootstrap policy tests. No native app launch or user installation."""
import importlib.util
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/release"))
spec = importlib.util.spec_from_file_location("portable_install", ROOT / "scripts/release/install-portable.py")
installer = importlib.util.module_from_spec(spec); spec.loader.exec_module(installer)
ARGS = SimpleNamespace(version="0.1.0-alpha.4", commit="d330c13828fecb23badfb53c9edabbecf35c2b2b", target="windows-x64")

class PortableTests(unittest.TestCase):
    def signed_fixture(self):
        n = installer.TARGETS[ARGS.target]
        f = {"original_bundle_name": n, "release_asset": n, "sha256": "a"*64, "size_bytes": 42}
        return {"schema":"pira-release-inventory-v1", "version":ARGS.version, "commit":ARGS.commit,
                "public_key_der_sha256":installer.PIN, "ci_run_conclusion":"success", "targets":[{"target":ARGS.target,"files":[f]}]}

    def test_signed_selection_and_mismatch(self):
        m = self.signed_fixture()
        self.assertEqual(installer.signed_artifact(json.dumps(m), ARGS), ("a"*64,42))
        for k,v in (("commit","0"*40),("version","0.1.0-alpha.3"),("public_key_der_sha256","b"*64),("ci_run_conclusion","failure")):
            with self.assertRaises(ValueError): installer.signed_artifact(json.dumps({**m,k:v}), ARGS)
        m["targets"].append(m["targets"][0])
        with self.assertRaises(ValueError): installer.signed_artifact(json.dumps(m), ARGS)

    def test_traversal_and_bad_inventory_refused(self):
        with TemporaryDirectory() as d:
            folder=Path(d); stage=folder/"stage";stage.mkdir(); archive=folder/"bad.zip"
            with zipfile.ZipFile(archive,"w") as z:
                z.writestr("../outside", "bad")
            with self.assertRaises(ValueError): installer.extract(archive,stage,ARGS)
            self.assertFalse((folder/"outside").exists())

    def test_copy_never_follows_symlink(self):
        with TemporaryDirectory() as d:
            folder=Path(d); f=folder/"file"; f.write_bytes(b"value"); (folder/"link").symlink_to(f)
            with self.assertRaises(ValueError): installer.local_copy(folder/"link",folder/"out",10)
            self.assertFalse((folder/"out").exists())

    def test_cross_platform_apply_refuses_before_writes(self):
        with patch.object(installer,"native_target",return_value=None), patch.object(installer,"native_trust") as trust:
            with self.assertRaises(ValueError): installer.apply(Path("/unused"), ARGS)
            trust.assert_not_called()

    def test_versioned_copy_idempotent_and_no_overwrite(self):
        with TemporaryDirectory() as d:
            root=Path(d); stage=root/"stage"; stage.mkdir(); (stage/"fixture.txt").write_bytes(b"safe")
            with patch.object(installer,"native_target",return_value=ARGS.target), patch.object(installer,"native_trust"), patch.dict(os.environ,{"LOCALAPPDATA":str(root)}):
                installer.apply(stage,ARGS)
                dest=root/"Programs"/"Pira Alpha"/ARGS.version
                self.assertEqual((dest/"fixture.txt").read_bytes(),b"safe")
                installer.apply(stage,ARGS)
                (dest/"fixture.txt").write_bytes(b"user change")
                with self.assertRaises(ValueError): installer.apply(stage,ARGS)
                self.assertEqual((dest/"fixture.txt").read_bytes(),b"user change")

    def test_native_trust_failure_stops_before_install(self):
        with patch.object(installer,"native_target",return_value=ARGS.target), patch.object(installer,"native_trust",side_effect=ValueError("not trusted")), patch.object(installer.Path,"mkdir") as mk:
            with self.assertRaises(ValueError): installer.apply(Path("/unused"),ARGS)
            mk.assert_not_called()

if __name__ == "__main__": unittest.main()
