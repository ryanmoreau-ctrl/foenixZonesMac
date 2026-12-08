"""GLib-style timeout / idle helpers on top of the Cocoa run loop."""

import itertools

from Foundation import NSObject, NSRunLoop, NSRunLoopCommonModes, NSTimer
from PyObjCTools import AppHelper

_ids = itertools.count(1)
_timers = {}


class _Fire(NSObject):
    def initWithCallback_(self, cb):
        self = self.init()
        self.cb = cb
        return self

    def fire_(self, timer):
        self.cb()


def timeout_add(ms, func, *args):
    """Call ``func(*args)`` every ``ms`` milliseconds while it returns True. Returns a source id."""
    sid = next(_ids)

    def tick():
        try:
            again = func(*args)
        except Exception:  # pragma: no cover
            import traceback
            traceback.print_exc()
            again = False
        if not again:
            source_remove(sid)

    target = _Fire.alloc().initWithCallback_(tick)
    timer = NSTimer.timerWithTimeInterval_target_selector_userInfo_repeats_(
        max(ms, 1) / 1000.0, target, "fire:", None, True)
    NSRunLoop.mainRunLoop().addTimer_forMode_(timer, NSRunLoopCommonModes)
    _timers[sid] = (timer, target)
    return sid


def source_remove(sid):
    entry = _timers.pop(sid, None)
    if entry:
        entry[0].invalidate()


def idle_add(func, *args):
    """Run ``func(*args)`` once on the main thread, after the current event is handled."""
    AppHelper.callAfter(func, *args)
