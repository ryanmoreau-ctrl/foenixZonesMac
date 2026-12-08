"""macOS virtual key codes, X keysym-style key names and accelerator strings.

Shortcuts are stored GTK-style (``<Control><Alt><Super>grave``) so settings files stay
compatible with the Linux build. ``<Super>`` is the Command key and ``<Alt>`` is Option.
"""

import re

import Quartz

# virtual keycode -> keysym-style name (US layout positions)
KEYCODE_NAMES = {
    0: "a", 1: "s", 2: "d", 3: "f", 4: "h", 5: "g", 6: "z", 7: "x", 8: "c", 9: "v", 11: "b", 12: "q",
    13: "w", 14: "e", 15: "r", 16: "y", 17: "t", 18: "1", 19: "2", 20: "3", 21: "4", 22: "6", 23: "5",
    24: "equal", 25: "9", 26: "7", 27: "minus", 28: "8", 29: "0", 30: "bracketright", 31: "o", 32: "u",
    33: "bracketleft", 34: "i", 35: "p", 36: "Return", 37: "l", 38: "j", 39: "apostrophe", 40: "k",
    41: "semicolon", 42: "backslash", 43: "comma", 44: "slash", 45: "n", 46: "m", 47: "period", 48: "Tab",
    49: "space", 50: "grave", 51: "BackSpace", 53: "Escape", 54: "Super_R", 55: "Super_L", 56: "Shift_L",
    57: "Caps_Lock", 58: "Alt_L", 59: "Control_L", 60: "Shift_R", 61: "Alt_R", 62: "Control_R",
    65: "KP_Decimal", 67: "KP_Multiply", 69: "KP_Add", 75: "KP_Divide", 76: "KP_Enter", 78: "KP_Subtract",
    81: "KP_Equal", 82: "KP_0", 83: "KP_1", 84: "KP_2", 85: "KP_3", 86: "KP_4", 87: "KP_5", 88: "KP_6",
    89: "KP_7", 91: "KP_8", 92: "KP_9", 96: "F5", 97: "F6", 98: "F7", 99: "F3", 100: "F8", 101: "F9",
    103: "F11", 105: "F13", 107: "F14", 109: "F10", 111: "F12", 113: "F15", 115: "Home", 116: "Page_Up",
    117: "Delete", 118: "F4", 119: "End", 120: "F2", 121: "Page_Down", 122: "F1", 123: "Left",
    124: "Right", 125: "Down", 126: "Up",
}
NAME_KEYCODES = {v.lower(): k for k, v in KEYCODE_NAMES.items()}
NAME_KEYCODES.update({"above_tab": 50, "prior": 116, "next": 121, "plus": 24, "dead_grave": 50})

MODIFIER_FLAGS = {
    "Shift_L": Quartz.kCGEventFlagMaskShift, "Shift_R": Quartz.kCGEventFlagMaskShift,
    "Control_L": Quartz.kCGEventFlagMaskControl, "Control_R": Quartz.kCGEventFlagMaskControl,
    "Alt_L": Quartz.kCGEventFlagMaskAlternate, "Alt_R": Quartz.kCGEventFlagMaskAlternate,
    "Super_L": Quartz.kCGEventFlagMaskCommand, "Super_R": Quartz.kCGEventFlagMaskCommand,
}

MOD_SHIFT, MOD_CONTROL, MOD_ALT, MOD_SUPER = 1, 2, 4, 8
_MOD_TOKENS = {"shift": MOD_SHIFT, "control": MOD_CONTROL, "ctrl": MOD_CONTROL, "primary": MOD_CONTROL,
               "alt": MOD_ALT, "option": MOD_ALT, "mod1": MOD_ALT, "super": MOD_SUPER, "meta": MOD_SUPER,
               "cmd": MOD_SUPER, "command": MOD_SUPER, "mod4": MOD_SUPER, "hyper": MOD_SUPER}

LABELS = {"grave": "`", "minus": "-", "equal": "=", "bracketleft": "[", "bracketright": "]",
          "backslash": "\\", "semicolon": ";", "apostrophe": "'", "comma": ",", "period": ".", "slash": "/",
          "Left": "←", "Right": "→", "Up": "↑", "Down": "↓", "Page_Up": "Page Up", "Page_Down": "Page Down",
          "Return": "↩", "BackSpace": "⌫", "Delete": "⌦", "Escape": "⎋", "Tab": "⇥", "space": "Space"}


def flags_to_mods(flags):
    mods = 0
    if flags & Quartz.kCGEventFlagMaskShift:
        mods |= MOD_SHIFT
    if flags & Quartz.kCGEventFlagMaskControl:
        mods |= MOD_CONTROL
    if flags & Quartz.kCGEventFlagMaskAlternate:
        mods |= MOD_ALT
    if flags & Quartz.kCGEventFlagMaskCommand:
        mods |= MOD_SUPER
    return mods


def parse_accel(accel):
    """``<Control><Alt>Left`` -> (keycode, mods) or None."""
    if not accel:
        return None
    mods = 0
    for tok in re.findall(r"<([^>]+)>", accel):
        m = _MOD_TOKENS.get(tok.lower())
        if m is None:
            return None
        mods |= m
    key = re.sub(r"<[^>]+>", "", accel).strip()
    code = NAME_KEYCODES.get(key.lower())
    if code is None:
        return None
    return code, mods


def accel_name(keycode, mods):
    name = KEYCODE_NAMES.get(keycode)
    if not name:
        return ""
    out = ""
    for bit, tok in ((MOD_SHIFT, "<Shift>"), (MOD_CONTROL, "<Control>"), (MOD_ALT, "<Alt>"), (MOD_SUPER, "<Super>")):
        if mods & bit:
            out += tok
    return out + name


def mods_label(mods):
    return "".join(sym for bit, sym in ((MOD_CONTROL, "⌃"), (MOD_ALT, "⌥"), (MOD_SHIFT, "⇧"), (MOD_SUPER, "⌘"))
                   if mods & bit)


def accel_label(accel):
    parsed = parse_accel(accel)
    if not parsed:
        return "Disabled"
    code, mods = parsed
    name = KEYCODE_NAMES[code]
    key = LABELS.get(name, name.upper() if len(name) == 1 else name.replace("_", " "))
    return mods_label(mods) + key
