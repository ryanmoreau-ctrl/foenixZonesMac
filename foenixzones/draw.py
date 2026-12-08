"""A small cairo-like drawing context over CoreGraphics, for flipped (top-left origin) NSViews."""

import AppKit
import Quartz


class Ctx:
    def __init__(self, cg=None):
        self.cg = cg if cg is not None else AppKit.NSGraphicsContext.currentContext().CGContext()
        self.rgba = (0, 0, 0, 1)
        self.path = Quartz.CGPathCreateMutable()

    # ---- state
    def set_source_rgba(self, r, g, b, a=1.0):
        self.rgba = (r, g, b, a)
        Quartz.CGContextSetRGBFillColor(self.cg, r, g, b, a)
        Quartz.CGContextSetRGBStrokeColor(self.cg, r, g, b, a)

    def set_source_rgb(self, r, g, b):
        self.set_source_rgba(r, g, b, 1.0)

    def set_line_width(self, w):
        Quartz.CGContextSetLineWidth(self.cg, w)

    def set_dash(self, dashes, offset=0):
        Quartz.CGContextSetLineDash(self.cg, offset, dashes or None, len(dashes or []))

    def scale(self, sx, sy):
        Quartz.CGContextScaleCTM(self.cg, sx, sy)

    # ---- paths
    def new_path(self):
        self.path = Quartz.CGPathCreateMutable()

    def rectangle(self, x, y, w, h):
        Quartz.CGPathAddRect(self.path, None, Quartz.CGRectMake(x, y, w, h))

    def rounded_rectangle(self, x, y, w, h, r):
        r = max(0, min(r, w / 2.0, h / 2.0))
        if w <= 0 or h <= 0:
            return
        Quartz.CGPathAddRoundedRect(self.path, None, Quartz.CGRectMake(x, y, w, h), r, r)

    def move_to(self, x, y):
        Quartz.CGPathMoveToPoint(self.path, None, x, y)

    def line_to(self, x, y):
        Quartz.CGPathAddLineToPoint(self.path, None, x, y)

    def arc(self, cx, cy, r, a1, a2):
        Quartz.CGPathAddArc(self.path, None, cx, cy, r, a1, a2, False)

    def close_path(self):
        Quartz.CGPathCloseSubpath(self.path)

    # ---- painting
    def fill(self):
        self.fill_preserve()
        self.new_path()

    def fill_preserve(self):
        Quartz.CGContextAddPath(self.cg, self.path)
        Quartz.CGContextFillPath(self.cg)

    def stroke(self):
        Quartz.CGContextAddPath(self.cg, self.path)
        Quartz.CGContextStrokePath(self.cg)
        self.new_path()

    def clear(self):
        b = Quartz.CGContextGetClipBoundingBox(self.cg)
        Quartz.CGContextClearRect(self.cg, b)

    def paint(self):
        Quartz.CGContextFillRect(self.cg, Quartz.CGContextGetClipBoundingBox(self.cg))


def rounded(cr, x, y, w, h, r):
    cr.rounded_rectangle(x, y, w, h, r)


def nscolor(rgb, alpha=1.0):
    return AppKit.NSColor.colorWithSRGBRed_green_blue_alpha_(rgb[0], rgb[1], rgb[2], alpha)


def text_size(text, size, bold=True):
    font = AppKit.NSFont.boldSystemFontOfSize_(size) if bold else AppKit.NSFont.systemFontOfSize_(size)
    s = AppKit.NSAttributedString.alloc().initWithString_attributes_(text, {AppKit.NSFontAttributeName: font})
    return s, s.size()


def draw_label(cr, text, cx, cy, size, rgb, alpha=1.0, bold=True):
    """Centered text; ``cr`` must belong to the current (flipped) NSGraphicsContext."""
    font = AppKit.NSFont.boldSystemFontOfSize_(size) if bold else AppKit.NSFont.systemFontOfSize_(size)
    attrs = {AppKit.NSFontAttributeName: font, AppKit.NSForegroundColorAttributeName: nscolor(rgb, alpha)}
    s = AppKit.NSAttributedString.alloc().initWithString_attributes_(text, attrs)
    sz = s.size()
    s.drawAtPoint_((cx - sz.width / 2.0, cy - sz.height / 2.0))
    return sz.width, sz.height


def accent():
    c = AppKit.NSColor.controlAccentColor().colorUsingColorSpace_(AppKit.NSColorSpace.sRGBColorSpace())
    return (c.redComponent(), c.greenComponent(), c.blueComponent())


def is_dark():
    try:
        name = AppKit.NSApp().effectiveAppearance().bestMatchFromAppearancesWithNames_(
            [AppKit.NSAppearanceNameAqua, AppKit.NSAppearanceNameDarkAqua])
        return name == AppKit.NSAppearanceNameDarkAqua
    except Exception:
        return False


def parse_color(hexstr, fallback=(0, 0.55, 1)):
    try:
        h = (hexstr or "").lstrip("#")
        if len(h) == 3:
            h = "".join(c * 2 for c in h)
        return tuple(int(h[i:i + 2], 16) / 255.0 for i in (0, 2, 4))
    except (ValueError, TypeError):
        return fallback


