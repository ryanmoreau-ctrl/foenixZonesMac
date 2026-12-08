"""Click-through translucent window that draws the zones of one monitor."""

import AppKit
import objc

from . import mainloop
from .draw import Ctx, accent, draw_label, is_dark, parse_color
from .monitors import global_to_cocoa


def theme_colors(settings):
    """(highlight, inactive, border, number) RGB tuples."""
    if settings.get("use_system_theme", True):
        highlight = accent()
        if is_dark():
            return highlight, (0.13, 0.13, 0.13), (0.35, 0.35, 0.35), (1, 1, 1)
        return highlight, (0.96, 0.99, 1), (1, 1, 1), (0, 0, 0)
    return (parse_color(settings.get("zone_highlight_color")),
            parse_color(settings.get("zone_color"), (0.96, 0.99, 1)),
            parse_color(settings.get("zone_border_color"), (1, 1, 1)),
            parse_color(settings.get("zone_number_color"), (0, 0, 0)))


def draw_zones(cr, rects, highlighted, settings, origin=(0, 0), scale=1.0, numbers=True, opacity=None):
    """Draw zone rectangles (global coordinates) on a drawing context."""
    hl, inactive, border, number = theme_colors(settings)
    alpha = (settings.get("highlight_opacity", 50) if opacity is None else opacity) / 100.0
    ox, oy = origin
    for i, r in enumerate(rects):
        x = (r.x - ox) / scale
        y = (r.y - oy) / scale
        w = r.w / scale
        h = r.h / scale
        is_hl = i in highlighted
        cr.set_source_rgba(*(hl if is_hl else inactive), alpha)
        cr.rectangle(x, y, w, h)
        cr.fill()
        cr.set_source_rgba(*(hl if is_hl else border), min(1.0, alpha + 0.4))
        cr.set_line_width(2 if is_hl else 1)
        cr.rectangle(x + 0.5, y + 0.5, w - 1, h - 1)
        cr.stroke()
        if numbers and settings.get("show_zone_number", True) and w > 20 and h > 20:
            size = max(10, min(48, int(min(w, h) / 6)))
            draw_label(cr, str(i + 1), x + w / 2.0, y + h / 2.0, size, number, min(1.0, alpha + 0.5))


class ZoneView(AppKit.NSView):
    def initWithOverlay_(self, overlay):
        self = objc.super(ZoneView, self).initWithFrame_(((0, 0), (1, 1)))
        self.overlay = overlay
        return self

    def isFlipped(self):
        return True

    def drawRect_(self, _rect):
        ov = self.overlay
        g = ov.monitor.geometry
        draw_zones(Ctx(), ov.rects, ov.highlighted, ov.settings, origin=(g.x, g.y))


class ZoneOverlay:
    def __init__(self, monitor, settings):
        self.monitor = monitor
        self.settings = settings
        self.rects = []
        self.highlighted = set()
        self._fade_id = None
        w = AppKit.NSWindow.alloc().initWithContentRect_styleMask_backing_defer_(
            global_to_cocoa(monitor.geometry), AppKit.NSWindowStyleMaskBorderless, AppKit.NSBackingStoreBuffered,
            False)
        w.setOpaque_(False)
        w.setBackgroundColor_(AppKit.NSColor.clearColor())
        w.setIgnoresMouseEvents_(True)
        w.setHasShadow_(False)
        w.setLevel_(AppKit.NSStatusWindowLevel)
        w.setReleasedWhenClosed_(False)
        w.setCollectionBehavior_(AppKit.NSWindowCollectionBehaviorCanJoinAllSpaces |
                                 AppKit.NSWindowCollectionBehaviorStationary |
                                 AppKit.NSWindowCollectionBehaviorFullScreenAuxiliary |
                                 AppKit.NSWindowCollectionBehaviorIgnoresCycle)
        self.view = ZoneView.alloc().initWithOverlay_(self)
        w.setContentView_(self.view)
        self.window = w

    def place(self):
        self.window.setFrame_display_(global_to_cocoa(self.monitor.geometry), False)

    def queue_draw(self):
        self.view.setNeedsDisplay_(True)

    def set_zones(self, rects, highlighted=()):
        self.rects = rects
        self.highlighted = set(highlighted)
        self.queue_draw()

    def set_highlight(self, highlighted):
        highlighted = set(highlighted)
        if highlighted != self.highlighted:
            self.highlighted = highlighted
            self.queue_draw()

    def show_zones(self):
        self._cancel_fade()
        self.window.setAlphaValue_(1.0)
        if not self.window.isVisible():
            self.window.orderFrontRegardless()

    def hide_zones(self):
        self._cancel_fade()
        self.window.orderOut_(None)

    def flash(self, duration_ms=1000):
        self.highlighted = set()
        self.show_zones()
        steps = 10
        state = {"n": 0}

        def tick():
            state["n"] += 1
            if state["n"] <= 4:  # hold
                return True
            left = steps - (state["n"] - 4)
            if left <= 0:
                self._fade_id = None
                self.window.orderOut_(None)
                self.window.setAlphaValue_(1.0)
                return False
            self.window.setAlphaValue_(left / float(steps))
            return True

        self._fade_id = mainloop.timeout_add(max(10, duration_ms // (steps + 4)), tick)

    def _cancel_fade(self):
        if self._fade_id:
            mainloop.source_remove(self._fade_id)
            self._fade_id = None

    def destroy(self):
        self._cancel_fade()
        self.window.orderOut_(None)
        self.window.close()
