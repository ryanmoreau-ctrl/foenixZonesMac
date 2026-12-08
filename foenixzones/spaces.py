"""Mission Control Spaces (the macOS virtual desktops).

There is no public API for this; the private CoreGraphics/SkyLight calls below are the
ones window managers such as yabai and Amethyst use. Every failure falls back to 0.
"""

import ctypes
import ctypes.util

import objc

_cg = None


def _lib():
    global _cg
    if _cg is None:
        try:
            _cg = ctypes.cdll.LoadLibrary(ctypes.util.find_library("CoreGraphics") or
                                          "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
            _cg.CGSMainConnectionID.restype = ctypes.c_int
            _cg.CGSGetActiveSpace.restype = ctypes.c_uint64
            _cg.CGSGetActiveSpace.argtypes = [ctypes.c_int]
            _cg.CGSCopyManagedDisplaySpaces.restype = ctypes.c_void_p
            _cg.CGSCopyManagedDisplaySpaces.argtypes = [ctypes.c_int]
            _cg.CFRelease.argtypes = [ctypes.c_void_p]
        except (OSError, AttributeError):
            _cg = False
    return _cg


def active_space_id():
    lib = _lib()
    if not lib:
        return 0
    try:
        return int(lib.CGSGetActiveSpace(lib.CGSMainConnectionID()))
    except Exception:
        return 0


def current_desktop():
    """Index of the active Space in Mission Control order (0-based), like a workspace number."""
    lib = _lib()
    if not lib:
        return 0
    try:
        cid = lib.CGSMainConnectionID()
        active = int(lib.CGSGetActiveSpace(cid))
        ptr = lib.CGSCopyManagedDisplaySpaces(cid)
        if not ptr:
            return 0
        displays = objc.objc_object(c_void_p=ptr)  # retains; drop the copy's own reference
        lib.CFRelease(ptr)
        for disp in displays:
            ids = [int(s.get("ManagedSpaceID") or s.get("id64") or 0) for s in disp.get("Spaces", [])]
            if active in ids:
                return ids.index(active)
    except Exception:
        pass
    return 0
