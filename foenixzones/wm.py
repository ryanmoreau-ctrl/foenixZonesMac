"""Window management on macOS through the Accessibility (AX) API.

Zone bookkeeping that the X11 build stored in window properties is kept in memory
here, keyed by the window's AX element.
"""

import os

import AppKit
import ApplicationServices as AX
import Quartz

from . import spaces
from .layouts import Rect

STANDARD_SUBROLES = {"AXStandardWindow"}
CHILD_SUBROLES = {"AXDialog", "AXSystemDialog", "AXFloatingWindow"}


def is_trusted(prompt=False):
    if prompt:
        return bool(AX.AXIsProcessTrustedWithOptions({AX.kAXTrustedCheckOptionPrompt: True}))
    return bool(AX.AXIsProcessTrusted())


def _get(elem, attr):
    try:
        err, value = AX.AXUIElementCopyAttributeValue(elem, attr, None)
    except Exception:
        return None
    return value if err == AX.kAXErrorSuccess else None


def _set(elem, attr, value):
    try:
        return AX.AXUIElementSetAttributeValue(elem, attr, value) == AX.kAXErrorSuccess
    except Exception:
        return False


def _point(v):
    ok, p = AX.AXValueGetValue(v, AX.kAXValueCGPointType, None)
    return (p.x, p.y) if ok else None


def _size(v):
    ok, s = AX.AXValueGetValue(v, AX.kAXValueCGSizeType, None)
    return (s.width, s.height) if ok else None


class Window:
    """An application window: the AX element plus the owning process."""

    __slots__ = ("elem", "pid")

    def __init__(self, elem, pid):
        self.elem = elem
        self.pid = pid

    def __eq__(self, other):
        return isinstance(other, Window) and self.elem == other.elem

    def __hash__(self):
        return hash(self.elem)

    # ---- attributes
    def get_name(self):
        return str(_get(self.elem, AX.kAXTitleAttribute) or "")

    def role(self):
        return _get(self.elem, AX.kAXRoleAttribute)

    def subrole(self):
        return _get(self.elem, AX.kAXSubroleAttribute)

    def geometry(self):
        p = _get(self.elem, AX.kAXPositionAttribute)
        s = _get(self.elem, AX.kAXSizeAttribute)
        if p is None or s is None:
            return None
        p, s = _point(p), _size(s)
        if p is None or s is None:
            return None
        return (int(round(p[0])), int(round(p[1])), int(round(s[0])), int(round(s[1])))

    def is_minimized(self):
        return bool(_get(self.elem, AX.kAXMinimizedAttribute))

    def is_fullscreen(self):
        return bool(_get(self.elem, "AXFullScreen"))

    def is_alive(self):
        return self.role() is not None

    def app(self):
        return AppKit.NSRunningApplication.runningApplicationWithProcessIdentifier_(self.pid)


class WindowManager:
    def __init__(self):
        self.own_pid = os.getpid()
        self.system = AX.AXUIElementCreateSystemWide()
        # window -> {"monitor", "desktop", "layout", "zones"} / (w, h)
        self.zone_info = {}
        self.restore_sizes = {}
        self.restore_frames = {}  # pre-"maximize" frames

    # ------------------------------------------------------------ queries
    def active_window(self):
        app = AppKit.NSWorkspace.sharedWorkspace().frontmostApplication()
        if app is None:
            return None
        pid = app.processIdentifier()
        ae = AX.AXUIElementCreateApplication(pid)
        w = _get(ae, AX.kAXFocusedWindowAttribute) or _get(ae, AX.kAXMainWindowAttribute)
        return Window(w, pid) if w is not None else None

    def app_windows(self, pid):
        ae = AX.AXUIElementCreateApplication(pid)
        return [Window(w, pid) for w in (_get(ae, AX.kAXWindowsAttribute) or [])]

    def windows_stacked(self, visible_only=True):
        """Windows on the current Space, bottom to top."""
        info = Quartz.CGWindowListCopyWindowInfo(
            Quartz.kCGWindowListOptionOnScreenOnly | Quartz.kCGWindowListExcludeDesktopElements,
            Quartz.kCGNullWindowID) or []
        pids, order = [], {}
        for i, d in enumerate(info):
            if d.get("kCGWindowLayer", 1) != 0:
                continue
            pid = int(d.get("kCGWindowOwnerPID", 0))
            b = d.get("kCGWindowBounds") or {}
            order.setdefault((pid, int(b.get("X", 0)), int(b.get("Y", 0)), int(b.get("Width", 0)),
                              int(b.get("Height", 0))), i)
            if pid not in pids:
                pids.append(pid)
        out = []
        for pid in pids:
            if pid == self.own_pid:
                continue
            for w in self.app_windows(pid):
                g = w.geometry()
                if g is None:
                    continue
                idx = order.get((pid,) + g)
                if idx is None:
                    if visible_only:
                        continue  # hidden tab, other Space, ...
                    idx = len(info)
                out.append((idx, w))
        out.sort(key=lambda t: -t[0])  # CG lists front to back
        return [w for _i, w in out]

    def window_at(self, x, y):
        """The window under a screen point (works for any app, top-most first)."""
        try:
            err, elem = AX.AXUIElementCopyElementAtPosition(self.system, float(x), float(y), None)
        except Exception:
            return None
        if err != AX.kAXErrorSuccess or elem is None:
            return None
        for _ in range(40):
            role = _get(elem, AX.kAXRoleAttribute)
            if role == AX.kAXWindowRole:
                break
            win = _get(elem, AX.kAXWindowAttribute)
            if win is not None and win != elem:
                elem = win
                continue
            parent = _get(elem, AX.kAXParentAttribute)
            if parent is None:
                return None
            elem = parent
        else:
            return None
        try:
            err, pid = AX.AXUIElementGetPid(elem, None)
        except Exception:
            return None
        return Window(elem, pid) if err == AX.kAXErrorSuccess else None

    def current_desktop(self):
        return spaces.current_desktop()

    def window_desktop(self, win):
        return self.current_desktop()

    def is_on_current_desktop(self, win):
        return True  # AX only reports windows of the active Space

    def frame_rect(self, win):
        g = win.geometry()
        return Rect(*g) if g else Rect(0, 0, 0, 0)

    def app_id(self, win):
        """Application identifier used for history and exclusions."""
        app = win.app()
        if app is None:
            return ""
        return str(app.bundleIdentifier() or app.localizedName() or "").lower()

    def app_names(self, win):
        names = {self.app_id(win)}
        app = win.app()
        if app is not None:
            names.add(str(app.localizedName() or "").lower())
            url = app.executableURL()
            if url is not None:
                names.add(os.path.basename(str(url.path())).lower())
        names.discard("")
        return names

    def is_excluded(self, win, excluded):
        if not excluded:
            return False
        names = self.app_names(win)
        title = win.get_name().lower()
        for ex in excluded:
            for n in names:
                if ex == n or ex in n:
                    return True
            if ex and ex in title and len(ex) > 3:
                return True
        return False

    def is_snappable(self, win, allow_children=False):
        if win is None or win.pid == self.own_pid:
            return False
        if win.role() != AX.kAXWindowRole:
            return False
        if not _settable(win.elem, AX.kAXPositionAttribute):
            return False
        sub = win.subrole()
        if sub in STANDARD_SUBROLES:
            return True
        return bool(allow_children and sub in CHILD_SUBROLES)

    # ------------------------------------------------------------ actions
    def move_resize(self, win, rect):
        if win.is_minimized():
            _set(win.elem, AX.kAXMinimizedAttribute, False)
        if win.is_fullscreen():
            _set(win.elem, "AXFullScreen", False)
        app = AX.AXUIElementCreateApplication(win.pid)
        # With "enhanced user interface" on (set by e.g. VoiceOver or Magnet) apps animate every change.
        enhanced = _get(app, "AXEnhancedUserInterface")
        if enhanced:
            _set(app, "AXEnhancedUserInterface", False)
        pos = AX.AXValueCreate(AX.kAXValueCGPointType, Quartz.CGPoint(rect.x, rect.y))
        size = AX.AXValueCreate(AX.kAXValueCGSizeType, Quartz.CGSize(rect.w, rect.h))
        # Size, move, size again: a window crossing displays can be clamped by the old one.
        _set(win.elem, AX.kAXSizeAttribute, size)
        _set(win.elem, AX.kAXPositionAttribute, pos)
        _set(win.elem, AX.kAXSizeAttribute, size)
        if enhanced:
            _set(app, "AXEnhancedUserInterface", True)

    def move_frame(self, win, x, y):
        _set(win.elem, AX.kAXPositionAttribute, AX.AXValueCreate(AX.kAXValueCGPointType, Quartz.CGPoint(x, y)))

    def activate(self, win):
        AX.AXUIElementPerformAction(win.elem, AX.kAXRaiseAction)
        app = win.app()
        if app is not None:
            app.activateWithOptions_(AppKit.NSApplicationActivateIgnoringOtherApps)

    def minimize(self, win):
        _set(win.elem, AX.kAXMinimizedAttribute, True)

    def maximize(self, win, workarea):
        """Fill the work area (the macOS green button means full screen, so this is done by hand)."""
        if win not in self.restore_frames:
            self.restore_frames[win] = self.frame_rect(win)
        self.move_resize(win, workarea)

    def is_maximized(self, win):
        return win in self.restore_frames

    def unmaximize(self, win):
        r = self.restore_frames.pop(win, None)
        if r is not None:
            self.move_resize(win, r)

    # ------------------------------------------------------------ zone bookkeeping
    def forget_dead(self):
        for store in (self.zone_info, self.restore_sizes, self.restore_frames):
            for w in [w for w in store if not w.is_alive()]:
                store.pop(w, None)

    def set_zone_info(self, win, monitor_id, desktop, layout_id, zones):
        if zones is None:
            self.zone_info.pop(win, None)
        else:
            self.zone_info[win] = {"monitor": monitor_id, "desktop": desktop, "layout": layout_id,
                                   "zones": list(zones)}
        self.restore_frames.pop(win, None)

    def get_zone_info(self, win):
        return self.zone_info.get(win)

    def snapped_windows(self):
        return list(self.zone_info)

    def set_restore_size(self, win, size):
        if size is None:
            self.restore_sizes.pop(win, None)
        else:
            self.restore_sizes[win] = tuple(size)

    def get_restore_size(self, win):
        return self.restore_sizes.get(win)


def _settable(elem, attr):
    try:
        err, ok = AX.AXUIElementIsAttributeSettable(elem, attr, None)
    except Exception:
        return False
    return err == AX.kAXErrorSuccess and bool(ok)
