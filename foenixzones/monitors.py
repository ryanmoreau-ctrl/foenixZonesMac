"""Monitor enumeration in global display coordinates (points, origin at the top-left of the main display).

These are the coordinates the Accessibility API and Quartz events use.
"""

import AppKit

from .layouts import Rect, union_all

ALL_MONITORS_ID = "all-monitors"


class Monitor:
    def __init__(self, index, mid, name, geometry, workarea, scale, primary, screen=None):
        self.index = index
        self.id = mid
        self.name = name
        self.geometry = geometry
        self.workarea = workarea
        self.scale = scale  # always 1: everything works in points
        self.primary = primary
        self.screen = screen

    @property
    def vertical(self):
        return self.geometry.h > self.geometry.w

    def __repr__(self):
        return "Monitor(%s, %r, work=%r)" % (self.id, self.geometry, self.workarea)


def main_height():
    screens = AppKit.NSScreen.screens()
    return screens[0].frame().size.height if screens else 0


def cocoa_to_global(frame, h0=None):
    """NSRect (bottom-left origin) -> Rect in global top-left coordinates."""
    h0 = main_height() if h0 is None else h0
    (x, y), (w, h) = frame
    return Rect(x, h0 - (y + h), w, h)


def global_to_cocoa(rect, h0=None):
    h0 = main_height() if h0 is None else h0
    return ((rect.x, h0 - rect.bottom), (rect.w, rect.h))


def list_monitors():
    screens = list(AppKit.NSScreen.screens() or [])
    if not screens:
        return []
    h0 = screens[0].frame().size.height
    out = []
    seen = {}
    for i, sc in enumerate(screens):
        try:
            model = str(sc.localizedName())
        except AttributeError:
            model = "Display %d" % (i + 1)
        mid = model
        if mid in seen:
            seen[mid] += 1
            mid = "%s#%d" % (mid, seen[mid])
        else:
            seen[mid] = 0
        primary = i == 0
        name = "%d: %s%s" % (i + 1, model, " (main)" if primary else "")
        out.append(Monitor(i, mid, name, cocoa_to_global(sc.frame(), h0), cocoa_to_global(sc.visibleFrame(), h0),
                           1, primary, sc))
    out.sort(key=lambda mo: (mo.geometry.x, mo.geometry.y))
    for i, mo in enumerate(out):
        mo.index = i
    return out


def spanning_monitor(monitors):
    """Virtual monitor covering all monitors (span zones across monitors)."""
    geo = union_all(m.geometry for m in monitors)
    work = union_all(m.workarea for m in monitors)
    return Monitor(0, ALL_MONITORS_ID, "All monitors", geo, work, 1, True)


def monitor_at(monitors, x, y):
    for m in monitors:
        if m.geometry.contains(x, y):
            return m
    best = None
    for m in monitors:
        d = (m.geometry.cx - x) ** 2 + (m.geometry.cy - y) ** 2
        if best is None or d < best[0]:
            best = (d, m)
    return best[1] if best else None


def monitor_for_rect(monitors, rect):
    best, area = None, -1
    for m in monitors:
        inter = m.geometry.intersection(rect)
        a = inter.area() if inter else 0
        if a > area:
            best, area = m, a
    if area <= 0:
        return monitor_at(monitors, rect.cx, rect.cy)
    return best


def pointer_position():
    p = AppKit.NSEvent.mouseLocation()
    return p.x, main_height() - p.y
