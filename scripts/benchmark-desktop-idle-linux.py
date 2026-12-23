#!/usr/bin/env python3
"""Warm Linux Pira desktop launch and idle measurement in private X11/D-Bus.

Never opens a real folder, uses a temporary synthetic profile, software rendering
and reduced motion. Records only the measured process, not other applications.
AT-SPI readiness is a named interactive button plus quiet no-scan status.
"""
import argparse
import hashlib
import json
import os
import platform
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

def wait_ready(pid, proc):
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    def labels(node, depth=0):
        if node is None or depth >= 16:
            return
        yield node.get_name(), node.get_role()
        for i in range(min(node.get_child_count(), 100)):
            yield from labels(node.get_child_at_index(i), depth + 1)
    until = time.monotonic() + 15
    while time.monotonic() < until:
        if proc.poll() is not None:
            raise RuntimeError("Pira exited before readiness")
        try:
            for i in range(desktop.get_child_count()):
                app = desktop.get_child_at_index(i)
                if app and app.get_process_id() == pid:
                    items = set(labels(app))
                    if ("Open command palette (Ctrl+K)", Atspi.Role.PUSH_BUTTON) in items and any(
                        name == "Choose a location to begin. No background scanning." for name, _ in items
                    ):
                        return
        except GLib.Error:
            pass
        time.sleep(0.05)
    raise RuntimeError("No named interactive no-scan desktop state")

def read_kib(path, keys):
    found = {}
    for line in path.read_text().splitlines():
        key, sep, tail = line.partition(":")
        if sep and key in keys:
            found[key] = int(tail.split()[0])
    return found

def sample(pid):
    proc = Path("/proc") / str(pid)
    # comm may contain spaces and parentheses; the last closing ')' ends it.
    fields = (proc / "stat").read_text().rsplit(")", 1)[1].split()
    status = read_kib(proc / "status", {"VmRSS", "Threads"})
    memory = read_kib(proc / "smaps_rollup", {"Pss", "Private_Clean", "Private_Dirty"})
    io = read_kib(proc / "io", {"read_bytes", "write_bytes"})
    return {
        "cpu_seconds": (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK"),
        "rss_kib": status["VmRSS"],
        "pss_kib": memory["Pss"],
        "private_kib": memory.get("Private_Clean", 0) + memory.get("Private_Dirty", 0),
        "threads": status["Threads"],
        "read_bytes": io["read_bytes"], "write_bytes": io["write_bytes"],
    }

def mapping_class(path, binary):
    # Paths are never returned. Classes describe file mappings, not ownership
    # of allocator or renderer objects that may live in anonymous memory.
    if not path or path.startswith(("[heap]", "[stack", "[anon")):
        return "anonymous_heap_stack"
    if path == str(binary):
        return "main_executable"
    if path.startswith(("/dev/shm/", "/dev/dri/", "/memfd:", "memfd:")):
        return "shmem_device"
    name = Path(path).name
    if name.endswith((".ttf", ".otf", ".ttc")):
        return "font_files"
    if (name.startswith(("libLLVM", "libvulkan", "libGL", "libEGL", "libdrm", "libgbm",
                         "libglapi", "libX11", "libwayland")) or "_dri.so" in name):
        return "graphics_libraries"
    if ".so" in name:
        return "other_shared_libraries"
    if path.startswith("["):
        return "kernel_virtual"
    return "other_file"

def mapping_breakdown(pid, binary):
    root = Path("/proc") / str(pid)
    totals = {}
    keys = ("Rss", "Pss", "Private_Clean", "Private_Dirty")
    group = None
    for line in (root / "smaps").read_text().splitlines():
        if re.match(r"^[0-9a-f]+-[0-9a-f]+ ", line):
            fields = line.split(None, 5)
            group = mapping_class(fields[5] if len(fields) == 6 else "", binary)
            totals.setdefault(group, dict.fromkeys(keys, 0))
            continue
        key, sep, value = line.partition(":")
        if group and sep and key in keys:
            totals[group][key] += int(value.split()[0])
    rollup = read_kib(root / "smaps_rollup", {"Pss_Anon", "Pss_File", "Pss_Shmem"})
    return {"units": "KiB", "mapping_classes": totals, "rollup": rollup}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda p: Path(p).resolve(strict=True))
    parser.add_argument("--idle-seconds", type=int, default=600)
    parser.add_argument("--launches", type=int, default=5)
    parser.add_argument("--mapping-breakdown", action="store_true", help="separate untimed path-redacted mapping attribution")
    parser.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not 5 <= args.idle_seconds <= 600 or not 1 <= args.launches <= 10:
        parser.error("choose 5–600 idle seconds and 1–10 launches")
    if not args.inside:
        env = os.environ.copy()
        for name in ("DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS",
                     "HYPRLAND_INSTANCE_SIGNATURE", "AT_SPI_BUS_ADDRESS"):
            env.pop(name, None)
        with tempfile.TemporaryDirectory(prefix="pira-desktop-idle-") as root:
            runtime = Path(root) / "runtime"
            runtime.mkdir(mode=0o700)
            env.update(PIRA_IDLE_ROOT=root, TMPDIR=root, XDG_RUNTIME_DIR=str(runtime))
            subprocess.run(["dbus-run-session", "--", "xvfb-run", "-a", "-s",
                            "-screen 0 1280x960x24 -nolisten tcp", sys.executable, __file__,
                            str(args.binary), "--inside", "--idle-seconds", str(args.idle_seconds),
                            "--launches", str(args.launches),
                            *(["--mapping-breakdown"] if args.mapping_breakdown else [])], env=env, check=True,
                           timeout=args.idle_seconds + 30 * args.launches, stdout=sys.stderr)
            print((Path(root) / "result.json").read_text(), end="")
        return
    stage = Path(os.environ["PIRA_IDLE_ROOT"])
    if (not re.fullmatch(r":\d+(?:\.\d+)?", os.environ.get("DISPLAY", ""))
            or not os.environ.get("DBUS_SESSION_BUS_ADDRESS", "").startswith(
                ("unix:path=/tmp/dbus-", f"unix:path={stage}/dbus-"))
            or os.environ.get("XDG_RUNTIME_DIR") != str(stage / "runtime")
            or os.environ.get("WAYLAND_DISPLAY")):
        raise RuntimeError("Refusing measurement outside private display and bus")
    for key, name in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"),
                      ("XDG_CACHE_HOME", "cache"), ("XDG_STATE_HOME", "state")):
        folder = stage / name
        folder.mkdir(mode=0o700)
        os.environ[key] = str(folder)
    os.environ.update(GSETTINGS_BACKEND="memory", LIBGL_ALWAYS_SOFTWARE="1")
    prefs = stage / "config/pira"
    prefs.mkdir(mode=0o700)
    (prefs / "appearance.json").write_text('{"theme_mode":"light","motion":false}')
    subprocess.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
                    "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
                    "org.a11y.Status", "IsEnabled", "<true>"], check=True, timeout=10,
                   stdout=subprocess.DEVNULL)
    launches, samples = [], []
    attribution = None
    for index in range(args.launches):
        with (stage / "app.log").open("w") as log:
            start = time.monotonic()
            proc = subprocess.Popen([str(args.binary)], stdout=log, stderr=subprocess.STDOUT)
            try:
                wait_ready(proc.pid, proc)
                launches.append(round((time.monotonic() - start) * 1000, 1))
                if index + 1 == args.launches:
                    time.sleep(3)
                    if args.mapping_breakdown:
                        attribution = mapping_breakdown(proc.pid, args.binary)
                    start_idle = time.monotonic()
                    while True:
                        if proc.poll() is not None:
                            raise RuntimeError("Pira exited during idle measurement")
                        observed = sample(proc.pid)
                        observed["idle_seconds"] = round(time.monotonic() - start_idle, 3)
                        samples.append(observed)
                        remain = args.idle_seconds - observed["idle_seconds"]
                        if remain <= 0:
                            break
                        time.sleep(min(5, remain))
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait(timeout=5)
    with args.binary.open("rb") as stream:
        sha = hashlib.file_digest(stream, "sha256").hexdigest()
    result = {
        "host": platform.platform(), "available_cpu_count": len(os.sched_getaffinity(0)),
        "binary_bytes": args.binary.stat().st_size, "binary_sha256": sha,
        "method": "warm repeated process launch to named AT-SPI button + no-scan status; private X11, software graphics, reduced motion; no scan; 3s idle settle; process only",
        "launch_ms": launches, "launch_median_ms": statistics.median(launches),
        "idle_samples": samples,
        "idle_cpu_seconds": samples[-1]["cpu_seconds"] - samples[0]["cpu_seconds"],
        "idle_read_bytes": samples[-1]["read_bytes"] - samples[0]["read_bytes"],
        "idle_write_bytes": samples[-1]["write_bytes"] - samples[0]["write_bytes"],
        "idle_median_rss_kib": statistics.median(x["rss_kib"] for x in samples),
        "idle_median_pss_kib": statistics.median(x["pss_kib"] for x in samples),
        "idle_median_private_kib": statistics.median(x["private_kib"] for x in samples),
        "limitations": "Not a cold disk launch, actual GPU, network trace, or other-device measurement. CPU excludes other processes."
    }
    if attribution is not None:
        result["untimed_mapping_attribution"] = attribution
    (stage / "result.json").write_text(json.dumps(result, indent=2) + "\n")

if __name__ == "__main__":
    main()
