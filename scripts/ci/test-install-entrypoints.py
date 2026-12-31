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

ROOT = Path(__file__).resolve().parents[2]
INSTALL = ROOT / "install.sh"
VERSION = "0.1.0-alpha.4"
COMMIT = "d330c13828fecb23badfb53c9edabbecf35c2b2b"
TOP = f"pira-{VERSION}-linux-amd64"
MARKER = ".pira-install-v1"
OLD_VERSION = "0.1.0-alpha.3"
OLD_SHA = "a" * 64


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def file_sha(path):
    return sha256(Path(path).read_bytes())


def openssl(*args, input_bytes=None):
    result = subprocess.run(
        ["openssl", *args], input=input_bytes, capture_output=True, check=True, timeout=20
    )
    return result.stdout


class Signer:
    def __init__(self, work):
        self.work = Path(work)
        self.key = self.work / "key.pem"
        openssl("genpkey", "-algorithm", "ED25519", "-out", str(self.key))
        self.der = self.work / "pub.der"
        openssl("pkey", "-in", str(self.key), "-pubout", "-outform", "DER", "-out", str(self.der))
        self.pub_sha = file_sha(self.der)

    def sign(self, path):
        openssl(
            "pkeyutl", "-sign", "-inkey", str(self.key), "-rawin",
            "-in", str(path), "-out", str(path.with_suffix(".sig")),
        )


class Fixture:
    def __init__(self, work, signer, *, linux_mode="normal", mac_arch="both",
                 mac_header_arch=None, stamp=None):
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
        self.signer = signer
        self.pub_path.write_bytes(signer.der.read_bytes())
        self.manifest_path.write_bytes(json.dumps({"version": VERSION, "commit": COMMIT}).encode() + b"\n")
        self._write_linux_archive(mac_arch, mac_header_arch)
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

    def _write_linux_archive(self, mac_arch, mac_header_arch):
        mac_arch_entries = ["arm64", "x86_64"] if mac_arch == "both" else [mac_arch]
        for arch in mac_arch_entries:
            name = f"Pira-macOS-{arch}-release.tar.gz"
            header_arch = mac_header_arch or arch
            self._mac_tar(self.release / name, arch, header_arch)
        self._linux_tar(self.release / f"pira-{VERSION}-linux-amd64.tar.gz")

    def _add_file(self, archive, name, data, mode=0o644):
        info = tarfile.TarInfo(name)
        info.size = len(data)
        info.mode = mode
        info.uid = 0
        info.gid = 0
        info.mtime = 0
        archive.addfile(info, io.BytesIO(data))

    def _linux_tar(self, path):
        pira = b"#!/bin/sh\nprintf 'pira " + VERSION.encode() + b"\\n'\n"
        desktop = b"#!/bin/sh\nprintf 'pira-desktop fixture\\n'\n"
        files = {
            "usr/bin/pira": (pira, 0o755),
            "usr/bin/pira-desktop": (desktop, 0o755),
            "usr/share/applications/io.github.sudosz.pira.desktop": (
                b"[Desktop Entry]\nType=Application\nName=Pira\nExec=pira-desktop\n"
                b"Icon=io.github.sudosz.pira\nTerminal=false\n", 0o644),
            "usr/share/icons/hicolor/scalable/apps/io.github.sudosz.pira.svg": (
                b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n", 0o644),
            "usr/share/doc/pira/LICENSE": (b"fixture license\n", 0o644),
            "usr/share/doc/pira/README.md": (b"fixture readme\n", 0o644),
        }
        with tarfile.open(path, "w:gz") as archive:
            for name, (data, mode) in files.items():
                self._add_file(archive, f"{TOP}/{name}", data, mode)

    def _mac_tar(self, path, arch, header_arch):
        header = bytes.fromhex("cffaedfe0c000001" if header_arch == "arm64" else "cffaedfe07000001")
        info = json.dumps({
            "commit": COMMIT, "arch": arch, "profile": "release",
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
        if mode == "normal":
            return
        if mode == "bad_shebang":
            pira = b"#!/nonexistent\nprintf 'pira " + VERSION.encode() + b"\\n'\n"
        elif mode == "stale_output":
            pira = (b"#!/bin/sh\ncase \"$0\" in\n"
                    b"  *linux-extract/*) printf 'pira " + VERSION.encode() + b"\\n' ;;\n"
                    b"  *) printf 'pira wrong-version\\n' ;;\n"
                    b"esac\n")
        else:
            raise ValueError(mode)
        files = {}
        with tarfile.open(path, "r:gz") as archive:
            for item in archive.getmembers():
                files[item.name] = (archive.extractfile(item).read(), item.mode)
        files[f"{TOP}/usr/bin/pira"] = (pira, 0o755)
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

    def seed_linux_install(self, fixture, version=OLD_VERSION, sha=OLD_SHA):
        home = fixture.home
        root = home / ".local" / "share" / "pira"
        version_dir = root / "versions" / version
        (version_dir / "usr" / "bin").mkdir(parents=True)
        for name in ("pira", "pira-desktop"):
            binary = version_dir / "usr" / "bin" / name
            if name == "pira":
                binary.write_text(f"#!/bin/sh\nprintf 'pira {version}\\n'\n")
            else:
                binary.write_text("#!/bin/sh\nprintf 'pira-desktop old\\n'\n")
            binary.chmod(0o755)
        desktop_dir = version_dir / "usr" / "share" / "applications"
        desktop_dir.mkdir(parents=True)
        (desktop_dir / "io.github.sudosz.pira.desktop").write_text(
            "[Desktop Entry]\nType=Application\nName=Pira\nExec=pira-desktop\n"
        )
        icon_dir = version_dir / "usr" / "share" / "icons" / "hicolor" / "scalable" / "apps"
        icon_dir.mkdir(parents=True)
        (icon_dir / "io.github.sudosz.pira.svg").write_text("<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n")
        (version_dir / MARKER).write_text(
            f"schema=pira-user-install-v1\nversion={version}\ncommit={'e' * 40}\n"
            f"asset=pira-{version}-linux-amd64.tar.gz\nsha256={sha}\nplatform=linux-amd64\n"
        )
        (root / "current").symlink_to(f"versions/{version}")
        bin_dir = home / ".local" / "bin"
        bin_dir.mkdir(parents=True)
        (bin_dir / "pira").symlink_to(str(root / "current" / "usr" / "bin" / "pira"))
        (bin_dir / "pira-desktop").symlink_to(str(root / "current" / "usr" / "bin" / "pira-desktop"))
        applications = home / ".local" / "share" / "applications"
        applications.mkdir(parents=True)
        (applications / "io.github.sudosz.pira.desktop").symlink_to(
            str(root / "current" / "usr" / "share" / "applications" / "io.github.sudosz.pira.desktop"))
        icons = home / ".local" / "share" / "icons" / "hicolor" / "scalable" / "apps"
        icons.mkdir(parents=True)
        (icons / "io.github.sudosz.pira.svg").symlink_to(str(root / "current" / "usr" / "share" / "icons" / "hicolor" / "scalable" / "apps" / "io.github.sudosz.pira.svg"))
        (home / ".config" / "pira").mkdir(parents=True, exist_ok=True)
        (home / ".config" / "pira" / "appearance.json").write_text('{"dark":false}\n')
        return root, version_dir

    def assert_user_data_intact(self, fixture):
        self.assertEqual((fixture.home / ".config" / "pira" / "appearance.json").read_text(), '{"dark":false}\n')

    def test_curl_pipe_fresh_install_and_idempotent(self):
        fixture = self.new_fixture()
        (fixture.home / ".config" / "pira").mkdir(parents=True)
        (fixture.home / ".config" / "pira" / "appearance.json").write_text('{"dark":false}\n')
        applications = fixture.home / ".local" / "share" / "applications"
        applications.mkdir(parents=True)
        (applications / "other.desktop").write_text("[Desktop Entry]\nName=Other\n")

        result = self.run_curl_pipe(fixture)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"Installed Pira {VERSION}", result.stdout)
        self.assertIn("No sudo was used", result.stdout)

        root = fixture.home / ".local" / "share" / "pira"
        self.assertEqual(os.readlink(root / "current"), f"versions/{VERSION}")
        self.assertEqual(
            (root / "versions" / VERSION / MARKER).read_text(),
            f"schema=pira-user-install-v1\nversion={VERSION}\ncommit={COMMIT}\n"
            f"asset=pira-{VERSION}-linux-amd64.tar.gz\nsha256={fixture.hashes['linux']}\n"
            "platform=linux-amd64\n",
        )
        self.assertEqual(
            os.readlink(fixture.home / ".local" / "bin" / "pira"),
            str(root / "current" / "usr" / "bin" / "pira"),
        )
        self.assertEqual(
            os.readlink(applications / "io.github.sudosz.pira.desktop"),
            str(root / "current" / "usr" / "share" / "applications" / "io.github.sudosz.pira.desktop"),
        )
        self.assertEqual(
            os.readlink(fixture.home / ".local" / "share" / "icons" / "hicolor" / "scalable" / "apps" / "io.github.sudosz.pira.svg"),
            str(root / "current" / "usr" / "share" / "icons" / "hicolor" / "scalable" / "apps" / "io.github.sudosz.pira.svg"),
        )
        desktop = (root / "current" / "usr" / "share" / "applications" / "io.github.sudosz.pira.desktop").read_text()
        self.assertIn(f'Exec="{root}/current/usr/bin/pira-desktop"', desktop)
        version = subprocess.run(
            [str(fixture.home / ".local" / "bin" / "pira"), "--version"],
            capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(version.returncode, 0)
        self.assertIn(VERSION, version.stdout)
        self.assertEqual((applications / "other.desktop").read_text(), "[Desktop Entry]\nName=Other\n")
        self.assert_user_data_intact(fixture)

        before = len([path for path in fixture.requests if path != "/install.sh"])
        rerun = self.run_curl_pipe(fixture)
        self.assertEqual(rerun.returncode, 0, rerun.stderr)
        self.assertIn("already installed", rerun.stdout)
        after = len([path for path in fixture.requests if path != "/install.sh"])
        self.assertEqual(after, before, "idempotent rerun should not download the release")
        self.assert_user_data_intact(fixture)

    def test_linux_upgrade_and_rollback(self):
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
            self.assertFalse((fixture.home / ".local" / "share" / "pira").exists())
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
            self.assertFalse((fixture.home / ".local" / "share" / "pira").exists())

        with self.subTest("missing runtime dependency hint"):
            fixture = self.new_fixture(linux_mode="bad_shebang")
            (fixture.home / ".config" / "pira").mkdir(parents=True)
            (fixture.home / ".config" / "pira" / "appearance.json").write_text('{"dark":false}\n')
            result = self.run_script(fixture, env_extra={"PIRA_TEST_DISTRO_ID": "arch"})
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Pira CLI failed to start", result.stderr)
            self.assertIn("pacman -S --needed libxcb libxkbcommon libxkbcommon-x11", result.stderr)
            self.assertFalse((fixture.home / ".local" / "share" / "pira").exists())
            self.assert_user_data_intact(fixture)

        with self.subTest("glibc too old before download"):
            fixture = self.new_fixture()
            result = self.run_script(fixture, env_extra={"PIRA_TEST_GLIBC_VERSION": "2.36"})
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("requires glibc 2.39", result.stderr)
            self.assertEqual(fixture.requests, [])
            self.assertFalse((fixture.home / ".local" / "share" / "pira").exists())

        with self.subTest("downgrade refused"):
            fixture = self.new_fixture()
            root = fixture.home / ".local" / "share" / "pira"
            newer = root / "versions" / "0.1.0-alpha.5"
            (newer / "usr" / "bin").mkdir(parents=True)
            for name in ("pira", "pira-desktop"):
                (newer / "usr" / "bin" / name).write_text("#!/bin/sh\nexit 0\n")
                (newer / "usr" / "bin" / name).chmod(0o755)
            (newer / MARKER).write_text(
                f"schema=pira-user-install-v1\nversion=0.1.0-alpha.5\ncommit={COMMIT}\n"
                f"asset=pira-0.1.0-alpha.5-linux-amd64.tar.gz\nsha256={'b' * 64}\n"
                "platform=linux-amd64\n"
            )
            (root / "current").symlink_to("versions/0.1.0-alpha.5")
            result = self.run_script(fixture)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("refusing to downgrade", result.stderr)
            self.assertEqual(fixture.requests, [])
            self.assertEqual(os.readlink(root / "current"), "versions/0.1.0-alpha.5")

    def test_unsupported_platforms_and_unmanaged_links(self):
        fixture = self.new_fixture()
        result = self.run_script(fixture, env_extra={"PIRA_TEST_UNAME_M": "aarch64"})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unsupported Linux architecture: aarch64", result.stderr)
        self.assertFalse((fixture.home / ".local" / "share" / "pira").exists())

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
        self.assertFalse((fixture.home / ".local" / "share" / "pira" / "current").exists())

    def test_powershell_entrypoint_pins_and_defaults(self):
        ps = (ROOT / "install.ps1").read_text()
        compat = (ROOT / "install-alpha.ps1").read_text()
        for value in (
            VERSION, COMMIT,
            "78bf0875af9791e443c5ad89df61faf541c9bbbdcb68fb196f60c9618ae54adf",
            "e6428da4640fb4a7370225f6f31cab5809f6057b3a32d41a753656126004c115",
            "11877208", "Pira-Windows-x64-release.zip",
        ):
            self.assertIn(value, ps)
        self.assertIn("param([switch]$Alpha,[switch]$Review,[switch]$Rollback)", ps)
        self.assertNotIn("if (-not $Alpha)", ps)
        self.assertIn("https://raw.githubusercontent.com/sudosz/pira/install/install.ps1", compat)
        self.assertIn("Pira (Alpha).lnk", ps)
        self.assertIn("Zone.Identifier", ps)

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
            self.assertFalse((fixture.home / "Library").exists())

        fixture = self.new_fixture()
        arm_path = fixture.release / "Pira-macOS-arm64-release.tar.gz"
        # Change only BUILD-INFO architecture; headers stay arm64.
        with tarfile.open(arm_path, "r:gz") as old, tarfile.open(str(arm_path) + ".tmp", "w:gz") as new:
            for item in old.getmembers():
                data = old.extractfile(item).read()
                if item.name == "BUILD-INFO.json":
                    data = data.replace(b'"arch": "arm64"', b'"arch": "x86_64"')
                info = tarfile.TarInfo(item.name)
                info.size, info.mode, info.uid, info.gid, info.mtime = len(data), item.mode, 0, 0, 0
                new.addfile(info, io.BytesIO(data))
        Path(str(arm_path) + ".tmp").replace(arm_path)
        fixture.hashes["mac_arm64"] = file_sha(arm_path)
        result = self.run_script(
            fixture, args=["--review"],
            env_extra={"PIRA_TEST_UNAME_S": "Darwin", "PIRA_TEST_UNAME_M": "arm64"},
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("BUILD-INFO architecture differs", result.stderr)

        # Rebuild an arm64 metadata archive with x86_64 Mach-O headers.
        fixture = self.new_fixture(mac_arch="arm64", mac_header_arch="x86_64")
        result = self.run_script(
            fixture, args=["--review"],
            env_extra={"PIRA_TEST_UNAME_S": "Darwin", "PIRA_TEST_UNAME_M": "arm64"},
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("has architecture x86_64, expected arm64", result.stderr)


if __name__ == "__main__":
    unittest.main()
