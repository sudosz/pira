# Synthetic rule fixture only; never imported or executed.
import os
import subprocess


def forbidden_shell_execution(path):
    # ruleid: no-shell-invocation
    subprocess.run("stat " + path, shell=True)
    # ruleid: no-shell-invocation
    os.system("stat " + path)


def inspect_path(path):
    # ok: no-shell-invocation
    subprocess.run(["stat", "--", path], check=True)
