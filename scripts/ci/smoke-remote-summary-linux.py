#!/usr/bin/env python3
"""Real native Remote summary over a disposable, pinned loopback SFTP server."""
import argparse
import hashlib
import os
from pathlib import Path
import shlex
import shutil
import socket
import subprocess
import tempfile
import time


def run(*args, **kwargs):
    return subprocess.run(args, timeout=15, check=True, **kwargs)


def fixture(stage):
    rclone = shutil.which("rclone")
    if not rclone:
        raise RuntimeError("rclone is required for loopback fixture")
    public = stage / "public"
    (public / "Folder").mkdir(parents=True)
    (public / "Folder" / "nested.txt").write_bytes(b"must not appear in root summary")
    (public / "گزارش.txt").write_bytes(b"report")
    (public / "photo.png").write_bytes(b"1234")
    (public / "reported-link.txt").symlink_to("گزارش.txt")
    key = stage / "host"
    run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(key))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    password = "synthetic-remote-summary-only"
    clean_env = {key: value for key, value in os.environ.items() if not key.upper().startswith("RCLONE_")}
    obscured = run(rclone, "obscure", password, capture_output=True, text=True, env=clean_env).stdout.strip()
    config = stage / "rclone.conf"
    config.write_text(f"[fixture]\ntype = sftp\nhost = 127.0.0.1\nuser = fixture\nport = {port}\npass = {obscured}\n")
    config.chmod(0o600)
    pins = stage / "known_hosts"
    pins.write_text(f"[127.0.0.1]:{port} " + " ".join(Path(str(key) + ".pub").read_text().split()[:2]) + "\n")
    pins.chmod(0o600)
    wrapper_dir = stage / "bin"
    wrapper_dir.mkdir(mode=0o700)
    wrapper = wrapper_dir / "rclone"
    wrapper.write_text("#!/bin/sh\nprintf 'request\\n' >> " + shlex.quote(str(stage / "requests")) +
                       "\nexec " + shlex.quote(rclone) + ' "$@"\n')
    wrapper.chmod(0o700)
    return rclone, public, key, port, password, config, pins, wrapper_dir


def snapshot(public):
    return sorted((str(p.relative_to(public)), p.is_symlink(),
                   os.readlink(p) if p.is_symlink() else hashlib.sha256(p.read_bytes()).hexdigest())
                  for p in public.rglob("*") if p.is_file() or p.is_symlink())


def inside(binary, stage):
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib
    if os.environ.get("HOME") != str(stage / "home") or not os.environ.get("DBUS_SESSION_BUS_ADDRESS") or not os.environ.get("DISPLAY"):
        raise RuntimeError("Requires private fixture session")
    rclone, public, key, port, password, config, pins, wrapper_dir = fixture(stage)
    before = snapshot(public)
    server_log = stage / "server.log"
    app_log = stage / "app.log"
    with server_log.open("w+") as sl, app_log.open("w+") as al:
        server = subprocess.Popen([rclone, "serve", "sftp", str(public), "--addr",
                                   f"127.0.0.1:{port}", "--key", str(key),
                                   "--user", "fixture", "--pass", password, "--read-only",
                                   "--links"], stdout=sl, stderr=subprocess.STDOUT,
                                  env={key: value for key, value in os.environ.items()
                                       if not key.upper().startswith("RCLONE_")})
        app = None
        try:
            def wait(fn, description):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    if server.poll() is not None or (app is not None and app.poll() is not None):
                        raise RuntimeError("Fixture server or app exited")
                    try:
                        if result := fn():
                            return result
                    except GLib.Error:
                        pass
                    time.sleep(.15)
                raise RuntimeError("Missing " + description)
            wait(lambda: "listening" in server_log.read_text().lower(), "loopback server")
            run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
                "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
                "org.a11y.Status", "IsEnabled", "<true>")
            Atspi.set_timeout(2000, 2000)
            Atspi.init()
            desktop = Atspi.get_desktop(0)
            env = os.environ.copy()
            env["PATH"] = str(wrapper_dir) + os.pathsep + env["PATH"]
            app = subprocess.Popen([str(binary), "--remote", str(config), str(pins)], env=env,
                                   stdout=al, stderr=subprocess.STDOUT)
            def node():
                for i in range(desktop.get_child_count()):
                    n = desktop.get_child_at_index(i)
                    if n and n.get_process_id() == app.pid:
                        return n
            def walk(n, depth=0):
                if n is None or depth > 18:
                    return
                yield n
                for i in range(min(n.get_child_count(), 120)):
                    yield from walk(n.get_child_at_index(i), depth+1)
            def find(name, role=None):
                matches = [n for n in walk(node()) if n.get_name() == name and
                           (role is None or n.get_role() == role)]
                return matches[0] if len(matches) == 1 else None
            def calls():
                path = stage / "requests"
                return path.read_text().splitlines() if path.exists() else []
            def windows():
                result = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(app.pid),
                                         "--name", "^Pira$"], capture_output=True, text=True, timeout=5)
                if result.returncode not in (0, 1):
                    result.check_returncode()
                return result.stdout.split()
            xid, = wait(lambda: windows() if len(windows()) == 1 else None, "private Pira window")
            run("xdotool", "windowfocus", "--sync", xid)
            geo = dict(line.split("=",1) for line in run("xdotool","getwindowgeometry","--shell",xid,
                       capture_output=True,text=True).stdout.splitlines() if "=" in line)
            width, height = int(geo["WIDTH"]),int(geo["HEIGHT"])
            def click(name, role=Atspi.Role.PUSH_BUTTON):
                for _ in range(30):
                    button = wait(lambda: find(name,role), name)
                    try:
                        rect=button.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    except GLib.Error:
                        continue
                    if rect.width>0 and rect.height>0 and 60<=rect.y and rect.y+rect.height<height-30:
                        run("xdotool","mousemove","--window",xid,str(rect.x+rect.width//2),
                            str(rect.y+rect.height//2),"click","1")
                        return
                    run("xdotool","mousemove","--window",xid,str(width-100),str(height//2),
                        "click","5" if rect.y+rect.height>=height-30 else "4")
                    time.sleep(.12)
                raise RuntimeError("Target not visible: "+name)
            click("List profiles")
            wait(lambda: find("Review",Atspi.Role.PUSH_BUTTON),"local profile review")
            click("Review")
            wait(lambda: find("Connect and browse",Atspi.Role.PUSH_BUTTON),"offline pinned endpoint")
            assert not calls(), "Review spawned provider"
            click("Connect and browse")
            wait(lambda: find("Entries (3)",Atspi.Role.STATUS_BAR), "exact immediate metadata")
            assert calls()==["request"], "Expected one provider listing"
            click("Folder summary")
            wait(lambda: find("1 folder · 2 files · 0 unknown sizes",Atspi.Role.STATUS_BAR),"summary counts")
            wait(lambda: find("Known logical size: 10 B",Atspi.Role.STATUS_BAR),"exact sum")
            wait(lambda: find("Document: 1 file, known size 6 B, 0 unknown sizes",Atspi.Role.PANEL),"document hint")
            wait(lambda: find("Image: 1 file, known size 4 B, 0 unknown sizes",Atspi.Role.PANEL),"image hint")
            assert calls()==["request"], "Opening summary reconnected"
            click("Hide folder summary")
            wait(lambda: find("Folder summary",Atspi.Role.PUSH_BUTTON),"summary dismissed")
            assert not find("Known logical size: 10 B")
            assert calls()==["request"], "Dismiss reconnected"
            assert before==snapshot(public), "Remote synthetic fixture changed"
            print("Native Remote folder summary: real pinned loopback SFTP, exact direct size/category hints, no new provider on summary open or dismissal, fixture unchanged.")
        finally:
            for proc in (app,server):
                if proc is not None and proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait(timeout=5)


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("binary",type=Path)
    parser.add_argument("--inside",type=Path)
    parser.add_argument("--fixture-only",action="store_true")
    args=parser.parse_args()
    binary=args.binary.resolve(strict=True)
    if args.inside:
        inside(binary,args.inside)
        return
    with tempfile.TemporaryDirectory(prefix="pira-remote-summary-") as tmp:
        stage=Path(tmp);stage.chmod(0o700)
        if args.fixture_only:
            rclone,public,key,port,password,config,pins,wrapper=fixture(stage)
            assert len(snapshot(public))==4
            assert config.stat().st_mode&0o777==0o600
            assert pins.read_text().startswith("[127.0.0.1]:")
            assert (wrapper/"rclone").stat().st_mode&0o777==0o700
            print("Private loopback SFTP fixture passed")
            return
        env=os.environ.copy()
        for key in ("DISPLAY","WAYLAND_DISPLAY","DBUS_SESSION_BUS_ADDRESS","XAUTHORITY"):
            env.pop(key,None)
        for key,name in (("HOME","home"),("XDG_CONFIG_HOME","config"),("XDG_DATA_HOME","data"),
                         ("XDG_CACHE_HOME","cache"),("XDG_STATE_HOME","state"),("XDG_RUNTIME_DIR","runtime")):
            path=stage/name;path.mkdir(mode=0o700);env[key]=str(path)
        (stage/"config/pira").mkdir()
        (stage/"config/pira/appearance.json").write_text('{"theme_mode":"light","motion":false}')
        env["GSETTINGS_BACKEND"]="memory";env["LIBGL_ALWAYS_SOFTWARE"]="1";env["NO_AT_BRIDGE"]="0"
        subprocess.run(["dbus-run-session","--","xvfb-run","-a","-s","-screen 0 1280x960x24 -nolisten tcp",
                        "/usr/bin/python3",str(Path(__file__).resolve()),str(binary),"--inside",str(stage)],
                        env=env,check=True,timeout=90)


if __name__=="__main__":
    main()
