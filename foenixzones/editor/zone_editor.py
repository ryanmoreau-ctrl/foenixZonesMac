"""Full-screen zone editors: grid (split/merge/resize) and canvas (free-form)."""

import copy

import AppKit
import objc

from .. import keys, layouts, ui
from ..draw import Ctx, accent, draw_label, rounded
from ..layouts import Rect
from ..monitors import global_to_cocoa

SPLITTER_GRAB = 8
CANVAS_EDGE = 10
CANVAS_SNAP = 12
MIN_ZONE = 50


class Ev:
    """The bits of an NSEvent the editors use, in view (work area) coordinates."""

    def __init__(self, view, e, with_point=True):
        flags = e.modifierFlags()
        self.shift = bool(flags & AppKit.NSEventModifierFlagShift)
        self.cmd = bool(flags & AppKit.NSEventModifierFlagCommand)
        self.ctrl = self.cmd  # ⌘ plays the role of Ctrl (⌃+arrows switches Spaces on macOS)
        if with_point:
            p = view.convertPoint_fromView_(e.locationInWindow(), None)
            self.x, self.y = p.x, p.y
        self.key = None
        if e.type() in (AppKit.NSEventTypeKeyDown, AppKit.NSEventTypeKeyUp):
            self.key = keys.KEYCODE_NAMES.get(e.keyCode())
            chars = e.charactersIgnoringModifiers() or ""
            if chars in ("+",):
                self.key = "plus"


class EditorView(AppKit.NSView):
    def initWithEditor_(self, editor):
        self = objc.super(EditorView, self).initWithFrame_(((0, 0), (1, 1)))
        self.editor = editor
        return self

    def isFlipped(self):
        return True

    def acceptsFirstResponder(self):
        return True

    def acceptsFirstMouse_(self, _e):
        return True

    def updateTrackingAreas(self):
        for t in list(self.trackingAreas()):
            self.removeTrackingArea_(t)
        self.addTrackingArea_(AppKit.NSTrackingArea.alloc().initWithRect_options_owner_userInfo_(
            self.bounds(), AppKit.NSTrackingMouseMoved | AppKit.NSTrackingActiveAlways |
            AppKit.NSTrackingInVisibleRect, self, None))
        objc.super(EditorView, self).updateTrackingAreas()

    def drawRect_(self, _r):
        self.editor._on_draw(Ctx())

    def mouseDown_(self, e):
        self.editor._press(Ev(self, e))

    def mouseUp_(self, e):
        self.editor._release(Ev(self, e))

    def mouseDragged_(self, e):
        self.editor._motion(Ev(self, e))

    def mouseMoved_(self, e):
        self.editor._motion(Ev(self, e))

    def keyDown_(self, e):
        if not self.editor._key_press(Ev(self, e, False)):
            objc.super(EditorView, self).keyDown_(e)

    def flagsChanged_(self, e):
        self.editor.flags_changed(Ev(self, e, False))


class KeyWindow(AppKit.NSWindow):
    """Borderless windows cannot become key unless told so."""

    def canBecomeKeyWindow(self):
        return True

    def canBecomeMainWindow(self):
        return True


class ZoneEditorBase:
    """Transparent full work-area window + floating toolbar."""

    def __init__(self, monitor, name, on_done):
        self.monitor = monitor
        self.name = name
        self.on_done = on_done
        self.work = Rect(0, 0, monitor.workarea.w, monitor.workarea.h)
        self._finished = False
        w = KeyWindow.alloc().initWithContentRect_styleMask_backing_defer_(
            global_to_cocoa(monitor.workarea), AppKit.NSWindowStyleMaskBorderless, AppKit.NSBackingStoreBuffered,
            False)
        w.setOpaque_(False)
        w.setBackgroundColor_(AppKit.NSColor.clearColor())
        w.setLevel_(AppKit.NSFloatingWindowLevel)
        w.setReleasedWhenClosed_(False)
        w.setAcceptsMouseMovedEvents_(True)
        w.setCollectionBehavior_(AppKit.NSWindowCollectionBehaviorMoveToActiveSpace)
        w.setTitle_("%s - zone editor" % name)
        self.area = EditorView.alloc().initWithEditor_(self)
        w.setContentView_(self.area)
        self.window = w
        self.toolbar = self._build_toolbar()

    def queue_draw(self):
        self.area.setNeedsDisplay_(True)

    # --------------------------------------------------------------- toolbar
    def toolbar_extra(self, views):
        pass

    def hint_text(self):
        return ""

    def _build_toolbar(self):
        tb = AppKit.NSPanel.alloc().initWithContentRect_styleMask_backing_defer_(
            ((0, 0), (380, 160)), AppKit.NSWindowStyleMaskTitled | AppKit.NSWindowStyleMaskUtilityWindow |
            AppKit.NSWindowStyleMaskHUDWindow | AppKit.NSWindowStyleMaskClosable,
            AppKit.NSBackingStoreBuffered, False)
        tb.setTitle_(self.name)
        tb.setLevel_(AppKit.NSFloatingWindowLevel + 1)
        tb.setReleasedWhenClosed_(False)
        tb.setHidesOnDeactivate_(False)
        tb.setBecomesKeyOnlyIfNeeded_(True)
        self._tb_delegate = _CloseDelegate.alloc().initWithCallback_(lambda: self.finish(False))
        tb.setDelegate_(self._tb_delegate)
        views = [ui.label(self.hint_text(), size=11, secondary=True, wrap_width=340)]
        self.toolbar_extra(views)
        views.append(ui.hstack([ui.button("Cancel", lambda: self.finish(False)),
                                ui.button("Save & apply", lambda: self.finish(True), primary=True)]))
        box = ui.vstack(views, spacing=10)
        box.setEdgeInsets_((12, 14, 14, 14))
        tb.setContentView_(box)
        box.layoutSubtreeIfNeeded()
        tb.setContentSize_(box.fittingSize())
        return tb

    def present_editor(self):
        self.window.makeKeyAndOrderFront_(None)
        wa = self.monitor.workarea
        size = self.toolbar.frame().size
        top_left = global_to_cocoa(Rect(wa.cx - size.width / 2, wa.y + 40, size.width, size.height))
        self.toolbar.setFrame_display_((top_left[0], size), True)
        self.toolbar.orderFront_(None)
        self.window.makeFirstResponder_(self.area)
        AppKit.NSApp().activateIgnoringOtherApps_(True)

    def finish(self, save):
        if self._finished:
            return
        self._finished = True
        result = self.result() if save else None
        self.toolbar.setDelegate_(None)
        self.toolbar.orderOut_(None)
        self.window.orderOut_(None)
        AppKit.NSCursor.arrowCursor().set()
        self.on_done(result)

    # --------------------------------------------------------------- drawing
    def _on_draw(self, cr):
        cr.set_source_rgba(0.08, 0.08, 0.1, 0.55)
        cr.paint()
        self.draw(cr, accent())

    def draw_zone(self, cr, r, number, col, selected=False, hovered=False):
        cr.set_source_rgba(*col, 0.45 if selected else (0.32 if hovered else 0.22))
        rounded(cr, r.x, r.y, r.w, r.h, 4)
        cr.fill_preserve()
        cr.set_source_rgba(*(col if selected else (1, 1, 1)), 0.95 if selected else 0.55)
        cr.set_line_width(3 if selected else 1.5)
        cr.stroke()
        if r.w > 60 and r.h > 60:
            size = max(14, min(64, int(min(r.w, r.h) / 6)))
            draw_label(cr, str(number), r.cx, r.cy - size * 0.4, size, (1, 1, 1), 0.95)
            draw_label(cr, "%d × %d" % (r.w, r.h), r.cx, r.cy + size * 0.9, max(10, size // 3),
                       (1, 1, 1), 0.75, bold=False)

    # hooks
    def draw(self, cr, col):
        raise NotImplementedError

    def result(self):
        raise NotImplementedError

    def _press(self, e):
        pass

    def _release(self, e):
        pass

    def _motion(self, e):
        pass

    def _key_press(self, e):
        if e.key == "Escape":
            self.finish(False)
            return True
        if e.key in ("Return", "KP_Enter") or (e.key == "s" and e.cmd):
            self.finish(True)
            return True
        return self.key_press(e)

    def key_press(self, e):
        return False

    def flags_changed(self, e):
        pass


class _CloseDelegate(AppKit.NSObject):
    def initWithCallback_(self, cb):
        self = objc.super(_CloseDelegate, self).init()
        self.cb = cb
        return self

    def windowShouldClose_(self, _w):
        self.cb()
        return False


def _cursor(name):
    c = {"row": AppKit.NSCursor.resizeUpDownCursor, "col": AppKit.NSCursor.resizeLeftRightCursor,
         "n": AppKit.NSCursor.resizeUpDownCursor, "s": AppKit.NSCursor.resizeUpDownCursor,
         "e": AppKit.NSCursor.resizeLeftRightCursor, "w": AppKit.NSCursor.resizeLeftRightCursor,
         "move": AppKit.NSCursor.openHandCursor, "close": AppKit.NSCursor.pointingHandCursor}.get(name)
    if c is None and name in ("ne", "nw", "se", "sw"):
        c = AppKit.NSCursor.crosshairCursor
    (c or AppKit.NSCursor.arrowCursor)().set()


# ===================================================================== grid

class GridEditor(ZoneEditorBase):
    def __init__(self, monitor, name, info, spacing, on_done):
        self.info = copy.deepcopy(info)
        self.spacing = spacing
        self.hover_zone = None
        self.pointer = None
        self.shift = False
        self.drag_splitter = None  # (axis, index, start_pos, start_info)
        self.select_start = None
        self.selection = []
        self.pressed_zone = None
        super().__init__(monitor, name, on_done)

    def hint_text(self):
        return ("Click inside a zone to split it; hold Shift to split in the other direction. "
                "Drag a divider to resize. Drag across zones to select them, then merge (or press M).")

    def rects(self):
        return layouts.grid_rects(self.info, self.work, self.spacing)

    def result(self):
        return self.info

    # ---- geometry helpers
    def _edges(self):
        rows = layouts._edges(0, self.work.h, self.info["rows-percentage"], self.spacing)
        cols = layouts._edges(0, self.work.w, self.info["columns-percentage"], self.spacing)
        return rows, cols

    def splitter_at(self, x, y):
        rows, cols = self._edges()
        for axis, index, segs in layouts.grid_splitters(self.info):
            if axis == "row":
                pos = (rows[index][1] + rows[index + 1][0]) / 2.0
                if abs(y - pos) <= SPLITTER_GRAB + self.spacing / 2.0:
                    for c in segs:
                        if cols[c][0] - self.spacing <= x <= cols[c][1] + self.spacing:
                            return axis, index
            else:
                pos = (cols[index][1] + cols[index + 1][0]) / 2.0
                if abs(x - pos) <= SPLITTER_GRAB + self.spacing / 2.0:
                    for r in segs:
                        if rows[r][0] - self.spacing <= y <= rows[r][1] + self.spacing:
                            return axis, index
        return None

    def zone_at(self, x, y):
        for i, r in enumerate(self.rects()):
            if r.contains(x, y):
                return i
        return None

    def split_line(self, zone, x, y):
        """(horizontal, position_in_TOTAL, line rect) for a split preview."""
        r = self.rects()[zone]
        horizontal = self.shift
        rows, cols = self._edges()
        if horizontal:
            usable = self.work.h - self.spacing * (len(rows) + 1)
            pct = self._abs_to_pct(y, rows, usable, self.info["rows-percentage"])
            return True, pct, (r.x, y, r.w, 0)
        usable = self.work.w - self.spacing * (len(cols) + 1)
        pct = self._abs_to_pct(x, cols, usable, self.info["columns-percentage"])
        return False, pct, (x, r.y, 0, r.h)

    def _abs_to_pct(self, pos, edges, usable, pcts):
        acc = 0
        for i, (a, b) in enumerate(edges):
            if pos <= b or i == len(edges) - 1:
                frac = (pos - a) / float(max(1, b - a))
                frac = min(max(frac, 0.0), 1.0)
                return acc + frac * pcts[i]
            acc += pcts[i]
        return layouts.TOTAL

    # ---- events
    def _press(self, e):
        x, y = e.x, e.y
        self.shift = e.shift
        sp = self.splitter_at(x, y)
        if sp:
            self.drag_splitter = (sp[0], sp[1], (x, y), copy.deepcopy(self.info))
            return
        self.pressed_zone = self.zone_at(x, y)
        self.select_start = (x, y)
        self.selection = []

    def _motion(self, e):
        x, y = e.x, e.y
        self.pointer = (x, y)
        self.shift = e.shift
        if self.drag_splitter:
            axis, index, (sx, sy), start = self.drag_splitter
            total_px = self.work.h if axis == "row" else self.work.w
            delta_px = (y - sy) if axis == "row" else (x - sx)
            self.info = layouts.move_splitter(start, axis, index, delta_px * layouts.TOTAL / float(total_px))
        elif self.select_start and self.pressed_zone is not None:
            z = self.zone_at(x, y)
            if z is not None and (z != self.pressed_zone or self.selection):
                rects = self.rects()
                self.selection = layouts.expand_selection(rects, {self.pressed_zone, z})
        self.hover_zone = self.zone_at(x, y)
        sp = self.drag_splitter or self.splitter_at(x, y)
        _cursor(sp[0] if sp else None)
        self.queue_draw()

    def _release(self, e):
        x, y = e.x, e.y
        if self.drag_splitter:
            self.drag_splitter = None
        elif self.selection and len(self.selection) > 1:
            self.select_start = self.pressed_zone = None
            self._show_merge(x, y)
        elif self.pressed_zone is not None and self.zone_at(x, y) == self.pressed_zone:
            horizontal, pct, _ = self.split_line(self.pressed_zone, x, y)
            new = layouts.split_zone(self.info, self.pressed_zone, pct, horizontal)
            if new:
                self.info = new
            self.selection = []
        self.select_start = None
        self.pressed_zone = None
        self.queue_draw()

    def _show_merge(self, x, y):
        self.queue_draw()
        self.area.displayIfNeeded()
        menu = AppKit.NSMenu.alloc().init()
        menu.addItemWithTitle_action_keyEquivalent_("Merge zones", None, "")
        chosen = menu.popUpMenuPositioningItem_atLocation_inView_(menu.itemAtIndex_(0), (x, y), self.area)
        if chosen:
            self._merge()
        else:
            self.selection = []
        self.queue_draw()

    def _merge(self):
        new = layouts.merge_zones(self.info, self.selection)
        if new:
            self.info = new
        self.selection = []
        self.queue_draw()

    def key_press(self, e):
        if e.key == "m" and len(self.selection) > 1:
            self._merge()
            return True
        return False

    def flags_changed(self, e):
        if e.shift != self.shift:
            self.shift = e.shift
            self.queue_draw()

    # ---- drawing
    def draw(self, cr, col):
        rects = self.rects()
        for i, r in enumerate(rects):
            self.draw_zone(cr, r, i + 1, col, selected=i in self.selection, hovered=i == self.hover_zone)
        if self.pointer and self.hover_zone is not None and not self.drag_splitter and not self.selection \
                and not self.splitter_at(*self.pointer):
            _h, _p, (x, y, w, h) = self.split_line(self.hover_zone, *self.pointer)
            cr.set_source_rgba(1, 1, 1, 0.9)
            cr.set_line_width(2)
            cr.set_dash([8, 6])
            cr.move_to(x, y)
            cr.line_to(x + w, y + h)
            cr.stroke()
            cr.set_dash([])
        # splitter handles
        rows, cols = self._edges()
        cr.set_source_rgba(*col, 0.9)
        for axis, index, segs in layouts.grid_splitters(self.info):
            if axis == "row":
                pos = (rows[index][1] + rows[index + 1][0]) / 2.0
                for c in segs:
                    mid = (cols[c][0] + cols[c][1]) / 2.0
                    rounded(cr, mid - 24, pos - 4, 48, 8, 4)
                    cr.fill()
            else:
                pos = (cols[index][1] + cols[index + 1][0]) / 2.0
                for r in segs:
                    mid = (rows[r][0] + rows[r][1]) / 2.0
                    rounded(cr, pos - 4, mid - 24, 8, 48, 4)
                    cr.fill()


# ===================================================================== canvas

class CanvasEditor(ZoneEditorBase):
    def __init__(self, monitor, name, info, on_done):
        super_work = Rect(0, 0, monitor.workarea.w, monitor.workarea.h)
        self.zones = layouts.canvas_rects(info, super_work) if info.get("zones") else []
        self.selected = 0 if self.zones else None
        self.hover = None
        self.action = None  # (kind, index, start_pointer, start_rect, edges)
        super().__init__(monitor, name, on_done)
        if not self.zones:
            self.add_zone()

    def hint_text(self):
        return ("Drag zones to move them, drag edges or corners to resize. Tab selects the next zone, "
                "arrow keys move it, ⌘+arrows resize it, Delete removes it.")

    def toolbar_extra(self, views):
        views.append(ui.button("+  Add zone", self.add_zone))

    def result(self):
        return layouts.canvas_from_rects(self.zones, self.work)

    def add_zone(self):
        n = len(self.zones)
        w, h = self.work.w // 3, self.work.h // 3
        off = (n % 8) * max(20, self.work.w // 60)
        self.zones.append(Rect(self.work.w // 8 + off, self.work.h // 8 + off, w, h))
        self.selected = len(self.zones) - 1
        self.queue_draw()
        self.window.makeKeyWindow()
        self.window.makeFirstResponder_(self.area)

    def close_rect(self, r):
        return Rect(r.right - 34, r.y + 8, 26, 26)

    def hit(self, x, y):
        """(index, kind) where kind is 'close', 'move' or an edge string like 'nw', 'e'."""
        order = list(range(len(self.zones)))
        if self.selected is not None:
            order.remove(self.selected)
            order.append(self.selected)
        for i in reversed(order):
            r = self.zones[i]
            if not r.inflate(4).contains(x, y):
                continue
            if self.close_rect(r).contains(x, y):
                return i, "close"
            edge = ""
            if y < r.y + CANVAS_EDGE:
                edge += "n"
            elif y > r.bottom - CANVAS_EDGE:
                edge += "s"
            if x < r.x + CANVAS_EDGE:
                edge += "w"
            elif x > r.right - CANVAS_EDGE:
                edge += "e"
            return i, edge or "move"
        return None, None

    def _snap_value(self, v, candidates):
        best = v
        dist = CANVAS_SNAP + 1
        for c in candidates:
            if abs(c - v) < dist:
                best, dist = c, abs(c - v)
        return best

    def _press(self, e):
        x, y = e.x, e.y
        i, kind = self.hit(x, y)
        if i is None:
            self.selected = None
        elif kind == "close":
            del self.zones[i]
            self.selected = None if not self.zones else min(i, len(self.zones) - 1)
        else:
            self.selected = i
            others = [z for j, z in enumerate(self.zones) if j != i]
            xs = [0, self.work.w] + [v for z in others for v in (z.x, z.right)]
            ys = [0, self.work.h] + [v for z in others for v in (z.y, z.bottom)]
            self.action = (kind, i, (x, y), self.zones[i], (xs, ys))
            if kind == "move":
                AppKit.NSCursor.closedHandCursor().set()
        self.queue_draw()

    def _motion(self, e):
        x, y = e.x, e.y
        if self.action:
            kind, i, (sx, sy), r0, (xs, ys) = self.action
            dx, dy = x - sx, y - sy
            W, H = self.work.w, self.work.h
            if kind == "move":
                nx = min(max(0, r0.x + dx), W - r0.w)
                ny = min(max(0, r0.y + dy), H - r0.h)
                sx_ = self._snap_value(nx, xs)
                if sx_ == nx:
                    sx_ = self._snap_value(nx + r0.w, xs) - r0.w
                sy_ = self._snap_value(ny, ys)
                if sy_ == ny:
                    sy_ = self._snap_value(ny + r0.h, ys) - r0.h
                self.zones[i] = Rect(sx_, sy_, r0.w, r0.h)
            else:
                left, top, right, bottom = r0.x, r0.y, r0.right, r0.bottom
                if "w" in kind:
                    left = self._snap_value(min(max(0, r0.x + dx), right - MIN_ZONE), xs)
                if "e" in kind:
                    right = self._snap_value(max(min(W, r0.right + dx), left + MIN_ZONE), xs)
                if "n" in kind:
                    top = self._snap_value(min(max(0, r0.y + dy), bottom - MIN_ZONE), ys)
                if "s" in kind:
                    bottom = self._snap_value(max(min(H, r0.bottom + dy), top + MIN_ZONE), ys)
                self.zones[i] = Rect(left, top, right - left, bottom - top)
        else:
            i, kind = self.hit(x, y)
            self.hover = i
            _cursor(kind)
        self.queue_draw()

    def _release(self, e):
        self.action = None

    def key_press(self, e):
        if not self.zones:
            return False
        step = 1 if e.shift else 10
        if e.key == "Tab":
            n = len(self.zones)
            self.selected = 0 if self.selected is None else (self.selected + (-1 if e.shift else 1)) % n
        elif e.key in ("Delete", "BackSpace") and self.selected is not None:
            del self.zones[self.selected]
            self.selected = None if not self.zones else min(self.selected, len(self.zones) - 1)
        elif e.key in ("Left", "Right", "Up", "Down") and self.selected is not None:
            r = self.zones[self.selected]
            dx = {"Left": -step, "Right": step}.get(e.key, 0)
            dy = {"Up": -step, "Down": step}.get(e.key, 0)
            if e.ctrl:
                w = min(max(MIN_ZONE, r.w + dx), self.work.w - r.x)
                h = min(max(MIN_ZONE, r.h + dy), self.work.h - r.y)
                self.zones[self.selected] = Rect(r.x, r.y, w, h)
            else:
                self.zones[self.selected] = Rect(min(max(0, r.x + dx), self.work.w - r.w),
                                                 min(max(0, r.y + dy), self.work.h - r.h), r.w, r.h)
        elif e.key in ("plus", "KP_Add", "equal") and e.ctrl:
            self.add_zone()
        else:
            return False
        self.queue_draw()
        return True

    def draw(self, cr, col):
        order = list(range(len(self.zones)))
        if self.selected is not None and self.selected < len(self.zones):
            order.remove(self.selected)
            order.append(self.selected)
        for i in order:
            r = self.zones[i]
            # opaque-ish base so overlapping zones are readable
            cr.set_source_rgba(0.12, 0.12, 0.14, 0.85)
            rounded(cr, r.x, r.y, r.w, r.h, 4)
            cr.fill()
            self.draw_zone(cr, r, i + 1, col, selected=i == self.selected, hovered=i == self.hover)
            c = self.close_rect(r)
            cr.set_source_rgba(1, 1, 1, 0.18 if i != self.hover else 0.35)
            rounded(cr, c.x, c.y, c.w, c.h, 13)
            cr.fill()
            cr.set_source_rgba(1, 1, 1, 0.9)
            cr.set_line_width(2)
            cr.move_to(c.x + 8, c.y + 8)
            cr.line_to(c.right - 8, c.bottom - 8)
            cr.move_to(c.right - 8, c.y + 8)
            cr.line_to(c.x + 8, c.bottom - 8)
            cr.stroke()
            if i == self.selected:
                cr.set_source_rgba(*col, 1)
                for hx, hy in ((r.x, r.y), (r.cx, r.y), (r.right, r.y), (r.x, r.cy), (r.right, r.cy),
                               (r.x, r.bottom), (r.cx, r.bottom), (r.right, r.bottom)):
                    cr.rectangle(hx - 5, hy - 5, 10, 10)
                    cr.fill()
