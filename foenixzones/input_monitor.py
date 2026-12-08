"""Global pointer/keyboard monitoring and hotkeys through a Quartz event tap.

The tap observes every event; it only swallows key presses that match a registered
hotkey. Callbacks are deferred to the main loop so the tap itself stays fast (macOS
disables slow taps).
"""

import threading

import Quartz

from . import keys
from .mainloop import idle_add

MOUSE_DOWN = {Quartz.kCGEventLeftMouseDown: 1, Quartz.kCGEventRightMouseDown: 3}
MOUSE_UP = {Quartz.kCGEventLeftMouseUp: 1, Quartz.kCGEventRightMouseUp: 3}
DRAGGED = (Quartz.kCGEventLeftMouseDragged, Quartz.kCGEventRightMouseDragged, Quartz.kCGEventOtherMouseDragged)
RELEVANT_FLAGS = (Quartz.kCGEventFlagMaskShift | Quartz.kCGEventFlagMaskControl |
                  Quartz.kCGEventFlagMaskAlternate | Quartz.kCGEventFlagMaskCommand)


def _mask(*types):
    m = 0
    for t in types:
        m |= Quartz.CGEventMaskBit(t)
    return m


class InputMonitor:
    """Callbacks (always on the main loop):

    on_button(button, pressed, x, y)   -- 1 left, 2 middle, 3 right
    on_motion(x, y)                    -- only delivered while a mouse button is held
    on_key(keysym_name, pressed)
    """

    def __init__(self, on_button, on_motion, on_key):
        self.on_button = on_button
        self.on_motion = on_motion
        self.on_key = on_key
        self.hotkeys = {}  # (keycode, mods) -> callback
        self._tap = None
        self._source = None
        self._motion_pending = False
        self._motion_pos = (0, 0)
        self._lock = threading.Lock()
        self._down_keys = set()

    # ------------------------------------------------------------ hotkeys
    def clear_hotkeys(self):
        self.hotkeys.clear()

    def add_hotkey(self, accel, callback):
        parsed = keys.parse_accel(accel)
        if not parsed:
            return False
        self.hotkeys[parsed] = callback
        return True

    # ------------------------------------------------------------ tap
    def start(self):
        mask = _mask(Quartz.kCGEventLeftMouseDown, Quartz.kCGEventLeftMouseUp, Quartz.kCGEventRightMouseDown,
                     Quartz.kCGEventRightMouseUp, Quartz.kCGEventOtherMouseDown, Quartz.kCGEventOtherMouseUp,
                     Quartz.kCGEventLeftMouseDragged, Quartz.kCGEventRightMouseDragged,
                     Quartz.kCGEventOtherMouseDragged, Quartz.kCGEventKeyDown, Quartz.kCGEventKeyUp,
                     Quartz.kCGEventFlagsChanged)
        self._tap = Quartz.CGEventTapCreate(Quartz.kCGSessionEventTap, Quartz.kCGHeadInsertEventTap,
                                            Quartz.kCGEventTapOptionDefault, mask, self._callback, None)
        if self._tap is None:
            return False
        self._source = Quartz.CFMachPortCreateRunLoopSource(None, self._tap, 0)
        Quartz.CFRunLoopAddSource(Quartz.CFRunLoopGetMain(), self._source, Quartz.kCFRunLoopCommonModes)
        Quartz.CGEventTapEnable(self._tap, True)
        return True

    def stop(self):
        if self._tap is not None:
            Quartz.CGEventTapEnable(self._tap, False)
            Quartz.CFRunLoopRemoveSource(Quartz.CFRunLoopGetMain(), self._source, Quartz.kCFRunLoopCommonModes)
            self._tap = self._source = None

    def _callback(self, _proxy, etype, event, _refcon):
        try:
            return self._handle(etype, event)
        except Exception:  # pragma: no cover - never let an exception kill the tap
            import traceback
            traceback.print_exc()
            return event

    def _handle(self, etype, event):
        if etype in (Quartz.kCGEventTapDisabledByTimeout, Quartz.kCGEventTapDisabledByUserInput):
            if self._tap is not None:
                Quartz.CGEventTapEnable(self._tap, True)
            return event
        if etype in DRAGGED:
            loc = Quartz.CGEventGetLocation(event)
            with self._lock:
                self._motion_pos = (loc.x, loc.y)
                if not self._motion_pending:
                    self._motion_pending = True
                    idle_add(self._deliver_motion)
            return event
        if etype in MOUSE_DOWN or etype in MOUSE_UP or etype in (Quartz.kCGEventOtherMouseDown,
                                                                 Quartz.kCGEventOtherMouseUp):
            loc = Quartz.CGEventGetLocation(event)
            pressed = etype in MOUSE_DOWN or etype == Quartz.kCGEventOtherMouseDown
            b = MOUSE_DOWN.get(etype) or MOUSE_UP.get(etype)
            if b is None:
                n = Quartz.CGEventGetIntegerValueField(event, Quartz.kCGMouseEventButtonNumber)
                if n != 2:
                    return event  # back/forward buttons
                b = 2
            idle_add(self.on_button, b, pressed, loc.x, loc.y)
            return event
        code = Quartz.CGEventGetIntegerValueField(event, Quartz.kCGKeyboardEventKeycode)
        name = keys.KEYCODE_NAMES.get(code, "")
        if etype == Quartz.kCGEventFlagsChanged:
            flag = keys.MODIFIER_FLAGS.get(name)
            if flag is None:
                return event
            # The flags only say whether *a* key of this kind is down; track keys individually.
            pressed = name not in self._down_keys
            if not (Quartz.CGEventGetFlags(event) & flag):
                pressed = False
            if pressed:
                self._down_keys.add(name)
            else:
                self._down_keys.discard(name)
            idle_add(self.on_key, name, pressed)
            return event
        pressed = etype == Quartz.kCGEventKeyDown
        if pressed and not Quartz.CGEventGetIntegerValueField(event, Quartz.kCGKeyboardEventAutorepeat):
            mods = keys.flags_to_mods(Quartz.CGEventGetFlags(event) & RELEVANT_FLAGS)
            cb = self.hotkeys.get((code, mods))
            if cb is not None:
                idle_add(_safe, cb)
                return None  # swallow
        elif pressed and (code, keys.flags_to_mods(Quartz.CGEventGetFlags(event) & RELEVANT_FLAGS)) in self.hotkeys:
            return None
        if name:
            idle_add(self.on_key, name, pressed)
        return event

    def _deliver_motion(self):
        with self._lock:
            self._motion_pending = False
            x, y = self._motion_pos
        self.on_motion(x, y)


def _safe(cb):
    try:
        cb()
    except Exception as e:  # pragma: no cover
        import traceback
        traceback.print_exc()
        print("foenixzones: hotkey handler failed:", e)
