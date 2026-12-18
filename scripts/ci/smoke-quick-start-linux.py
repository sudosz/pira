#!/usr/bin/env python3
"""Check first-run, sample, keyboard help and skip persistence on isolated X11."""
import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import time

helpers = runpy.run_path(str(Path(__file__).with_name("smoke-explorer-linux.py")))
click = helpers["click"]
fixture_digest = helpers["fixture_digest"]
run = helpers["run"]
save_frame = helpers["save_frame"]
wait_for = helpers["wait_for"]


@contextmanager
def launch(binary, profile, log):
    env = {
        **os.environ,
        "HOME": str(profile),
        "XDG_CONFIG_HOME": str(profile / "config"),
        "XDG_CACHE_HOME": str(profile / "cache"),
        "XDG_DATA_HOME": str(profile / "data"),
        "XDG_STATE_HOME": str(profile / "state"),
        "LIBGL_ALWAYS_SOFTWARE": "1",
    }
    env.pop("WAYLAND_DISPLAY", None)
    with log.open("a") as output:
        # No positional path: leaving all sources untouched is part of the test.
        app = subprocess.Popen([str(binary)], env=env, stdout=output, stderr=subprocess.STDOUT)
        try:
            for _ in range(60):
                result = subprocess.run(
                    ["xdotool", "search", "--all", "--onlyvisible", "--pid", str(app.pid),
                     "--name", "^Pira$"],
                    capture_output=True, text=True, timeout=4,
                )
                if result.stdout.strip():
                    window = result.stdout.splitlines()[0]
                    run("xdotool", "windowfocus", "--sync", window)
                    run("xdotool", "windowsize", "--sync", window, "1160", "850")
                    yield window
                    return
                if app.poll() is not None:
                    break
                time.sleep(.2)
            raise RuntimeError("Pira did not open a first-run window")
        finally:
            if app.poll() is None:
                app.terminate()
                try:
                    app.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    app.kill()
                    app.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda value: Path(value).resolve())
    parser.add_argument("--screenshots", type=Path, help="create a directory for synthetic frames")
    parser.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.inside:
        # Always drive a disposable window on an isolated display/session,
        # never send keyboard or pointer events to the caller's desktop.
        command = ["dbus-run-session", "--", "xvfb-run", "-a", "-s",
                   "-screen 0 1280x960x24 -nolisten tcp",
                   sys.executable, str(Path(__file__).resolve()), *sys.argv[1:], "--inside"]
        subprocess.run(command, check=True, timeout=240)
        return
    if args.screenshots is not None:
        args.screenshots.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="pira-quick-start-") as directory:
        temp = Path(directory)
        home, log, image = (temp / name for name in ("profile", "desktop.log", "frame.png"))
        fixture = home / "Documents"
        fixture.mkdir(parents=True)
        (fixture / "Untouched.txt").write_bytes(b"synthetic source")
        before = fixture_digest(fixture)
        marker = home / "config/pira/skip-intro"

        def welcome(row):
            return int(row["left"]) > 200 and int(row["top"]) < 310

        def dialog(row):
            return int(row["left"]) > 295 and 160 < int(row["top"]) < 700

        try:
            with launch(args.binary, home, log) as window:
                intro = wait_for(window, image, "Sample", region=welcome)
                assert not marker.exists(), "First run wrote an intro preference without asking"
                click(window, intro)
                wait_for(window, image, "report", region=dialog)
                save_frame(image, args.screenshots, "sample")
                run("xdotool", "key", "Tab", "Return")
                wait_for(window, image, "Using", region=dialog)
                save_frame(image, args.screenshots, "guide")
                run("xdotool", "key", "Escape")
                wait_for(window, image, "Skip", absent="Using", region=welcome)
                # Escape returns focus to Try sample; Enter before touching the
                # mouse must reopen the same view instead of losing focus.
                run("xdotool", "key", "Return")
                wait_for(window, image, "report", region=dialog)
                run("xdotool", "key", "Return")
                wait_for(window, image, "Skip", absent="report", region=welcome)
                run("xdotool", "key", "F1")
                wait_for(window, image, "Using", region=dialog)
                run("xdotool", "key", "Return")
                click(window, wait_for(window, image, "Skip", absent="Using", region=welcome))
                assert marker.is_file() and marker.stat().st_size == 0
                wait_for(window, image, "selected", absent="Skip", region=welcome)
            with launch(args.binary, home, log) as window:
                wait_for(window, image, "selected", absent="Skip", region=welcome)
                run("xdotool", "key", "F1")
                wait_for(window, image, "Using", region=dialog)
                run("xdotool", "key", "Escape")
                wait_for(window, image, "selected", absent="Using", region=welcome)
            assert fixture_digest(fixture) == before, "First run modified the fixture"
            print("Sample, keyboard guide and persistent skip passed; source fixture unchanged.")
        except Exception:
            save_frame(image, args.screenshots, "failure")
            if log.is_file():
                print(log.read_text(errors="replace")[-3000:])
            raise


if __name__ == "__main__":
    main()
