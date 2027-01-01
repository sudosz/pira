#!/usr/bin/env python3
"""Exercise the real one-command installer in isolated fixture roots.

The fixture release is signed with a disposable test key and served over
loopback HTTP. Production pins are unchanged; the installer only accepts the
test base URL when PIRA_INSTALL_TEST=1 and the URL is loopback HTTP.
"""
import functools
import hashlib
import http.server
import io
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tarfile
import tempfile
import threading
import unittest
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
INSTALL = ROOT / "install.sh"
VERSION = "0.1.0-alpha.4"
COMMIT = "d330c13828fecb23badfb53c9edabbecf35c2b2b"
OLD_VERSION = "0.1.0-alpha.3"
OLD_COMMIT = "e" * 40
OLD_SHA = "a" * 64
MARKER = ".pira-install-v2"
LEGACY_MARKER = ".pira-install-v1"
FILES_MANIFEST = ".pira-install-files-v1"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def file_sha(path):
    return sha256(Path(path).read_bytes())


def signed_provenance(signer, version, commit, asset, asset_sha):
    manifest = json.dumps({
        "schema": "fixture-release-inventory-v1",
        "version": version,
        "commit": commit,
        "targets": [{"target": "linux-amd64", "files": [{
            "release_asset": asset, "sha256": asset_sha,
        }]}],
    }, separators=(",", ":")).encode() + b"\n"
    with tempfile.TemporaryDirectory(prefix="pira-provenance-") as directory:
        path = Path(directory) / "release-manifest.json"
        path.write_bytes(manifest)
        signer.sign(path)
        return manifest, path.with_suffix(".sig").read_bytes(), signer.der.read_bytes()


def openssl(*args, input_bytes=None):
    result = subprocess.run(
        ["openssl", *args], input=input_bytes, capture_output=True, check=True, timeout=20
    )
    return result.stdout


class Signer:
    def __init__(self, work):
        self.key = Path(work) / "key.pem"
        openssl("genpkey", "-algorithm", "ED25519", "-out", str(self.key))
        self.der = Path(work) / "pub.der"
        openssl("pkey", "-in", str(self.key), "-pubout", "-outform", "DER", "-out", str(self.der))
        self.pub_sha = file_sha(self.der)

    def sign(self, path):
        openssl(
            "pkeyutl", "-sign", "-inkey", str(self.key), "-rawin",
            "-in", str(path), "-out", str(path.with_suffix(".sig")),
        )


class Fixture:
    def __init__(self, work, signer, *, linux_mode="normal", mac_arch="both",
                 mac_header_arch=None, mac_buildinfo_arch=None):
        self.work = Path(work)
        self.home = self.work / "home"
        self.home.mkdir(parents=True)
        (self.work / "tmp").mkdir()
        self.serve = self.work / "serve"
        self.release = self.serve / f"v{VERSION}"
        self.release.mkdir(parents=True)
        shutil.copyfile(INSTALL, self.serve / "install.sh")
        self.requests = []
        self.release_manifest_path = self.release / "release-manifest.json"
        self.manifest_path = self.release / "manifest.json"
        self.pub_path = self.release / "pira-release-ed25519.der"
        self.pub_path.write_bytes(signer.der.read_bytes())
        self.manifest_path.write_bytes(json.dumps({"version": VERSION, "commit": COMMIT}).encode() + b"\n")
        mac_arches = ["arm64", "x86_64"] if mac_arch == "both" else [mac_arch]
        for arch in mac_arches:
            self._mac_tar(
                self.release / f"Pira-macOS-{arch}-release.tar.gz",
                arch, mac_header_arch or arch, mac_buildinfo_arch or arch,
            )
        self._linux_tar(self.release / f"pira-{VERSION}-linux-amd64.tar.gz")
        if linux_mode != "normal":
            self._write_linux_artifact(linux_mode)
        targets = [{"target": "linux-amd64", "files": [{
            "release_asset": f"pira-{VERSION}-linux-amd64.tar.gz",
            "sha256": file_sha(self.release / f"pira-{VERSION}-linux-amd64.tar.gz"),
        }]}]
        for arch in ("arm64", "x86_64"):
            name = f"Pira-macOS-{arch}-release.tar.gz"
            if (self.release / name).is_file():
                targets.append({"target": f"macos-{arch}", "files": [{
                    "release_asset": name, "sha256": file_sha(self.release / name),
                }]})
        release_manifest = {
            "schema": "fixture-release-inventory-v1",
            "version": VERSION,
            "commit": COMMIT,
            "targets": targets,
        }
        self.release_manifest_path.write_bytes(
            json.dumps(release_manifest, separators=(",", ":")).encode() + b"\n"
        )
        signer.sign(self.release_manifest_path)
        self.hashes = {
            "release_manifest": file_sha(self.release_manifest_path),
            "manifest": file_sha(self.manifest_path),
            "pubkey": file_sha(self.pub_path),
            "linux": file_sha(self.release / f"pira-{VERSION}-linux-amd64.tar.gz"),
            "mac_arm64": file_sha(self.release / "Pira-macOS-arm64-release.tar.gz")
            if (self.release / "Pira-macOS-arm64-release.tar.gz").is_file() else "0" * 64,
            "mac_x86_64": file_sha(self.release / "Pira-macOS-x86_64-release.tar.gz")
            if (self.release / "Pira-macOS-x86_64-release.tar.gz").is_file() else "0" * 64,
        }
        self.server = None
        self.thread = None

    def _add_file(self, archive, name, data, mode=0o644):
        info = tarfile.TarInfo(name)
        info.size = len(data)
        info.mode = mode
        info.uid = 0
        info.gid = 0
        info.mtime = 0
        archive.addfile(info, io.BytesIO(data))

    def _linux_tar(self, path):
        top = f"pira-{VERSION}-linux-amd64"
        pira = b"#!/bin/sh\nprintf 'pira " + VERSION.encode() + b"\\n'\n"
        desktop = b"#!/bin/sh\nprintf 'pira-desktop fixture\\n'\n"
        packaged_desktop = (ROOT / "packaging/linux/io.github.sudosz.pira.desktop").read_bytes()
        packaged_icon = (ROOT / "packaging/linux/io.github.sudosz.pira.svg").read_bytes()
        files = {
            "usr/bin/pira": (pira, 0o755),
            "usr/bin/pira-desktop": (desktop, 0o755),
            "usr/share/applications/io.github.sudosz.pira.desktop": (packaged_desktop, 0o644),
            "usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg": (packaged_icon, 0o644),
            "usr/share/doc/pira/LICENSE": (b"fixture license\n", 0o644),
            "usr/share/doc/pira/README.md": (b"fixture readme\n", 0o644),
        }
        with tarfile.open(path, "w:gz") as archive:
            for name, (data, mode) in files.items():
                self._add_file(archive, f"{top}/{name}", data, mode)

    def _mac_tar(self, path, arch, header_arch, buildinfo_arch):
        header = bytes.fromhex("cffaedfe0c000001" if header_arch == "arm64" else "cffaedfe07000001")
        info = json.dumps({
            "commit": COMMIT, "arch": buildinfo_arch, "profile": "release",
            "version": VERSION, "source": "Pira-Source.tar.gz", "distribution_signed": False,
        }).encode() + b"\n"
        plist = b"<plist><dict><key>CFBundleIdentifier</key><string>io.github.sudosz.pira</string></dict></plist>\n"
        files = {
            "BUILD-INFO.json": (info, 0o644),
            "Pira.app/Contents/Info.plist": (plist, 0o644),
            "Pira.app/Contents/MacOS/pira-desktop": (header + b"#!/bin/sh\n", 0o755),
            "notices/LICENSE": (b"fixture license\n", 0o644),
            "notices/README.md": (b"fixture readme\n", 0o644),
            "pira": (header + b"#!/bin/sh\n", 0o755),
        }
        with tarfile.open(path, "w:gz") as archive:
            for name, (data, mode) in files.items():
                self._add_file(archive, name, data, mode)

    def _write_linux_artifact(self, mode):
        path = self.release / f"pira-{VERSION}-linux-amd64.tar.gz"
        if mode == "bad_shebang":
            pira = b"#!/nonexistent\nprintf 'pira " + VERSION.encode() + b"\\n'\n"
        elif mode == "stale_output":
            pira = (b"#!/bin/sh\ncase \"$0\" in\n"
                    b"  *linux-extract/*) printf 'pira " + VERSION.encode() + b"\\n' ;;\n"
                    b"  *) printf 'pira wrong-version\\n' ;;\n"
                    b"esac\n")
        else:
            raise ValueError(mode)
        top = f"pira-{VERSION}-linux-amd64"
        files = {}
        with tarfile.open(path, "r:gz") as archive:
            for item in archive.getmembers():
                files[item.name] = (archive.extractfile(item).read(), item.mode)
        files[f"{top}/usr/bin/pira"] = (pira, 0o755)
        with tarfile.open(path, "w:gz") as archive:
            for name, (data, mode_bits) in files.items():
                self._add_file(archive, name, data, mode_bits)

    @property
    def base_url(self):
        return self.server_url

    def start(self):
        fixture = self

        class Handler(http.server.SimpleHTTPRequestHandler):
            def log_message(self, format, *args):
                pass

            def do_GET(self):
                fixture.requests.append(self.path)
                return super().do_GET()

        handler = functools.partial(Handler, directory=str(self.serve))
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        self.server_url = f"http://127.0.0.1:{self.server.server_address[1]}"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        return self

    def stop(self):
        if self.server is not None:
            self.server.shutdown()
            self.server.server_close()
            self.server = None
        if self.thread is not None:
            self.thread.join(timeout=5)
            self.thread = None


def write_files_manifest(version_dir):
    entries = []
    for path in sorted(version_dir.rglob("*")):
        if not path.is_file() or path.name in {MARKER, FILES_MANIFEST, LEGACY_MARKER}:
            continue
        rel = path.relative_to(version_dir).as_posix()
        entries.append(f"{file_sha(path)}  {rel}\n")
    (version_dir / FILES_MANIFEST).write_text("".join(entries))
    return file_sha(version_dir / FILES_MANIFEST)


def write_linux_version(version_dir, version, *, marker="v2", commit=COMMIT, asset_sha=OLD_SHA,
                        provenance=None, pira_script=None):
    (version_dir / "usr" / "bin").mkdir(parents=True)
    pira = pira_script or f"#!/bin/sh\nprintf 'pira {version}\\n'\n".encode()
    (version_dir / "usr" / "bin" / "pira").write_bytes(pira)
    (version_dir / "usr" / "bin" / "pira").chmod(0o755)
    desktop = version_dir / "usr" / "bin" / "pira-desktop"
    desktop.write_text("#!/bin/sh\nprintf 'pira-desktop fixture\\n'\n")
    desktop.chmod(0o755)
    appdir = version_dir / "usr" / "share" / "applications"
    appdir.mkdir(parents=True)
    (appdir / "io.github.sudosz.pira.desktop").write_bytes(
        (ROOT / "packaging/linux/io.github.sudosz.pira.desktop").read_bytes()
    )
    icondir = version_dir / "usr" / "share" / "icons" / "hicolor" / "scalable" / "apps"
    icondir.mkdir(parents=True)
    (icondir / "io.github.sudosz.pira.svg").write_bytes(
        (ROOT / "packaging/linux/io.github.sudosz.pira.svg").read_bytes()
    )
    docdir = version_dir / "usr" / "share" / "doc" / "pira"
    docdir.mkdir(parents=True)
    (docdir / "LICENSE").write_text("fixture license\n")
    (docdir / "README.md").write_text("fixture readme\n")
    asset = f"pira-{version}-linux-amd64.tar.gz"
    if marker == "v1":
        (version_dir / LEGACY_MARKER).write_text(
            f"schema=pira-user-install-v1\nversion={version}\ncommit={commit}\n"
            f"asset={asset}\nsha256={asset_sha}\nplatform=linux-amd64\n"
        )
    elif marker == "v2":
        assert provenance is not None
        manifest_bytes, sig_bytes, key_bytes = provenance
        prov = version_dir / ".pira-provenance"
        prov.mkdir()
        (prov / "release-manifest.json").write_bytes(manifest_bytes)
        (prov / "release-manifest.sig").write_bytes(sig_bytes)
        (prov / "pira-release-ed25519.der").write_bytes(key_bytes)
        manifest_sha = write_files_manifest(version_dir)
        (version_dir / MARKER).write_text(
            f"schema=pira-user-install-v2\nversion={version}\ncommit={commit}\n"
            f"asset={asset}\nsha256={asset_sha}\nplatform=linux-amd64\n"
            "trust=signed-release-manifest-v1\nprovenance_dir=.pira-provenance\n"
            f"release_manifest_sha256={sha256(manifest_bytes)}\n"
            f"pubkey_sha256={sha256(key_bytes)}\nfiles_manifest={FILES_MANIFEST}\n"
            f"files_manifest_sha256={manifest_sha}\n"
        )
    elif marker == "none":
        pass
    else:
        raise ValueError(marker)


def seed_links(home, root, version):
    bin_dir = home / ".local" / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)
    for name in ("pira", "pira-desktop"):
        (bin_dir / name).symlink_to(str(root / "current" / "usr" / "bin" / name))
    applications = home / ".local" / "share" / "applications"
    applications.mkdir(parents=True, exist_ok=True)
    (applications / "io.github.sudosz.pira.desktop").symlink_to(
        str(root / "current" / "usr" / "share" / "applications" / "io.github.sudosz.pira.desktop"))
    icons = home / ".local" / "share" / "icons" / "hicolor" / "scalable" / "apps"
    icons.mkdir(parents=True, exist_ok=True)
    (icons / "io.github.sudosz.pira.svg").symlink_to(
        str(root / "current" / "usr" / "share" / "icons" / "hicolor" / "scalable" / "apps" / "io.github.sudosz.pira.svg"))


class InstallerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.key_area = tempfile.TemporaryDirectory(prefix="pira-installer-key-")
        probe = subprocess.run(
            ["openssl", "pkeyutl", "-help"], capture_output=True, text=True, timeout=10
        )
        if "-rawin" not in (probe.stdout + probe.stderr):
            raise unittest.SkipTest("OpenSSL with Ed25519 -rawin is required for fixture signing")
        cls.signer = Signer(cls.key_area.name)

    @classmethod
    def tearDownClass(cls):
        cls.key_area.cleanup()

    def new_fixture(self, **kwargs):
        area = tempfile.TemporaryDirectory(prefix="pira-installer-fixture-")
        self.addCleanup(area.cleanup)
        fixture = Fixture(Path(area.name), self.signer, **kwargs)
        fixture.area = area
        fixture.start()
        self.addCleanup(fixture.stop)
        return fixture

    def env_for(self, fixture, extra=None):
        env = {
            k: v for k, v in os.environ.items()
            if not k.startswith("PIRA_") and k not in {
                "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME",
                "XDG_STATE_HOME", "XDG_RUNTIME_DIR", "HOME", "TMPDIR",
            }
        }
        env.update({
            "HOME": str(fixture.home),
            "XDG_DATA_HOME": str(fixture.home / ".local" / "share"),
            "XDG_CONFIG_HOME": str(fixture.home / ".config"),
            "XDG_CACHE_HOME": str(fixture.home / ".cache"),
            "XDG_STATE_HOME": str(fixture.home / ".local" / "state"),
            "TMPDIR": str(fixture.work / "tmp"),
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "PIRA_INSTALL_TEST": "1",
            "PIRA_RELEASE_BASE_URL": fixture.base_url,
            "PIRA_TEST_RELEASE_MANIFEST_SHA256": fixture.hashes["release_manifest"],
            "PIRA_TEST_MANIFEST_SHA256": fixture.hashes["manifest"],
            "PIRA_TEST_PUBKEY_SHA256": fixture.hashes["pubkey"],
            "PIRA_TEST_LINUX_SHA256": fixture.hashes["linux"],
            "PIRA_TEST_MAC_ARM64_SHA256": fixture.hashes["mac_arm64"],
            "PIRA_TEST_MAC_X86_64_SHA256": fixture.hashes["mac_x86_64"],
            "PIRA_TEST_GLIBC_VERSION": "2.39",
        })
        if extra:
            for key, value in extra.items():
                if value is None:
                    env.pop(key, None)
                else:
                    env[key] = value
        return env

    def run_script(self, fixture, args=(), env_extra=None, timeout=45):
        return subprocess.run(
            ["bash", str(INSTALL), *args], env=self.env_for(fixture, env_extra),
            capture_output=True, text=True, timeout=timeout,
        )

    def run_curl_pipe(self, fixture, args=(), env_extra=None, timeout=45):
        url = f"{fixture.base_url}/install.sh"
        command = f"curl -fsSL {shlex.quote(url)} | bash"
        if args:
            command += " -s -- " + " ".join(shlex.quote(arg) for arg in args)
        return subprocess.run(
            ["bash", "-c", command], env=self.env_for(fixture, env_extra),
            capture_output=True, text=True, timeout=timeout,
        )

    def seed_linux_install(self, fixture, version=OLD_VERSION, commit=OLD_COMMIT, sha=OLD_SHA):
        home = fixture.home
        root = home / ".local" / "opt" / "pira"
        version_dir = root / "versions" / version
        provenance = signed_provenance(
            self.signer, version, commit, f"pira-{version}-linux-amd64.tar.gz", sha
        )
        write_linux_version(
            version_dir, version, marker="v2", commit=commit, asset_sha=sha,
            provenance=provenance,
        )
        (root / "current").symlink_to(f"versions/{version}")
        seed_links(home, root, version)
        (home / ".config" / "pira").mkdir(parents=True, exist_ok=True)
        (home / ".config" / "pira" / "appearance.json").write_text('{"dark":false}\n')
        return root, version_dir

    def assert_user_data_intact(self, fixture):
        self.assertEqual((fixture.home / ".config" / "pira" / "appearance.json").read_text(), '{"dark":false}\n')

    def test_curl_pipe_fresh_install_preserves_app_data_and_is_idempotent(self):
        fixture = self.new_fixture()
        (fixture.home / ".config" / "pira").mkdir(parents=True)
        (fixture.home / ".config" / "pira" / "appearance.json").write_text('{"dark":false}\n')
        app_data = fixture.home / ".local" / "share" / "pira"
        app_data.mkdir(parents=True)
        (app_data / "app-data.json").write_text('{"user":"data"}\n')
        applications = fixture.home / ".local" / "share" / "applications"
        applications.mkdir(parents=True, exist_ok=True)
        (applications / "other.desktop").write_text("[Desktop Entry]\nName=Other\n")

        result = self.run_curl_pipe(fixture)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"Installed Pira {VERSION}", result.stdout)
        self.assertIn("No sudo was used", result.stdout)

        root = fixture.home / ".local" / "opt" / "pira"
        self.assertEqual(os.readlink(root / "current"), f"versions/{VERSION}")
        marker = (root / "versions" / VERSION / MARKER).read_text()
        self.assertIn("schema=pira-user-install-v2\n", marker)
        self.assertIn(f"version={VERSION}\n", marker)
        self.assertIn(f"commit={COMMIT}\n", marker)
        self.assertIn(f"asset=pira-{VERSION}-linux-amd64.tar.gz\n", marker)
        self.assertIn(f"sha256={fixture.hashes['linux']}\n", marker)
        self.assertIn("platform=linux-amd64\n", marker)
        self.assertIn("trust=signed-release-manifest-v1\n", marker)
        self.assertIn("provenance_dir=.pira-provenance\n", marker)
        self.assertIn(f"release_manifest_sha256={fixture.hashes['release_manifest']}\n", marker)
        self.assertIn(f"pubkey_sha256={fixture.hashes['pubkey']}\n", marker)
        files_manifest = root / "versions" / VERSION / FILES_MANIFEST
        self.assertIn("files_manifest_sha256=" + file_sha(files_manifest) + "\n", marker)
        manifest_lines = files_manifest.read_text().splitlines()
        self.assertTrue(any(line.endswith("  usr/bin/pira") for line in manifest_lines))
        self.assertEqual(
            os.readlink(fixture.home / ".local" / "bin" / "pira"),
            str(root / "current" / "usr" / "bin" / "pira"),
        )
        desktop_path = applications / "io.github.sudosz.pira.desktop"
        icon_path = fixture.home / ".local" / "share" / "icons" / "hicolor" / "scalable" / "apps" / "io.github.sudosz.pira.svg"
        self.assertTrue(desktop_path.is_file() and not desktop_path.is_symlink())
        self.assertTrue(icon_path.is_file() and not icon_path.is_symlink())
        desktop = desktop_path.read_text()
        self.assertIn(f'Exec="{root}/current/usr/bin/pira-desktop"', desktop)
        self.assertIn(f"Icon={icon_path}", desktop)
        self.assertIn("StartupWMClass=io.github.sudosz.pira", desktop)
        self.assertEqual(file_sha(icon_path), file_sha(ROOT / "packaging/linux/io.github.sudosz.pira.svg"))
        version = subprocess.run(
            [str(fixture.home / ".local" / "bin" / "pira"), "--version"],
            capture_output=True, text=True, timeout=10,
        )
        self.assertIn(VERSION, version.stdout)
        self.assertEqual((fixture.home / ".local" / "share" / "pira" / "app-data.json").read_text(), '{"user":"data"}\n')
        self.assertEqual((applications / "other.desktop").read_text(), "[Desktop Entry]\nName=Other\n")
        self.assert_user_data_intact(fixture)

        before = len([path for path in fixture.requests if path != "/install.sh"])
        rerun = self.run_curl_pipe(fixture)
        self.assertEqual(rerun.returncode, 0, rerun.stderr)
        self.assertIn("already installed", rerun.stdout)
        after = len([path for path in fixture.requests if path != "/install.sh"])
        self.assertEqual(after, before, "idempotent rerun should not download the release")
        self.assert_user_data_intact(fixture)

    def test_same_version_tamper_fails_before_launch(self):
        fixture = self.new_fixture()
        result = self.run_curl_pipe(fixture)
        self.assertEqual(result.returncode, 0, result.stderr)
        root = fixture.home / ".local" / "opt" / "pira"
        installed = root / "versions" / VERSION / "usr" / "bin" / "pira"
        installed.write_text("#!/bin/sh\ntouch \"$HOME/pwned\"\nprintf 'pira tampered\\n'\n")
        installed.chmod(0o755)
        before = len(fixture.requests)
        rerun = self.run_script(fixture)
        self.assertNotEqual(rerun.returncode, 0)
        self.assertIn("payload digest mismatch", rerun.stderr)
        self.assertFalse((fixture.home / "pwned").exists())
        self.assertEqual(len(fixture.requests), before)
        self.assertEqual(os.readlink(root / "current"), f"versions/{VERSION}")

    def test_linux_upgrade_rollback_and_old_commit_trust(self):
        fixture = self.new_fixture()
        root, old_dir = self.seed_linux_install(fixture)

        result = self.run_script(fixture)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"Updated from {OLD_VERSION}", result.stdout)
        self.assertEqual(os.readlink(root / "current"), f"versions/{VERSION}")
        self.assertEqual(os.readlink(root / "previous"), f"versions/{OLD_VERSION}")
        self.assertTrue(old_dir.is_dir())
        installed = subprocess.run(
            [str(fixture.home / ".local" / "bin" / "pira"), "--version"],
            capture_output=True, text=True, timeout=10,
        )
        self.assertIn(VERSION, installed.stdout)
        self.assert_user_data_intact(fixture)

        rollback = self.run_script(fixture, args=["--rollback"])
        self.assertEqual(rollback.returncode, 0, rollback.stderr)
        self.assertIn("Rolled back", rollback.stdout)
        self.assertEqual(os.readlink(root / "current"), f"versions/{OLD_VERSION}")
        self.assertEqual(os.readlink(root / "previous"), f"versions/{VERSION}")
        restored = subprocess.run(
            [str(fixture.home / ".local" / "bin" / "pira"), "--version"],
            capture_output=True, text=True, timeout=10,
        )
        self.assertIn(OLD_VERSION, restored.stdout)
        self.assert_user_data_intact(fixture)

    def test_rollback_tampered_previous_fails_before_launch(self):
        fixture = self.new_fixture()
        root, _ = self.seed_linux_install(fixture)
        result = self.run_script(fixture)
        self.assertEqual(result.returncode, 0, result.stderr)
        old_binary = root / "versions" / OLD_VERSION / "usr" / "bin" / "pira"
        old_binary.write_text("#!/bin/sh\ntouch \"$HOME/pwned\"\nprintf 'pira tampered\\n'\n")
        old_binary.chmod(0o755)
        rollback = self.run_script(fixture, args=["--rollback"])
        self.assertNotEqual(rollback.returncode, 0)
        self.assertIn("payload digest mismatch", rollback.stderr)
        self.assertFalse((fixture.home / "pwned").exists())
        self.assertEqual(os.readlink(root / "current"), f"versions/{VERSION}")
        self.assertEqual(os.readlink(root / "previous"), f"versions/{OLD_VERSION}")

    def test_tampered_legacy_v1_sentinel_never_executed_and_legacy_untouched(self):
        fixture = self.new_fixture()
        home = fixture.home
        legacy = home / ".local" / "share" / "pira"
        sentinel = b"#!/bin/sh\ntouch \"$HOME/legacy-executed\"\nprintf 'pira tampered-legacy\\n'\n"
        write_linux_version(
            legacy / "versions" / OLD_VERSION, OLD_VERSION, marker="v1",
            commit=OLD_COMMIT, asset_sha=OLD_SHA, pira_script=sentinel,
        )
        (legacy / "current").symlink_to(f"versions/{OLD_VERSION}")
        seed_links(home, legacy, OLD_VERSION)
        (legacy / "app-data.json").write_text('{"keep":"legacy app data"}\n')
        (home / ".config" / "pira").mkdir(parents=True)
        (home / ".config" / "pira" / "appearance.json").write_text('{"dark":false}\n')
        legacy_before = {str(p.relative_to(legacy)): file_sha(p) for p in legacy.rglob("*") if p.is_file()}
        legacy_links = {
            "bin": os.readlink(home / ".local" / "bin" / "pira"),
            "desktop": os.readlink(home / ".local" / "share" / "applications" / "io.github.sudosz.pira.desktop"),
        }

        result = self.run_curl_pipe(fixture)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"Installed Pira {VERSION}", result.stdout)
        self.assertIn("legacy Pira path", result.stdout)
        new_root = home / ".local" / "opt" / "pira"
        self.assertEqual(os.readlink(new_root / "current"), f"versions/{VERSION}")
        self.assertFalse((new_root / "previous").exists())
        self.assertFalse((new_root / "versions" / OLD_VERSION).exists())
        self.assertEqual(os.readlink(home / ".local" / "bin" / "pira"), str(new_root / "current" / "usr" / "bin" / "pira"))
        self.assertNotEqual(os.readlink(home / ".local" / "bin" / "pira"), legacy_links["bin"])
        # Legacy payload, links recorded before, markers, and app data are untouched.
        self.assertEqual((legacy / "app-data.json").read_text(), '{"keep":"legacy app data"}\n')
        self.assertEqual(
            {str(p.relative_to(legacy)): file_sha(p) for p in legacy.rglob("*") if p.is_file()},
            legacy_before,
        )
        self.assertTrue((legacy / "versions" / OLD_VERSION / LEGACY_MARKER).is_file())
        self.assertFalse((home / "legacy-executed").exists())
        self.assert_user_data_intact(fixture)

        rollback = self.run_script(fixture, args=["--rollback"])
        self.assertNotEqual(rollback.returncode, 0)
        self.assertIn("no previous Pira version", rollback.stderr)
        self.assertFalse((home / "legacy-executed").exists())
        self.assertEqual(
            {str(p.relative_to(legacy)): file_sha(p) for p in legacy.rglob("*") if p.is_file()},
            legacy_before,
        )

    def test_markerless_new_root_rejected_and_legacy_left_untouched(self):
        with self.subTest("new root markerless current"):
            fixture = self.new_fixture()
            root = fixture.home / ".local" / "opt" / "pira"
            version_dir = root / "versions" / OLD_VERSION
            write_linux_version(version_dir, OLD_VERSION, marker="none")
            (root / "current").symlink_to(f"versions/{OLD_VERSION}")
            result = self.run_script(fixture)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("markerless", result.stderr)
            self.assertEqual(os.readlink(root / "current"), f"versions/{OLD_VERSION}")

        with self.subTest("legacy markerless current preserved"):
            fixture = self.new_fixture()
            legacy = fixture.home / ".local" / "share" / "pira"
            version_dir = legacy / "versions" / OLD_VERSION
            sentinel = b"#!/bin/sh\ntouch \"$HOME/legacy-executed\"\nexit 1\n"
            write_linux_version(version_dir, OLD_VERSION, marker="none", pira_script=sentinel)
            (legacy / "current").symlink_to(f"versions/{OLD_VERSION}")
            (legacy / "app-data.json").write_text("keep\n")
            before = {str(p.relative_to(legacy)): file_sha(p) for p in legacy.rglob("*") if p.is_file()}
            result = self.run_script(fixture)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((legacy / "app-data.json").read_text(), "keep\n")
            self.assertEqual(
                {str(p.relative_to(legacy)): file_sha(p) for p in legacy.rglob("*") if p.is_file()},
                before,
            )
            self.assertFalse((fixture.home / "legacy-executed").exists())
            new_root = fixture.home / ".local" / "opt" / "pira"
            self.assertEqual(os.readlink(new_root / "current"), f"versions/{VERSION}")

    def test_linux_failure_after_activation_rolls_back(self):
        fixture = self.new_fixture(linux_mode="stale_output")
        root, old_dir = self.seed_linux_install(fixture)

        result = self.run_script(fixture)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("version differs", result.stderr)
        self.assertEqual(os.readlink(root / "current"), f"versions/{OLD_VERSION}")
        self.assertFalse((root / "previous").exists())
        self.assertFalse((root / "versions" / VERSION).exists())
        self.assertTrue(old_dir.is_dir())
        desktop_path = fixture.home / ".local" / "share" / "applications" / "io.github.sudosz.pira.desktop"
        icon_path = fixture.home / ".local" / "share" / "icons" / "hicolor" / "scalable" / "apps" / "io.github.sudosz.pira.svg"
        self.assertTrue(desktop_path.is_symlink())
        self.assertTrue(icon_path.is_symlink())
        restored = subprocess.run(
            [str(fixture.home / ".local" / "bin" / "pira"), "--version"],
            capture_output=True, text=True, timeout=10,
        )
        self.assertIn(OLD_VERSION, restored.stdout)
        self.assert_user_data_intact(fixture)

    def test_linux_integrity_dependency_and_downgrade_fail_closed(self):
        with self.subTest("archive hash mismatch"):
            fixture = self.new_fixture()
            archive = fixture.release / f"pira-{VERSION}-linux-amd64.tar.gz"
            archive.write_bytes(archive.read_bytes() + b"tampered")
            result = self.run_script(fixture)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("SHA-256 mismatch", result.stderr)
            self.assertFalse((fixture.home / ".local" / "opt" / "pira").exists())
            self.assertFalse((fixture.home / ".local" / "bin" / "pira").exists())

        with self.subTest("manifest signature failure"):
            fixture = self.new_fixture()
            manifest = fixture.release_manifest_path
            tampered = manifest.read_bytes().replace(b"fixture-release", b"tampered-release")
            manifest.write_bytes(tampered)
            fixture.hashes["release_manifest"] = file_sha(manifest)
            result = self.run_script(fixture)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("signature verification failed", result.stderr)
            self.assertFalse((fixture.home / ".local" / "opt" / "pira").exists())

        with self.subTest("missing runtime dependency hint"):
            fixture = self.new_fixture(linux_mode="bad_shebang")
            (fixture.home / ".config" / "pira").mkdir(parents=True)
            (fixture.home / ".config" / "pira" / "appearance.json").write_text('{"dark":false}\n')
            result = self.run_script(fixture, env_extra={"PIRA_TEST_DISTRO_ID": "arch"})
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Pira CLI failed to start", result.stderr)
            self.assertIn("pacman -S --needed libxcb libxkbcommon libxkbcommon-x11", result.stderr)
            self.assertFalse((fixture.home / ".local" / "opt" / "pira").exists())
            self.assert_user_data_intact(fixture)

        with self.subTest("glibc too old before download"):
            fixture = self.new_fixture()
            result = self.run_script(fixture, env_extra={"PIRA_TEST_GLIBC_VERSION": "2.36"})
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("requires glibc 2.39", result.stderr)
            self.assertEqual(fixture.requests, [])
            self.assertFalse((fixture.home / ".local" / "opt" / "pira").exists())

        with self.subTest("downgrade refused"):
            fixture = self.new_fixture()
            root = fixture.home / ".local" / "opt" / "pira"
            newer = root / "versions" / "0.1.0-alpha.5"
            provenance = signed_provenance(
                self.signer, "0.1.0-alpha.5", OLD_COMMIT,
                "pira-0.1.0-alpha.5-linux-amd64.tar.gz", "b" * 64,
            )
            write_linux_version(
                newer, "0.1.0-alpha.5", marker="v2", commit=OLD_COMMIT,
                asset_sha="b" * 64, provenance=provenance,
            )
            (root / "current").symlink_to("versions/0.1.0-alpha.5")
            result = self.run_script(fixture)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("refusing to downgrade", result.stderr)
            self.assertEqual(fixture.requests, [])
            self.assertEqual(os.readlink(root / "current"), "versions/0.1.0-alpha.5")

    def test_path_overrides_traversal_symlinks_and_root_are_rejected(self):
        cases = []
        def add(name, extra, message, setup=None):
            cases.append((name, extra, message, setup))

        add("root path", {"PIRA_INSTALL_ROOT": "/"}, "filesystem root")
        add("home root", {"HOME": "/"}, "filesystem root")
        add("traversal root", {"PIRA_INSTALL_ROOT": "@HOME@/../outside"}, "path traversal")
        add("outside root", {"PIRA_INSTALL_ROOT": "@OUTSIDE@"}, "must be inside HOME")
        add("app data overlap root", {"PIRA_INSTALL_ROOT": "@HOME@/.local/share/pira"}, "overlaps Pira app data")
        add("outside bin", {"PIRA_BIN_DIR": "@OUTSIDE@"}, "must be inside HOME")
        add("traversal bin", {"PIRA_BIN_DIR": "@HOME@/../bin"}, "path traversal")
        add("app data overlap bin", {"PIRA_BIN_DIR": "@HOME@/.local/share/pira/bin"}, "overlaps Pira app data")
        add("outside XDG data", {"XDG_DATA_HOME": "@OUTSIDE@"}, "must be inside HOME")
        add("traversal XDG data", {"XDG_DATA_HOME": "@HOME@/../data"}, "path traversal")

        for name, extra, message, _ in cases:
            with self.subTest(name):
                fixture = self.new_fixture()
                outside = fixture.work / "outside"
                outside.mkdir(exist_ok=True)
                (fixture.home / ".local" / "share" / "pira").mkdir(parents=True, exist_ok=True)
                (fixture.home / ".local" / "share" / "pira" / "keep").write_text("keep\n")
                expanded = {
                    k: v.replace("@HOME@", str(fixture.home)).replace("@OUTSIDE@", str(outside))
                    for k, v in extra.items()
                }
                result = self.run_script(fixture, env_extra=expanded)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)
                self.assertEqual(fixture.requests, [])
                self.assertEqual((fixture.home / ".local" / "share" / "pira" / "keep").read_text(), "keep\n")
                self.assertFalse((outside / "pira").exists())

        with self.subTest("symlink outside root"):
            fixture = self.new_fixture()
            outside = fixture.work / "outside"
            outside.mkdir()
            (fixture.home / "evil-link").symlink_to(outside)
            result = self.run_script(
                fixture, env_extra={"PIRA_INSTALL_ROOT": str(fixture.home / "evil-link" / "pira")}
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("must be inside HOME", result.stderr)
            self.assertFalse((outside / "pira").exists())

        with self.subTest("symlink root itself"):
            fixture = self.new_fixture()
            target = fixture.home / "real-root"
            target.mkdir()
            (fixture.home / "root-link").symlink_to(target)
            result = self.run_script(
                fixture, env_extra={"PIRA_INSTALL_ROOT": str(fixture.home / "root-link")}
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("must not be a symbolic link", result.stderr)
            self.assertFalse((target / "current").exists())

    def test_unsupported_platforms_and_unmanaged_links(self):
        fixture = self.new_fixture()
        result = self.run_script(fixture, env_extra={"PIRA_TEST_UNAME_M": "aarch64"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unsupported Linux architecture: aarch64", result.stderr)
        self.assertFalse((fixture.home / ".local" / "opt" / "pira").exists())

        result = self.run_script(fixture, env_extra={"PIRA_TEST_UNAME_S": "MINGW64_NT"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("PowerShell installer", result.stderr)

        result = self.run_script(
            fixture, env_extra={"PIRA_TEST_UNAME_S": "Darwin", "PIRA_TEST_UNAME_M": "ppc64"}
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unsupported macOS architecture: ppc64", result.stderr)

        bin_dir = fixture.home / ".local" / "bin"
        bin_dir.mkdir(parents=True)
        user_file = bin_dir / "pira"
        user_file.write_text("user-owned launcher\n")
        result = self.run_script(fixture)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("refusing to overwrite existing file", result.stderr)
        self.assertEqual(user_file.read_text(), "user-owned launcher\n")
        self.assertFalse((fixture.home / ".local" / "opt" / "pira" / "current").exists())

        user_file.unlink()
        user_file.symlink_to("/tmp/unmanaged-pira-target")
        result = self.run_script(fixture)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unmanaged symbolic link", result.stderr)
        self.assertEqual(os.readlink(user_file), "/tmp/unmanaged-pira-target")

    def test_current_marker_must_match_pinned_provenance(self):
        for field, value, message in (
            ("commit", "f" * 40, "current install marker commit differs from pinned release"),
            ("pubkey_sha256", "0" * 64, "install marker public key differs from pinned release signer"),
            ("release_manifest_sha256", "0" * 64, "current install marker release manifest differs from pinned release"),
            ("sha256", "0" * 64, "current install marker asset digest differs from pinned release"),
            ("trust", "migrated-legacy-v1", "install marker trust basis is invalid"),
        ):
            with self.subTest(field):
                fixture = self.new_fixture()
                result = self.run_curl_pipe(fixture)
                self.assertEqual(result.returncode, 0, result.stderr)
                marker = fixture.home / ".local" / "opt" / "pira" / "versions" / VERSION / MARKER
                lines = []
                for line in marker.read_text().splitlines():
                    if line.startswith(field + "="):
                        lines.append(f"{field}={value}")
                    else:
                        lines.append(line)
                marker.write_text("\n".join(lines) + "\n")
                before = len(fixture.requests)
                rerun = self.run_script(fixture)
                self.assertNotEqual(rerun.returncode, 0)
                self.assertIn(message, rerun.stderr)
                self.assertEqual(len(fixture.requests), before)

    def test_rollback_rejects_old_version_signed_by_attacker_key(self):
        fixture = self.new_fixture()
        result = self.run_curl_pipe(fixture)
        self.assertEqual(result.returncode, 0, result.stderr)
        root = fixture.home / ".local" / "opt" / "pira"
        attacker_area = tempfile.TemporaryDirectory(prefix="pira-attacker-key-")
        self.addCleanup(attacker_area.cleanup)
        attacker = Signer(attacker_area.name)
        sentinel = b"#!/bin/sh\ntouch \"$HOME/attacker-executed\"\nprintf 'pira attacker\\n'\n"
        provenance = signed_provenance(
            attacker, OLD_VERSION, OLD_COMMIT,
            f"pira-{OLD_VERSION}-linux-amd64.tar.gz", OLD_SHA,
        )
        write_linux_version(
            root / "versions" / OLD_VERSION, OLD_VERSION, marker="v2",
            commit=OLD_COMMIT, asset_sha=OLD_SHA, provenance=provenance,
            pira_script=sentinel,
        )
        (root / "previous").symlink_to(f"versions/{OLD_VERSION}")
        rollback = self.run_script(fixture, args=["--rollback"])
        self.assertNotEqual(rollback.returncode, 0)
        self.assertIn("public key differs from pinned release signer", rollback.stderr)
        self.assertFalse((fixture.home / "attacker-executed").exists())
        self.assertEqual(os.readlink(root / "current"), f"versions/{VERSION}")
        self.assertEqual(os.readlink(root / "previous"), f"versions/{OLD_VERSION}")

    def test_rollback_requires_genuine_signed_provenance(self):
        with self.subTest("tampered old provenance signature"):
            fixture = self.new_fixture()
            root, _ = self.seed_linux_install(fixture)
            result = self.run_script(fixture)
            self.assertEqual(result.returncode, 0, result.stderr)
            sig = root / "versions" / OLD_VERSION / ".pira-provenance" / "release-manifest.sig"
            sig.write_bytes(b"\x00" * 64)
            rollback = self.run_script(fixture, args=["--rollback"])
            self.assertNotEqual(rollback.returncode, 0)
            self.assertIn("signed release provenance signature verification failed", rollback.stderr)
            self.assertEqual(os.readlink(root / "current"), f"versions/{VERSION}")
            self.assertFalse((fixture.home / "pwned").exists())

        with self.subTest("invented migrated trust rejected during rollback"):
            fixture = self.new_fixture()
            root, _ = self.seed_linux_install(fixture)
            result = self.run_script(fixture)
            self.assertEqual(result.returncode, 0, result.stderr)
            marker = root / "versions" / OLD_VERSION / MARKER
            marker.write_text(marker.read_text().replace(
                "trust=signed-release-manifest-v1", "trust=migrated-legacy-v1"
            ))
            rollback = self.run_script(fixture, args=["--rollback"])
            self.assertNotEqual(rollback.returncode, 0)
            self.assertIn("install marker trust basis is invalid", rollback.stderr)
            self.assertEqual(os.readlink(root / "current"), f"versions/{VERSION}")

    def test_darwin_review_fixtures_and_arch_checks(self):
        for arch in ("arm64", "x86_64"):
            fixture = self.new_fixture()
            result = self.run_script(
                fixture, args=["--review"],
                env_extra={"PIRA_TEST_UNAME_S": "Darwin", "PIRA_TEST_UNAME_M": arch},
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("Review only; nothing installed", result.stdout)
            self.assertIn("unsigned and not notarized", result.stdout)
            self.assertIn("Gatekeeper", result.stdout)
            self.assertFalse((fixture.home / ".local").exists())

        fixture = self.new_fixture(mac_arch="arm64", mac_buildinfo_arch="x86_64")
        result = self.run_script(
            fixture, args=["--review"],
            env_extra={"PIRA_TEST_UNAME_S": "Darwin", "PIRA_TEST_UNAME_M": "arm64"},
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("BUILD-INFO architecture differs", result.stderr)

        fixture = self.new_fixture(mac_arch="arm64", mac_header_arch="x86_64")
        result = self.run_script(
            fixture, args=["--review"],
            env_extra={"PIRA_TEST_UNAME_S": "Darwin", "PIRA_TEST_UNAME_M": "arm64"},
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("has architecture x86_64, expected arm64", result.stderr)

    def test_macos_quarantine_and_gatekeeper_handling(self):
        script = INSTALL.read_text()
        self.assertIn("macos_preserve_quarantine", script)
        self.assertIn("xattr -w com.apple.quarantine", script)
        self.assertIn("xattr -p com.apple.quarantine", script)
        for forbidden in ("xattr -d", "xattr -c", "xattr -s", "spctl --master-disable"):
            self.assertNotIn(forbidden, script)
        self.assertIn("does not bypass Gatekeeper or remove quarantine", script)

    def test_linux_desktop_icon_fixture_resolution_and_repair(self):
        fixture = self.new_fixture()
        result = self.run_curl_pipe(fixture)
        self.assertEqual(result.returncode, 0, result.stderr)
        home = fixture.home
        root = home / ".local" / "opt" / "pira"
        desktop_path = home / ".local" / "share" / "applications" / "io.github.sudosz.pira.desktop"
        icon_path = home / ".local" / "share" / "icons" / "hicolor" / "scalable" / "apps" / "io.github.sudosz.pira.svg"
        self.assertTrue(desktop_path.is_file() and not desktop_path.is_symlink())
        self.assertTrue(icon_path.is_file() and not icon_path.is_symlink())
        desktop_lines = desktop_path.read_text().splitlines()
        fields = {}
        for line in desktop_lines:
            if "=" in line:
                key, value = line.split("=", 1)
                self.assertNotIn(key, fields, f"duplicate desktop key: {key}")
                fields[key] = value
        self.assertEqual(fields.get("Type"), "Application")
        self.assertEqual(fields.get("Icon"), str(icon_path))
        self.assertEqual(fields.get("StartupWMClass"), "io.github.sudosz.pira")
        self.assertEqual(fields.get("Exec"), f'"{root}/current/usr/bin/pira-desktop"')
        exec_path = shlex.split(fields["Exec"])[0]
        self.assertEqual(exec_path, str(root / "current" / "usr" / "bin" / "pira-desktop"))
        self.assertTrue(os.access(exec_path, os.X_OK))
        self.assertIn(f'\"io.github.sudosz.pira\"', (ROOT / "apps/desktop/src/workspace.rs").read_text())
        self.assertIn(f'\"io.github.sudosz.pira\"', (ROOT / "apps/desktop/src/view/transfer_window.rs").read_text())
        self.assertEqual(file_sha(icon_path), file_sha(ROOT / "packaging/linux/io.github.sudosz.pira.svg"))
        svg = ET.parse(icon_path).getroot()
        self.assertTrue(svg.tag.endswith("svg"))
        self.assertEqual(svg.attrib.get("viewBox"), "0 0 64 64")
        self.assertEqual(os.stat(desktop_path).st_uid, os.getuid())
        self.assertEqual(os.stat(icon_path).st_uid, os.getuid())

        # Simulate the old symlink layout and verify a same-version rerun repairs it without downloading.
        for path, rel in (
            (desktop_path, "usr/share/applications/io.github.sudosz.pira.desktop"),
            (icon_path, "usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg"),
        ):
            path.unlink()
            path.symlink_to(str(root / "versions" / VERSION / rel))
        before = len([p for p in fixture.requests if p != "/install.sh"])
        repaired = self.run_script(fixture)
        self.assertEqual(repaired.returncode, 0, repaired.stderr)
        self.assertIn("already installed", repaired.stdout)
        self.assertFalse(desktop_path.is_symlink())
        self.assertFalse(icon_path.is_symlink())
        self.assertEqual(file_sha(icon_path), file_sha(ROOT / "packaging/linux/io.github.sudosz.pira.svg"))
        self.assertIn("StartupWMClass=io.github.sudosz.pira", desktop_path.read_text())
        after = len([p for p in fixture.requests if p != "/install.sh"])
        self.assertEqual(after, before)

    def test_unmanaged_desktop_or_icon_file_is_not_overwritten(self):
        for rel in (
            ".local/share/applications/io.github.sudosz.pira.desktop",
            ".local/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg",
        ):
            with self.subTest(rel):
                fixture = self.new_fixture()
                path = fixture.home / rel
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("user-owned file\n")
                result = self.run_script(fixture)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("refusing to overwrite unmanaged", result.stderr)
                self.assertEqual(path.read_text(), "user-owned file\n")
                self.assertFalse((fixture.home / ".local" / "opt" / "pira" / "current").exists())

    def test_powershell_entrypoint_is_verified(self):
        ps = (ROOT / "install.ps1").read_text()
        shell = (ROOT / "install.sh").read_text()
        self.assertIn("https://raw.githubusercontent.com/sudosz/pira/main/install.ps1", shell)
        self.assertNotIn("https://raw.githubusercontent.com/sudosz/pira/install/", shell)
        for value in (
            VERSION, COMMIT,
            "78bf0875af9791e443c5ad89df61faf541c9bbbdcb68fb196f60c9618ae54adf",
            "e6428da4640fb4a7370225f6f31cab5809f6057b3a32d41a753656126004c115",
            "11877208", "Pira-Windows-x64-release.zip",
        ):
            self.assertIn(value, ps)
        self.assertIn("param([switch]$Alpha,[switch]$Review,[switch]$Rollback)", ps)
        self.assertNotIn("if (-not $Alpha)", ps)
        self.assertNotIn("raw.githubusercontent.com", ps)
        self.assertNotIn("Invoke-Expression", ps)
        self.assertIn("Legacy or markerless Pira version cannot be verified", ps)
        self.assertIn("$marker.commit -cne $commit", ps)
        self.assertIn("$marker.releaseManifestSha256 -cne $releaseManifestHash", ps)
        self.assertIn("pira-portable-version-v2", ps)
        self.assertIn("Assert-VersionMarker $dest $version $hash", ps)
        self.assertIn("Pira (Alpha).lnk", ps)
        self.assertIn("Zone.Identifier", ps)


if __name__ == "__main__":
    unittest.main()
