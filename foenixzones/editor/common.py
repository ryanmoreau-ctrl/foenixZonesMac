"""Shared editor helpers: layout previews and cards."""

import AppKit
import objc

from .. import layouts, ui
from ..draw import Ctx, accent, draw_label, rounded
from ..layouts import Rect

CARD_W = 190
PREVIEW_W = 170


def fg():
    c = AppKit.NSColor.labelColor().colorUsingColorSpace_(AppKit.NSColorSpace.sRGBColorSpace())
    return (c.redComponent(), c.greenComponent(), c.blueComponent())


def preview_height(work, width=PREVIEW_W):
    aspect = work.h / float(max(1, work.w))
    return int(width * min(1.4, max(0.35, aspect)))


def draw_preview(cr, resolved, work, x0, y0, W, H):
    """Thumbnail of a resolved layout for a monitor aspect ratio."""
    col = accent()
    f = fg()
    cr.set_source_rgba(*f, 0.06)
    rounded(cr, x0, y0, W, H, 6)
    cr.fill()
    if not resolved or resolved["kind"] == "blank":
        draw_label(cr, "No zones", x0 + W / 2.0, y0 + H / 2.0, 12, f, 0.45, bold=False)
        return
    # Render the layout at real size then scale into the thumbnail
    rects = layouts.zone_rects(resolved, Rect(0, 0, work.w, work.h))
    sx, sy = (W - 8) / float(work.w), (H - 8) / float(work.h)
    for r in rects:
        x, y, w, h = x0 + 4 + r.x * sx, y0 + 4 + r.y * sy, max(2, r.w * sx), max(2, r.h * sy)
        cr.set_source_rgba(*col, 0.35)
        rounded(cr, x + 1, y + 1, w - 2, h - 2, 3)
        cr.fill_preserve()
        cr.set_source_rgba(*col, 0.9)
        cr.set_line_width(1)
        cr.stroke()


class CardView(AppKit.NSView):
    """Clickable layout card: preview, name, badge and an edit button."""

    def initWithName_resolved_work_selected_apply_edit_badge_(self, name, resolved, work, selected, on_apply,
                                                              on_edit, badge):
        ph = preview_height(work)
        h = 10 + ph + 8 + 22 + (18 if badge else 0) + 8
        self = objc.super(CardView, self).initWithFrame_(((0, 0), (CARD_W, h)))
        self.ph = ph
        self.name, self.resolved, self.work, self.selected = name, resolved, work, selected
        self.on_apply, self.badge, self.hover = on_apply, badge, False
        edit = ui.icon_button("pencil", "Edit layout", on_edit)
        edit.setFrame_(((CARD_W - 34, 10 + ph + 5), (24, 24)))
        self.addSubview_(edit)
        self.setToolTip_("Click to apply “%s” to this display" % name)
        self.addTrackingArea_(AppKit.NSTrackingArea.alloc().initWithRect_options_owner_userInfo_(
            ((0, 0), (0, 0)), AppKit.NSTrackingMouseEnteredAndExited | AppKit.NSTrackingActiveInActiveApp |
            AppKit.NSTrackingInVisibleRect, self, None))
        return self

    def isFlipped(self):
        return True

    def mouseEntered_(self, _e):
        self.hover = True
        self.setNeedsDisplay_(True)

    def mouseExited_(self, _e):
        self.hover = False
        self.setNeedsDisplay_(True)

    def mouseDown_(self, _e):
        pass

    def mouseUp_(self, e):
        p = self.convertPoint_fromView_(e.locationInWindow(), None)
        if AppKit.NSPointInRect(p, self.bounds()):
            self.on_apply()

    def drawRect_(self, _r):
        cr = Ctx()
        W, H = self.bounds().size
        f, col = fg(), accent()
        if self.selected:
            cr.set_source_rgba(*col, 0.14)
        else:
            cr.set_source_rgba(*f, 0.07 if self.hover else 0.035)
        rounded(cr, 1, 1, W - 2, H - 2, 8)
        cr.fill_preserve()
        if self.selected:
            cr.set_source_rgba(*col, 1)
            cr.set_line_width(2)
        else:
            cr.set_source_rgba(*f, 0.1)
            cr.set_line_width(1)
        cr.stroke()
        draw_preview(cr, self.resolved, self.work, 10, 10, W - 20, self.ph)
        draw_text(self.name, 12, True, AppKit.NSColor.labelColor(), (10, 10 + self.ph + 9), W - 50)
        if self.badge:
            draw_text(self.badge, 10.5, False, AppKit.NSColor.secondaryLabelColor(), (10, 10 + self.ph + 31), W - 20)


def draw_text(text, size, bold, color, origin, width):
    font = AppKit.NSFont.boldSystemFontOfSize_(size) if bold else AppKit.NSFont.systemFontOfSize_(size)
    para = AppKit.NSMutableParagraphStyle.alloc().init()
    para.setLineBreakMode_(AppKit.NSLineBreakByTruncatingTail)
    s = AppKit.NSAttributedString.alloc().initWithString_attributes_(text, {
        AppKit.NSFontAttributeName: font, AppKit.NSForegroundColorAttributeName: color,
        AppKit.NSParagraphStyleAttributeName: para})
    s.drawInRect_((origin, (width, size * 1.5)))
