"""macOS integration: the system's own window tiling, and starting at login."""

import os
import plistlib
import sys

import Foundation

from . import APP_ID, config

WM_DOMAIN = "com.apple.WindowManager"
TILING_KEYS = ("EnableTilingByEdgeDrag", "EnableTopTilingByEdgeDrag")
LAUNCH_AGENT = os.path.expanduser("~/Library/LaunchAgents/%s.plist" % APP_ID)
PKG_PARENT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def _pref(key):
    return Foundation.CFPreferencesCopyAppValue(key, WM_DOMAIN)


def _set_pref(key, value):
    Foundation.CFPreferencesSetAppValue(key, value, WM_DOMAIN)
    Foundation.CFPreferencesAppSynchronize(WM_DOMAIN)


class EdgeTiling:
    """Temporarily turns off "Drag windows to screen edges to tile" (macOS 15+) so it does not fight zones."""

    def disable(self):
        state = config.load_json(config.STATE_FILE, {})
        if "edge-tiling" not in state:
            # None = key unset (system default, i.e. on)
            state["edge-tiling"] = {k: (None if _pref(k) is None else bool(_pref(k))) for k in TILING_KEYS}
            config.save_json(config.STATE_FILE, state)
        for k in TILING_KEYS:
            if _pref(k) is None or bool(_pref(k)):
                _set_pref(k, False)

    def restore(self):
        state = config.load_json(config.STATE_FILE, {})
        saved = state.pop("edge-tiling", None)
        if saved is None:
            return
        for k, v in saved.items():
            _set_pref(k, v)
        config.save_json(config.STATE_FILE, state)


# ---------------------------------------------------------------- login item

def app_bundle():
    """Path of foenixZones.app when running from it, else None."""
    contents = os.path.dirname(PKG_PARENT)
    if os.path.basename(PKG_PARENT) == "Resources" and os.path.basename(contents) == "Contents":
        return os.path.dirname(contents)
    return None


def launch_command():
    app = app_bundle()
    if app:  # launch through LaunchServices so the app keeps its Accessibility permission
        return ["/usr/bin/open", "-a", app]
    return [sys.executable, os.path.join(PKG_PARENT, "bin", "foenixzones")]


def autostart_enabled():
    return os.path.exists(LAUNCH_AGENT)


def set_autostart(enabled):
    if not enabled:
        if os.path.exists(LAUNCH_AGENT):
            os.remove(LAUNCH_AGENT)
        return
    os.makedirs(os.path.dirname(LAUNCH_AGENT), exist_ok=True)
    plist = {"Label": APP_ID, "ProgramArguments": launch_command(), "RunAtLoad": True,
             "ProcessType": "Interactive", "EnvironmentVariables": {"PYTHONPATH": PKG_PARENT}}
    with open(LAUNCH_AGENT, "wb") as f:
        plistlib.dump(plist, f)
