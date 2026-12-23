#!/usr/bin/env python3
"""Native snapshot folder browser with a strict synthetic metadata provider."""
import argparse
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


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=8, **kwargs)


SELECTED = "a" * 64
SNAPSHOT = "b" * 64
LIST = [{"id": SELECTED, "time": "2026-01-02T03:04:05Z"},
        {"id": SNAPSHOT, "time": "2026-01-03T03:04:05Z"}]


def node(name, path, kind, size=None):
    return dict(struct_type="node", name=name, path=path, type=kind, size=size)


def provider():
    return {
        "/": [
            node("docs", "/docs", "dir"), node("empty", "/empty", "dir"),
            node("broken", "/broken", "dir"), node("link", "/link", "symlink"),
            *[node(f"file-{i}", f"/file-{i}", "file", 17) for i in range(9)],
        ],
        "/docs": [
            node("docs", "/docs", "dir"), node("empty", "/docs/empty", "dir"),
            node("گزارش.txt", "/docs/گزارش.txt", "file", 17),
        ],
        "/docs/empty": [node("empty", "/docs/empty", "dir")],
        "/broken": [],
    }


def setup(root):
    for name in ('bin', 'home', 'config', 'data', 'cache', 'state', 'runtime', 'repo'):
        (root / name).mkdir(mode=0o700)
    prefs = root / 'config/pira'
    prefs.mkdir(mode=0o700)
    (prefs / 'appearance.json').write_text('{"theme_mode":"light","motion":false}')
    (prefs / 'skip-intro').touch()
    password = root / 'password'
    password.write_text('synthetic only\n')
    password.chmod(0o600)
    os.utime(password, ns=(978307200000000000, password.stat().st_mtime_ns))
    (root / 'provider.json').write_text(json.dumps(provider(), ensure_ascii=False))
    shim = root / 'bin/restic'
    shim.write_text('''#!/usr/bin/python3
import json, sys, time
from pathlib import Path
root = Path(__file__).resolve().parent.parent
selected = "a" * 64
snapshot = "b" * 64
base = ['--no-cache', '--quiet', '--json', '--repo', str(root / 'repo'),
        '--password-file', str(root / 'password')]
args = sys.argv[1:]
with (root / 'calls.jsonl').open('a') as out:
    print(json.dumps(args), file=out)
if args == base + ['snapshots']:
    print(json.dumps([{"id": selected, "time": "2026-01-02T03:04:05Z"},
                      {"id": snapshot, "time": "2026-01-03T03:04:05Z"}]))
    sys.exit(0)
if len(args) != len(base)+5 or args[:len(base)] != base or args[len(base):-1] != ['--no-lock', 'ls', '--', snapshot]:
    sys.exit(99)
data = json.loads((root / 'provider.json').read_text())
if args[-1] not in data:
    sys.exit(99)
if (root / 'delay-once').exists():
    (root / 'delay-once').unlink()
    (root / 'delay-started').touch()
    deadline = time.monotonic() + 12
    while not (root / 'release-delay').exists() and time.monotonic() < deadline:
        time.sleep(.05)
    if not (root / 'release-delay').exists():
        sys.exit(99)
print(json.dumps({"struct_type":"snapshot","id":snapshot}))
for row in data[args[-1]]:
    print(json.dumps(row, ensure_ascii=False))
''')
    shim.chmod(0o700)


def drive(binary, root):
    if (os.environ.get('PIRA_TEST_SNAPSHOT_BROWSE_ROOT') != str(root)
            or os.environ.get('HOME') != str(root / 'home')
            or os.environ.get('XDG_CONFIG_HOME') != str(root / 'config')
            or os.environ.get('XDG_RUNTIME_DIR') != str(root / 'runtime')
            or os.environ.get('PATH', '').split(os.pathsep)[0] != str(root / 'bin')
            or not re.fullmatch(r':\d+(?:\.\d+)?', os.environ.get('DISPLAY', ''))
            or not os.environ.get('DBUS_SESSION_BUS_ADDRESS')
            or os.environ.get('WAYLAND_DISPLAY')):
        raise RuntimeError('Refusing to drive outside the private X11/D-Bus session')
    info = root.lstat()
    assert stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
    assert stat.S_IMODE(info.st_mode) == 0o700
    import gi
    gi.require_version('Atspi', '2.0')
    from gi.repository import Atspi, GLib
    run('gdbus', 'call', '--session', '--dest', 'org.a11y.Bus', '--object-path', '/org/a11y/bus',
        '--method', 'org.freedesktop.DBus.Properties.Set', 'org.a11y.Status', 'IsEnabled', '<true>')
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    def stamp(path):
        info = path.lstat()
        return (info.st_dev, info.st_ino, info.st_mode, info.st_nlink, info.st_size,
                info.st_atime_ns, info.st_mtime_ns, info.st_ctime_ns)
    password_before = stamp(root / 'password')
    with (root / 'app.log').open('w+') as log:
        app = subprocess.Popen([str(binary), '--backup', str(root / 'repo'), str(root / 'password')],
                               stdout=log, stderr=subprocess.STDOUT)
        try:
            def wait(fn, message):
                end = time.monotonic() + 15
                while time.monotonic() < end:
                    if app.poll() is not None:
                        raise RuntimeError('Desktop exited early')
                    try:
                        found = fn()
                        if found:
                            return found
                    except (GLib.Error, FileNotFoundError):
                        pass
                    time.sleep(.15)
                raise RuntimeError(message)

            def appnode():
                for i in range(desktop.get_child_count()):
                    node = desktop.get_child_at_index(i)
                    if node and node.get_process_id() == app.pid:
                        return node
                return None

            def tree(node, depth=0):
                if node is None or depth == 18:
                    return
                yield node
                for i in range(min(node.get_child_count(), 120)):
                    yield from tree(node.get_child_at_index(i), depth + 1)

            # The role's display name varies between AT-SPI versions
            # (Ubuntu 24.04: 'push button'; newer versions: 'button').
            # Compare the semantic enum, not the display string.
            def is_button(node):
                return node.get_role() == Atspi.Role.PUSH_BUTTON

            def buttons(name, description=None):
                return [n for n in tree(appnode()) if n.get_name() == name and is_button(n)
                        and (description is None or n.get_description() == description)]

            wait(appnode, 'Missing accessible desktop')
            def mapped_window():
                windows = subprocess.run(['xdotool', 'search', '--onlyvisible', '--pid', str(app.pid)],
                                         capture_output=True, text=True, timeout=5).stdout.splitlines()
                return windows[0] if len(windows) == 1 else None
            window = wait(mapped_window, 'Missing one mapped private window')
            run('xdotool', 'windowfocus', '--sync', window)
            run('xdotool', 'windowsize', '--sync', window, '1160', '850')
            geometry = dict(line.split('=', 1) for line in run('xdotool', 'getwindowgeometry', '--shell',
                            window, capture_output=True, text=True).stdout.splitlines() if '=' in line)
            width, height = int(geometry['WIDTH']), int(geometry['HEIGHT'])

            def click(name, description=None):
                def unique():
                    nodes = buttons(name, description)
                    return nodes[0].get_component_iface().get_extents(Atspi.CoordType.SCREEN) if len(nodes) == 1 else None
                rect = wait(unique, f'Missing button {name!r}')
                for _ in range(36):
                    if rect.width > 0 and rect.height > 0 and 75 <= rect.y and rect.y + rect.height <= height - 45:
                        break
                    direction = '5' if rect.y + rect.height > height - 45 else '4'
                    run('xdotool', 'mousemove', '--window', window, str(width - 100),
                        str(height // 2), 'click', direction)
                    time.sleep(.12)
                    rect = wait(unique, f'Missing button {name!r}')
                else:
                    raise RuntimeError('Cannot scroll target into view: ' + name)
                run('xdotool', 'mousemove', '--window', window, str(rect.x + rect.width // 2),
                    str(rect.y + rect.height // 2), 'click', '1')
                time.sleep(.3)

            def named(name):
                return any(n.get_name() == name for n in tree(appnode()))

            def focused(name):
                return any(n.get_state_set().contains(Atspi.StateType.FOCUSED)
                           for n in buttons(name))

            def calls():
                path = root / 'calls.jsonl'
                return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

            base = ['--no-cache', '--quiet', '--json', '--repo', str(root / 'repo'),
                    '--password-file', str(root / 'password')]
            expected = []

            def exact_calls():
                assert calls() == expected, "Unexpected or automatic restic call"

            def list_one(folder):
                expected.append(base + ['--no-lock', 'ls', '--', SNAPSHOT, folder])

            def folder(name, count):
                wait(lambda: named(f'Snapshot folder: {name}') and named(f'{count} snapshot entries'),
                     f'Missing exact folder {name}, {count} entries')
                exact_calls()

            assert calls() == [], "Opening Backups read repository metadata automatically"
            click('List snapshots')
            expected.append(base + ['snapshots'])
            browse_name = 'Browse snapshot: ' + SNAPSHOT
            wait(lambda: buttons(browse_name), 'Missing exact snapshot row action')
            exact_calls()
            click('Select snapshot', 'Snapshot: ' + SELECTED)
            def independent_selection():
                return (len(buttons('Selected')) == 1
                        and len(buttons('Selected', 'Snapshot: ' + SELECTED)) == 1
                        and len(buttons('Select snapshot', 'Snapshot: ' + SNAPSHOT)) == 1)
            wait(independent_selection, 'Snapshot A alone selected for restore')
            exact_calls()
            click(browse_name)
            list_one('/')
            folder('/', 13)
            wait(lambda: focused('Back to snapshots'), 'Browse must focus Back to snapshots')
            assert not buttons('Open snapshot folder: /link')
            wait(lambda: named('Snapshot entries page 1 of 2'), 'Missing first page')
            click('Next entries')
            wait(lambda: named('Snapshot entries page 2 of 2'), 'Missing second page')
            exact_calls()
            wait(lambda: named('Symbolic link: /link · Link not followed'), 'Inert link not exposed')
            assert not buttons('Open snapshot folder: /link')
            click('Previous entries')
            wait(lambda: named('Snapshot entries page 1 of 2'), 'Previous page not restored')
            exact_calls()
            click('Open snapshot folder: /docs')
            list_one('/docs')
            folder('/docs', 2)
            wait(lambda: named('File: /docs/گزارش.txt · 17 B'), 'Missing exact Persian file metadata')
            click('Open snapshot folder: /docs/empty')
            list_one('/docs/empty')
            folder('/docs/empty', 0)
            wait(lambda: named('This snapshot folder is empty.'), 'Missing empty state')
            click('Back')
            list_one('/docs')
            folder('/docs', 2)
            click('Up one folder')
            list_one('/')
            folder('/', 13)
            click('Refresh folder')
            list_one('/')
            wait(lambda: calls() == expected and named('13 snapshot entries'), 'Refresh did not issue exact one folder query')
            wait(lambda: not named('Reading snapshot folder: /'), 'Refresh not completed')
            click('Open snapshot folder: /broken')
            list_one('/broken')
            wait(lambda: named('The folder, repository or restic executable was not found. Requested: /broken')
                 and named('Snapshot folder: /'), 'Error must preserve previous root listing')
            exact_calls()
            click('Retry folder')
            list_one('/broken')
            wait(lambda: calls() == expected and named('The folder, repository or restic executable was not found. Requested: /broken'),
                 'Explicit retry not recorded')
            click('Back to snapshots')
            wait(lambda: buttons(browse_name) and not named('Snapshot folder: /'), 'Snapshot list not retained')
            wait(lambda: focused(browse_name), 'Focus did not return to original snapshot row')
            wait(independent_selection, 'Browsing B changed the independent selected snapshot A')
            exact_calls()
            # Delay the next synthetic B request, close while busy, then
            # release only this fixture. A late result must never reopen it.
            (root / 'delay-once').touch()
            click(browse_name)
            list_one('/')
            wait(lambda: (root / 'delay-started').is_file() and named('Reading snapshot folder: /'),
                 'Synthetic B request did not reach the controlled barrier')
            click('Back to snapshots')
            assert not named('Reading snapshot folder: /')
            (root / 'release-delay').touch()
            wait(lambda: buttons(browse_name) and independent_selection(),
                 'Late reply did not restore the independent snapshot list')
            assert not named('Snapshot folder: /')
            exact_calls()
            click('Overview')
            click('Backups')
            wait(lambda: buttons(browse_name), 'Returning to Backups lost snapshot list')
            assert not named('Snapshot folder: /')
            exact_calls()
            assert not list((root / 'repo').iterdir()), 'Synthetic repo changed'
            assert stamp(root / 'password') == password_before, 'Password file metadata changed'
            assert (root / 'password').read_text() == 'synthetic only\n'
            print('Native snapshot browser: exact explicit root/folder/Back/Up/refresh/retry calls, '
                  'local pages, inert link and Persian file labels, empty and error state, '
                  'focus and list restoration; snapshot A stays selected while browsing B, '
                  'busy close ignores late reply; synthetic repo unchanged.')
        except BaseException:
            log.seek(0)
            print(log.read()[-2000:], file=sys.stderr)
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
    parser.add_argument('binary', type=Path)
    parser.add_argument('--inside', type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    if args.inside is not None:
        drive(binary, args.inside.resolve(strict=True))
        return
    with tempfile.TemporaryDirectory(prefix='pira-snapshot-browse-smoke-') as scratch:
        root = Path(scratch).resolve()
        setup(root)
        env = os.environ.copy()
        for key in ('DISPLAY', 'XAUTHORITY', 'WAYLAND_DISPLAY', 'DBUS_SESSION_BUS_ADDRESS', 'AT_SPI_BUS_ADDRESS'):
            env.pop(key, None)
        for key, folder in (('HOME', 'home'), ('XDG_CONFIG_HOME', 'config'), ('XDG_DATA_HOME', 'data'),
                            ('XDG_CACHE_HOME', 'cache'), ('XDG_STATE_HOME', 'state'), ('XDG_RUNTIME_DIR', 'runtime')):
            env[key] = str(root / folder)
        env.update(PATH=f"{root / 'bin'}:{env['PATH']}", GSETTINGS_BACKEND='memory',
                   LIBGL_ALWAYS_SOFTWARE='1', PIRA_TEST_SNAPSHOT_BROWSE_ROOT=str(root))
        command = ['dbus-run-session', '--', 'xvfb-run', '-a', '-s', '-screen 0 1280x960x24 -nolisten tcp',
                   sys.executable, str(Path(__file__).resolve()), str(binary), '--inside', str(root)]
        with subprocess.Popen(command, env=env, start_new_session=True) as process:
            try:
                code = process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError('Private snapshot browse smoke exceeded 120 seconds') from None
            if code:
                raise subprocess.CalledProcessError(code, command)


if __name__ == '__main__':
    main()
