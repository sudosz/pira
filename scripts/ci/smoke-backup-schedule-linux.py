#!/usr/bin/env python3
"""Probe exact guarded Linux unit drafts in a private desktop; never install or run units."""
import argparse
from contextlib import nullcontext
import importlib.util
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import stat
import subprocess
import sys
import tempfile
import time


CONFIG = b"synthetic config for a unit draft; not a real restic repository"
PASSWORD = b"synthetic passphrase; never read during a unit review\n"
SOURCE = b"synthetic source sentinel"
COPY_BUTTONS = ("Copy service draft", "Copy timer draft", "Copy plan JSON")


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=8, **kwargs)


def setup(root):
    for name in ("bin", "home", "config", "data", "cache", "state", "runtime", "repo",
                 "source space", "second source"):
        (root / name).mkdir(mode=0o700)
    prefs = root / "config/pira"
    prefs.mkdir(mode=0o700)
    (prefs / "appearance.json").write_text('{"theme_mode":"light","motion":false}')
    (prefs / "skip-intro").touch()
    (root / "repo/config").write_bytes(CONFIG)
    (root / "private password").write_bytes(PASSWORD)
    (root / "private password").chmod(0o600)
    for folder in ("source space", "second source"):
        (root / folder / "sentinel").write_bytes(SOURCE)
    # Every PATH-based scheduler/provider request and the explicitly named CLI
    # would leave a private marker and fail. No injected executable can run
    # restic or systemd; the isolated session also lacks a system-bus route.
    shim = """#!/usr/bin/python3
from pathlib import Path
root = Path(__file__).resolve().parent.parent
with (root / "forbidden-calls").open("a") as log:
    print(Path(__file__).name, file=log)
raise SystemExit(97)
"""
    for name in ("restic", "systemctl", "systemd-run", "systemd", "pira", "pira-cli-stub",
                 "crontab", "at"):
        path = root / "bin" / name
        path.write_text(shim)
        path.chmod(0o700)


def file_identity(path, include_atime=False):
    info = path.lstat()
    assert stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and info.st_nlink == 1
    value = (info.st_dev, info.st_ino, info.st_mode, info.st_size,
             info.st_mtime_ns, info.st_ctime_ns)
    return value + ((info.st_atime_ns,) if include_atime else ())


def fixture_state(root):
    # Read our own tiny fixture once and set an old access-time sentinel. Review
    # may read only repo/config; it must not open the unrelated selected files.
    config = root / "repo/config"
    assert config.read_bytes() == CONFIG
    config_before = file_identity(config)
    paths = [root / "private password", root / "source space/sentinel",
             root / "second source/sentinel", root / "bin/pira-cli-stub"]
    expected = [PASSWORD, SOURCE, SOURCE, paths[-1].read_bytes()]
    before = []
    for path, data in zip(paths, expected):
        assert path.read_bytes() == data
        os.utime(path, ns=(978307200000000000, path.stat().st_mtime_ns))
        before.append((path, file_identity(path, include_atime=True), hashlib.sha256(data).digest()))
    return config, config_before, before


def assert_unchanged(root, fixtures):
    config, config_before, before = fixtures
    assert file_identity(config) == config_before and config.read_bytes() == CONFIG
    for path, identity, digest in before:
        assert file_identity(path, include_atime=True) == identity, f"Read or changed {path.name}"
        # The test reads only after checking the access time; do not repeat this
        # assertion without setting a new atime baseline.
        assert hashlib.sha256(path.read_bytes()).digest() == digest
    assert not (root / "forbidden-calls").exists(), "A provider, CLI or scheduler was invoked"
    assert {p.name for p in (root / "repo").iterdir()} == {"config"}
    for folder in ("source space", "second source"):
        assert {p.name for p in (root / folder).iterdir()} == {"sentinel"}
    assert not any(p.is_file() and p.suffix in {".service", ".timer"} for p in root.rglob("*")), \
        "A unit file was written to the private fixture"


def status_expected(report):
    assert report["mode"] == "systemd-user-name-status-only"
    assert report["configuration_match_verified"] is False
    assert report["backup_success_verified"] is False
    assert report["systemd_changed"] is False
    file_labels = {
        "not_observed": "Not reported", "unavailable": "Unknown (query unavailable)",
        "ambiguous": "Ambiguous matching records", "enabled": "Enabled",
        "enabled_runtime": "Enabled for this session", "disabled": "Disabled",
        "static": "Static", "masked": "Masked", "masked_runtime": "Masked for this session",
        "linked": "Linked", "linked_runtime": "Linked for this session", "alias": "Alias",
        "indirect": "Indirect", "generated": "Generated", "transient": "Transient",
        "unknown": "Unrecognized state",
    }
    load_labels = {"loaded": "Loaded", "not_found": "Not found", "masked": "Masked",
                   "error": "Load error", "bad_setting": "Bad setting", "stub": "Stub",
                   "unknown": "Unrecognized load state"}
    active_labels = {"active": "Active", "inactive": "Inactive", "failed": "Failed",
                     "activating": "Activating", "deactivating": "Deactivating",
                     "reloading": "Reloading", "maintenance": "Maintenance",
                     "refreshing": "Refreshing", "unknown": "Unrecognized active state"}
    runtime_labels = {"unavailable": "Unknown (query unavailable)",
                      "not_observed": "Not observed in manager memory",
                      "ambiguous": "Ambiguous runtime record"}
    complete = report["file_query"] == report["runtime_query"] == "received"
    notice = ("Status observed for exact unit names. Not reported does not prove inactive or absent."
              if complete else
              "Some or all status queries were unavailable. Unknown is not inactive or disabled.")
    names = []
    for key in ("timer", "service"):
        unit = report[key]
        name = "pira-local-backup." + key
        assert unit["name"] == name
        runtime = unit["runtime"]
        if runtime["observation"] == "observed":
            runtime_text = " · ".join((load_labels[runtime["load"]],
                                        active_labels[runtime["active"]],
                                        runtime["sub_state"] or "Unrecognized sub-state"))
        else:
            runtime_text = runtime_labels[runtime["observation"]]
        names.append(f"{name} · Installed-file state: {file_labels[unit['installed_file']]} · Runtime: {runtime_text}")
    return [notice, *names]


def expected_status(cli):
    # This variant is confined to a disposable hosted CircleCI runner.
    # Do not override the native provider's fixed current-user bus address.
    bus = Path(f"/run/user/{os.geteuid()}/bus")
    if not bus.exists():
        report = {"mode": "systemd-user-name-status-only", "configuration_match_verified": False,
                  "backup_success_verified": False, "systemd_changed": False,
                  "file_query": "unavailable", "runtime_query": "unavailable"}
        for key in ("timer", "service"):
            report[key] = {"name": "pira-local-backup." + key, "installed_file": "unavailable",
                           "runtime": {"observation": "unavailable"}}
    else:
        # Real read-only CLI query is allowed only on this disposable CI VM.
        # Nonzero is expected if status is unavailable or partial.
        assert cli is not None, "CI timer status needs the matching CLI binary"
        result = subprocess.run([str(cli), "backup-schedule-status"],
                                capture_output=True, timeout=10)
        report = json.loads(result.stdout)
        complete = report["file_query"] == report["runtime_query"] == "received"
        assert (result.returncode == 0) == complete
    return status_expected(report)


def private_reads(paths):
    # Reuse exact private fixture inotify watcher; no real runtime paths watched.
    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location(
        "private_fixture_watch", Path(__file__).with_name("smoke-app-inventory-linux.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.Reads(paths)


def drive(binary, root, status_only=False, cli=None):
    if (os.environ.get("PIRA_TEST_SCHEDULE_ROOT") != str(root)
            or os.environ.get("XDG_RUNTIME_DIR") != str(root / "runtime")
            or os.environ.get("DBUS_SYSTEM_BUS_ADDRESS") != f"unix:path={root / 'runtime/no-system-bus'}"
            or not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS") or os.environ.get("WAYLAND_DISPLAY")):
        raise RuntimeError("Schedule smoke requires its isolated X11/D-Bus session")
    for folder in (root, root / "repo", root / "bin", root / "source space", root / "second source"):
        info = folder.lstat()
        assert stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
        assert stat.S_IMODE(info.st_mode) == 0o700
    fixtures = fixture_state(root)
    if status_only:
        config, _, selected = fixtures
        os.utime(config, ns=(978307200000000000, config.stat().st_mtime_ns))
        config_stamp = file_identity(config, include_atime=True)
        fixtures = (config, file_identity(config), selected)
        watched = private_reads([config, *(path for path, _, _ in selected)])
    else:
        watched = nullcontext()
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib
    run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
        "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
        "org.a11y.Status", "IsEnabled", "<true>")
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    with watched as reads, (root / "app.log").open("w+") as log:
        app = subprocess.Popen([str(binary), "--backup", str(root / "repo"), str(root / "private password")],
                               stdout=log, stderr=subprocess.STDOUT)
        try:
            def wait(fn, description):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    if app.poll() is not None:
                        raise RuntimeError("Pira exited during schedule smoke")
                    try:
                        if value := fn():
                            return value
                    except (GLib.Error, FileNotFoundError):
                        pass
                    time.sleep(.15)
                raise RuntimeError("Missing " + description)

            def appnode():
                for index in range(desktop.get_child_count()):
                    node = desktop.get_child_at_index(index)
                    if node and node.get_process_id() == app.pid:
                        return node
                return None

            def tree(node, depth=0):
                if node is None or depth >= 20:
                    return
                yield node
                for index in range(min(node.get_child_count(), 120)):
                    yield from tree(node.get_child_at_index(index), depth + 1)

            def find(name, role=Atspi.Role.PUSH_BUTTON):
                return [n for n in tree(appnode()) if n.get_name() == name
                        and (role is None or n.get_role() == role)]

            def named_text(name):
                nodes = find(name, role=None)
                return len(nodes) == 1 and nodes[0].get_role() != Atspi.Role.PUSH_BUTTON

            wait(appnode, "accessible Backup workspace")
            def windows():
                return subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(app.pid)],
                                      capture_output=True, text=True, timeout=5).stdout.splitlines()
            window, = wait(lambda: windows() if len(windows()) == 1 else None, "one private window")
            run("xdotool", "windowfocus", "--sync", window)
            geometry = dict(line.split("=", 1) for line in run("xdotool", "getwindowgeometry", "--shell",
                            window, capture_output=True, text=True).stdout.splitlines() if "=" in line)
            width, height = int(geometry["WIDTH"]), int(geometry["HEIGHT"])

            def click(name, role=Atspi.Role.PUSH_BUTTON):
                def unique():
                    nodes = find(name, role)
                    return (nodes[0].get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                            if len(nodes) == 1 else None)
                rect = wait(unique, f"control {name!r}")
                # Scroll and click the measured rectangle inside this window;
                # do not trigger a clipped/offscreen control by accessibility action.
                for _ in range(36):
                    if rect.height > 0 and 65 <= rect.y and rect.y + rect.height <= height - 35:
                        break
                    direction = "5" if rect.y + rect.height > height - 35 else "4"
                    run("xdotool", "mousemove", "--window", window, str(width - 100),
                        str(height // 2), "click", direction)
                    time.sleep(.12)
                    rect = wait(unique, name)
                else:
                    raise RuntimeError("Cannot scroll into view: " + name)
                run("xdotool", "mousemove", "--window", window, str(rect.x + rect.width // 2),
                    str(rect.y + rect.height // 2), "click", "1")
                time.sleep(.3)

            def fill(name, text):
                click(name, Atspi.Role.ENTRY)
                run("xdotool", "key", "ctrl+a")
                run("xdotool", "type", "--clearmodifiers", text)
                time.sleep(.2)

            def read_clipboard():
                result = subprocess.run(["xclip", "-selection", "clipboard", "-out"], capture_output=True, timeout=3)
                return result.stdout if result.returncode == 0 and result.stdout else None

            def copy(name, previous=None):
                click(name)
                def new_bytes():
                    value = read_clipboard()
                    return value if value is not None and value != previous else None
                return wait(new_bytes, f"changed clipboard for {name}")

            def no_copy():
                # Absence only counts while the actual relevant form remains
                # available (not during a transient empty accessibility tree).
                return (len(find("Schedule time", Atspi.Role.ENTRY)) == 1
                        and len(find("Fixed UTC offset", Atspi.Role.ENTRY)) == 1
                        and len(find("Scheduled backup source", Atspi.Role.ENTRY)) == 1
                        and not any(find(name) for name in COPY_BUTTONS))

            def assert_report(payload, source):
                report = json.loads(payload)
                expected = {"mode": "systemd-user-unit-draft", "configured": False,
                            "source_identity_verified": False, "repository_identity_verified": False,
                            "repository_guarded_at_runtime": True, "removable_media_supported": False,
                            "start_window_seconds": 120, "fixed_utc_offset": "+03:30",
                            "observes_daylight_saving_time": False}
                for key, value in expected.items():
                    assert report[key] == value, f"Unexpected plan flag {key}"
                service, timer = report["files"]
                assert service["name"] == "pira-local-backup.service"
                assert timer["name"] == "pira-local-backup.timer"
                pin_match = re.search(r' --expect-repository-fingerprint "(v1:[0-9a-f]+:[0-9a-f]+:[0-9a-f]{64})"\n', service["contents"])
                assert pin_match, "Runtime repository guard missing"
                pin = pin_match.group(1)
                repo = (root / "repo").stat()
                assert pin.split(":")[1:3] == [format(repo.st_dev, "x"), format(repo.st_ino, "x")]
                exe = root / "bin/pira-cli-stub"
                days = "tue,wed,thu,fri,sat,sun"
                assert f'ExecCondition="{exe}" backup-schedule-due --at "02:00" --utc-offset "+03:30" --weekdays "{days}"\n' in service["contents"]
                assert f'ExecStart="{exe}" backup --repository "{root / "repo"}" --password-file "{root / "private password"}" create "{source}" --expect-repository-fingerprint "{pin}"\n' in service["contents"]
                assert "NoNewPrivileges=yes\n" in service["contents"] and "Restart=no\n" in service["contents"]
                assert "Persist" not in service["contents"]
                # Local Tuesday–Sunday becomes UTC Monday–Saturday.
                assert "OnCalendar=Mon,Tue,Wed,Thu,Fri,Sat *-*-* 22:30:00 UTC\n" in timer["contents"]
                assert "Persistent=no\nWakeSystem=no\n" in timer["contents"]
                assert PASSWORD.strip() not in payload and CONFIG not in payload
                return service["contents"].encode(), timer["contents"].encode()

            click("Schedule preview")
            wait(lambda: named_text("PREVIEW ONLY"), "explicit read-only schedule state")
            wait(lambda: named_text("Every day"), "explicit initial repeat summary")
            wait(no_copy, "initial calendar and source form with no exports")
            if status_only:
                def names():
                    return [(n.get_name() or "").translate({0x2066: None, 0x2069: None})
                            for n in tree(appnode())]
                def untouched_status():
                    current = names()
                    return (len(find("Check existing timer")) == 1
                            and not find("Refresh timer status")
                            and not any(n.startswith(("pira-local-backup.timer · Installed-file state:",
                                                      "pira-local-backup.service · Installed-file state:"))
                                        for n in current))
                fill("Installed Pira CLI path", str(root / "bin/pira-cli-stub"))
                fill("Scheduled backup source", str(root / "source space"))
                wait(untouched_status, "no automatic timer observation")
                assert reads.drain() == set(), "Status entry opened a private fixture before request"
                click("Check existing timer")
                wait(lambda: find("Refresh timer status"), "explicit status result ready")
                expected = expected_status(cli)
                wait(lambda: all(names().count(text) == 1 for text in expected),
                     "exact observed/unknown timer and service statuses")
                assert reads.drain() == set(), "Status read a repository, password, CLI or source fixture"
                assert no_copy(), "Status check prepared a draft"
                click("Back to backups")
                click("Schedule preview")
                wait(untouched_status, "leaving Schedule preview clears timer observation")
                assert reads.drain() == set(), "Reopening Schedule preview read a fixture"
                assert file_identity(config, include_atime=True) == config_stamp
                assert_unchanged(root, fixtures)
                print("Native timer status: explicit observation matches scoped exact CLI state "
                      "or absent-bus unknown state; no private fixture reads, unit writes, "
                      "restic or scheduler mutations; leaving clears the observation.")
                return
            fill("Schedule time", "02:00")
            fill("Fixed UTC offset", "+03:30")
            click("Mon")
            wait(lambda: named_text("Tue, Wed, Thu, Fri, Sat, Sun"), "updated repeat summary")
            click("Preview next 7 runs")
            wait(lambda: named_text("NEXT PLANNED RUN"), "first planned calendar run")
            wait(lambda: named_text("Calendar prediction, not a configured backup."), "forecast is not configured")
            fill("Installed Pira CLI path", str(root / "bin/pira-cli-stub"))
            fill("Scheduled backup source", str(root / "source space"))
            wait(no_copy, "read-only inputs with no exports before review")
            click("Review Linux units")
            wait(lambda: all(find(name) for name in COPY_BUTTONS), "all three explicit draft exports")
            payload = copy("Copy plan JSON")
            expected_service, expected_timer = assert_report(payload, root / "source space")
            assert copy("Copy service draft", payload) == expected_service
            assert copy("Copy timer draft", expected_service) == expected_timer
            fill("Scheduled backup source", str(root / "second source"))
            wait(no_copy, "stale export controls cleared after source edit")
            click("Review Linux units")
            revised = copy("Copy plan JSON", expected_timer)
            assert revised != payload
            assert_report(revised, root / "second source")
            assert str(root / "source space").encode() not in revised, "Old source leaked into reviewed JSON"
            fill("Schedule time", "03:00")
            wait(no_copy, "stale export controls cleared after calendar edit")
            assert_unchanged(root, fixtures)
            print("Native backup schedule: exact guarded service/timer copies match plan JSON; source/calendar edits clear exports; private fixtures unchanged, no provider/CLI/scheduler invocation.")
        except BaseException:
            log.seek(0)
            print(log.read()[-3000:], file=sys.stderr)
            raise
        finally:
            app.terminate()
            try:
                app.wait(timeout=5)
            except subprocess.TimeoutExpired:
                app.kill()
                app.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--inside", type=Path, help=argparse.SUPPRESS)
    parser.add_argument("--status-only", action="store_true",
                        help="disposable hosted CircleCI timer status acceptance")
    parser.add_argument("--cli", type=Path, help="matching CLI for read-only CI manager comparison")
    args = parser.parse_args()
    if args.status_only and os.environ.get("CIRCLECI") != "true":
        parser.error("--status-only is confined to disposable hosted CircleCI")
    binary = args.binary.resolve(strict=True)
    cli = args.cli.resolve(strict=True) if args.cli else None
    if args.inside:
        drive(binary, args.inside.resolve(strict=True), args.status_only, cli)
        return
    with tempfile.TemporaryDirectory(prefix="pira-schedule-smoke-") as scratch:
        root = Path(scratch).resolve()
        setup(root)
        env = os.environ.copy()
        for key in ("DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS"):
            env.pop(key, None)
        for key, folder in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"),
                            ("XDG_CACHE_HOME", "cache"), ("XDG_STATE_HOME", "state"), ("XDG_RUNTIME_DIR", "runtime")):
            env[key] = str(root / folder)
        env.update(PATH=f"{root / 'bin'}:{env['PATH']}", GSETTINGS_BACKEND="memory", LIBGL_ALWAYS_SOFTWARE="1",
                   DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={root / 'runtime/no-system-bus'}",
                   PIRA_TEST_SCHEDULE_ROOT=str(root))
        command = ["dbus-run-session", "--", "xvfb-run", "-a", "-s", "-screen 0 1280x960x24 -nolisten tcp",
                   sys.executable, str(Path(__file__).resolve()), str(binary), "--inside", str(root)]
        if args.status_only:
            command.append("--status-only")
            if cli is not None:
                command.extend(["--cli", str(cli)])
        with subprocess.Popen(command, env=env, start_new_session=True) as process:
            try:
                code = process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError("Private schedule smoke exceeded 120 seconds") from None
            if code:
                raise subprocess.CalledProcessError(code, command)


if __name__ == "__main__":
    main()
