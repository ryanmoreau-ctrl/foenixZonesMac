"""Start the editor / settings as separate processes."""

import os
import subprocess
import sys

PKG_PARENT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def _spawn(flag, args=()):
    env = dict(os.environ)
    if getattr(sys, "frozen", False):  # .app bundle: re-run our own executable
        cmd = [sys.executable, flag]
    else:
        env["PYTHONPATH"] = PKG_PARENT + (os.pathsep + env["PYTHONPATH"] if env.get("PYTHONPATH") else "")
        cmd = [sys.executable, "-m", "foenixzones.daemon", flag]
    return subprocess.Popen(cmd + list(args), env=env, stdin=subprocess.DEVNULL, start_new_session=True)


def launch_editor(monitor_id=None):
    args = ["--monitor", monitor_id] if monitor_id else []
    return _spawn("--editor", args)


def launch_settings():
    return _spawn("--settings")
