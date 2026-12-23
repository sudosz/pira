#!/usr/bin/env python3
"""Native retention preview/paging with a strict synthetic provider, no real repo."""
import argparse
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time


def run(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=8, **kwargs)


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
    common = ['/fixture/Projects'] + [f'/fixture/Photos-{i}' for i in range(1, 8)]
    groups = []
    for index, last in enumerate(('/fixture/یادداشت‌ها/2026 - Alpha',
                                   '/fixture/Photos 2026/گزارش ' + 'long-' * 30 + 'Beta')):
        ids = [{'id': f'{(index + 1) * 100 + number:064x}'} for number in range(9)]
        groups.append({'host': 'same-host', 'paths': common + [last],
                       'keep': ids[:1], 'remove': ids[1:]})
    (root / 'provider.json').write_text(json.dumps(groups, ensure_ascii=False))
    shim = root / 'bin/restic'
    shim.write_text('''#!/usr/bin/python3
import json, sys
from pathlib import Path
root = Path(__file__).resolve().parent.parent
expected = ['--no-cache', '--quiet', '--json', '--repo', str(root / 'repo'),
            '--password-file', str(root / 'password'), '--no-lock', 'forget', '--dry-run',
            '--group-by', 'host,paths', '--keep-last', '1']
with (root / 'calls.jsonl').open('a') as out:
    print(json.dumps(sys.argv[1:]), file=out)
if sys.argv[1:] != expected:
    sys.exit(99)
print((root / 'provider.json').read_text())
''')
    shim.chmod(0o700)


def drive(binary, root, legacy):
    if (os.environ.get('PIRA_TEST_RETENTION_ROOT') != str(root)
            or os.environ.get('XDG_RUNTIME_DIR') != str(root / 'runtime')
            or not re.fullmatch(r':\d+(?:\.\d+)?', os.environ.get('DISPLAY', ''))
            or not os.environ.get('DBUS_SESSION_BUS_ADDRESS')
            or os.environ.get('WAYLAND_DISPLAY')):
        raise RuntimeError('Refusing to drive outside the private X11/D-Bus session')
    import gi
    gi.require_version('Atspi', '2.0')
    from gi.repository import Atspi, GLib
    run('gdbus', 'call', '--session', '--dest', 'org.a11y.Bus', '--object-path', '/org/a11y/bus',
        '--method', 'org.freedesktop.DBus.Properties.Set', 'org.a11y.Status', 'IsEnabled', '<true>')
    Atspi.set_timeout(2000, 2000)
    Atspi.init()
    desktop = Atspi.get_desktop(0)
    groups = json.loads((root / 'provider.json').read_text())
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
                    except GLib.Error:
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

            def buttons(name):
                return [n for n in tree(appnode()) if n.get_name() == name and is_button(n)]

            def visible_button_names():
                return [n.get_name() for n in tree(appnode()) if is_button(n)]

            def wait_count(prefix, count):
                wait(lambda: sum(name.startswith(prefix) for name in visible_button_names()) == count,
                     f'Expected {count} buttons beginning {prefix!r}')

            def page(title, value):
                if not legacy:
                    label = f'{title} page {value} of 2'
                    wait(lambda: any(n.get_name() == label for n in tree(appnode())),
                         f'Missing accessible page state {label}')

            wait(appnode, 'Missing accessible desktop')
            windows = run('xdotool', 'search', '--onlyvisible', '--pid', str(app.pid),
                          capture_output=True, text=True).stdout.splitlines()
            assert len(windows) == 1, 'Expected one private Pira window'
            window = windows[0]
            run('xdotool', 'windowfocus', '--sync', window)
            geometry = dict(line.split('=', 1) for line in run('xdotool', 'getwindowgeometry', '--shell',
                            window, capture_output=True, text=True).stdout.splitlines() if '=' in line)
            width, height = int(geometry['WIDTH']), int(geometry['HEIGHT'])

            def click(name, index=0, count=1, parent_prefix=None):
                nodes = wait(lambda: buttons(name) if len(buttons(name)) == count else None,
                             f'Missing button {name!r}')
                n = nodes[index]
                if name == 'Retention preview':
                    print(f'Native Retention preview role: {int(n.get_role())} ({n.get_role_name()})', flush=True)
                if parent_prefix is not None:
                    assert n.get_parent().get_name().startswith(parent_prefix), f'Missing row context for {name!r}'
                # GPUI exposes the window-local content bounds; pages extend past
                # the viewport. Scroll only the isolated window before clicking.
                for _ in range(32):
                    rect = n.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
                    if rect.height > 0 and 75 <= rect.y and rect.y + rect.height <= height - 45:
                        break
                    direction = '5' if rect.y + rect.height > height - 45 else '4'
                    run('xdotool', 'mousemove', '--window', window, str(width - 100),
                        str(height // 2), 'click', direction)
                    time.sleep(.12)
                else:
                    raise RuntimeError(f'Button could not be scrolled into view: {name}')
                run('xdotool', 'mousemove', '--window', window, str(rect.x + rect.width // 2),
                    str(rect.y + rect.height // 2), 'click', '1')
                time.sleep(.4)

            def copy_exact(name, expected, parent_prefix=None):
                click(name, parent_prefix=parent_prefix)
                def clipboard_matches():
                    result = subprocess.run(['xclip', '-selection', 'clipboard', '-out'],
                                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=3)
                    return result.returncode == 0 and result.stdout == expected.encode()
                wait(clipboard_matches, f'Clipboard mismatch for {name!r}')

            click('Retention preview')
            click('Keep latest 1')
            wait_count('View group', 2)
            for index, group in enumerate(groups):
                click('View group details' if legacy else f'View group {index + 1} details',
                      index if legacy else 0, 2 if legacy else 1,
                      None if legacy else f'Retention group {index + 1}')
                wait_count('Copy source path', 8)
                wait_count('Copy snapshot ID', 8)
                page('Source paths', 1)
                page('Snapshot IDs', 1)
                click('Next source paths')
                wait_count('Copy source path', 1)
                wait_count('Copy snapshot ID', 8)
                page('Source paths', 2)
                page('Snapshot IDs', 1)
                copy_exact('Copy source path' if legacy else 'Copy source path 9',
                           group['paths'][8], None if legacy else 'Source path 9:')
                click('Next snapshot IDs')
                wait_count('Copy snapshot ID', 1)
                page('Snapshot IDs', 2)
                copy_exact('Copy snapshot ID' if legacy else 'Copy snapshot ID 9',
                           group['remove'][-1]['id'], None if legacy else 'Snapshot 9:')
                wait_count('Copy source path', 1)
                click('Previous source paths')
                page('Source paths', 1)
                wait_count('Copy source path', 8)
                wait_count('Copy snapshot ID', 1)
                click('Back to groups')
                wait_count('View group', 2)
            assert len((root / 'calls.jsonl').read_text().splitlines()) == 1
            assert not list((root / 'repo').iterdir()), 'Synthetic repository was changed'
            assert (root / 'password').read_text() == 'synthetic only\n'
            print('Native retention: two groups, independent pagers, exact paths and IDs, reset; strict dry-run fixture unchanged.')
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
    parser.add_argument('--legacy-labels', action='store_true', help='Probe prior packages without new row labels')
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    if args.inside is not None:
        drive(binary, args.inside.resolve(strict=True), args.legacy_labels)
        return
    with tempfile.TemporaryDirectory(prefix='pira-retention-smoke-') as scratch:
        root = Path(scratch).resolve()
        setup(root)
        env = os.environ.copy()
        for key in ('DISPLAY', 'XAUTHORITY', 'WAYLAND_DISPLAY', 'DBUS_SESSION_BUS_ADDRESS', 'AT_SPI_BUS_ADDRESS'):
            env.pop(key, None)
        for key, folder in (('HOME', 'home'), ('XDG_CONFIG_HOME', 'config'), ('XDG_DATA_HOME', 'data'),
                            ('XDG_CACHE_HOME', 'cache'), ('XDG_STATE_HOME', 'state'), ('XDG_RUNTIME_DIR', 'runtime')):
            env[key] = str(root / folder)
        env.update(PATH=f"{root / 'bin'}:{env['PATH']}", GSETTINGS_BACKEND='memory',
                   LIBGL_ALWAYS_SOFTWARE='1', PIRA_TEST_RETENTION_ROOT=str(root))
        command = ['dbus-run-session', '--', 'xvfb-run', '-a', '-s', '-screen 0 1280x960x24 -nolisten tcp',
                   sys.executable, str(Path(__file__).resolve()), str(binary), '--inside', str(root)]
        if args.legacy_labels:
            command.append('--legacy-labels')
        with subprocess.Popen(command, env=env, start_new_session=True) as process:
            try:
                code = process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
                raise RuntimeError('Private retention smoke exceeded 120 seconds') from None
            if code:
                raise subprocess.CalledProcessError(code, command)


if __name__ == '__main__':
    main()
