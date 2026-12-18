//! macOS virtual key codes, X keysym-style key names and accelerator strings.
//!
//! Shortcuts are stored GTK-style (`<Control><Alt><Super>grave`) so settings files stay
//! compatible with the Linux build. `<Super>` is the Command key and `<Alt>` is Option.

use objc2_core_graphics::CGEventFlags;

pub const MOD_SHIFT: u8 = 1;
pub const MOD_CONTROL: u8 = 2;
pub const MOD_ALT: u8 = 4;
pub const MOD_SUPER: u8 = 8;

/// Virtual keycode -> keysym-style name (US layout positions).
pub fn keycode_name(code: u16) -> Option<&'static str> {
    Some(match code {
        0 => "a",
        1 => "s",
        2 => "d",
        3 => "f",
        4 => "h",
        5 => "g",
        6 => "z",
        7 => "x",
        8 => "c",
        9 => "v",
        11 => "b",
        12 => "q",
        13 => "w",
        14 => "e",
        15 => "r",
        16 => "y",
        17 => "t",
        18 => "1",
        19 => "2",
        20 => "3",
        21 => "4",
        22 => "6",
        23 => "5",
        24 => "equal",
        25 => "9",
        26 => "7",
        27 => "minus",
        28 => "8",
        29 => "0",
        30 => "bracketright",
        31 => "o",
        32 => "u",
        33 => "bracketleft",
        34 => "i",
        35 => "p",
        36 => "Return",
        37 => "l",
        38 => "j",
        39 => "apostrophe",
        40 => "k",
        41 => "semicolon",
        42 => "backslash",
        43 => "comma",
        44 => "slash",
        45 => "n",
        46 => "m",
        47 => "period",
        48 => "Tab",
        49 => "space",
        50 => "grave",
        51 => "BackSpace",
        53 => "Escape",
        54 => "Super_R",
        55 => "Super_L",
        56 => "Shift_L",
        57 => "Caps_Lock",
        58 => "Alt_L",
        59 => "Control_L",
        60 => "Shift_R",
        61 => "Alt_R",
        62 => "Control_R",
        65 => "KP_Decimal",
        67 => "KP_Multiply",
        69 => "KP_Add",
        75 => "KP_Divide",
        76 => "KP_Enter",
        78 => "KP_Subtract",
        81 => "KP_Equal",
        82 => "KP_0",
        83 => "KP_1",
        84 => "KP_2",
        85 => "KP_3",
        86 => "KP_4",
        87 => "KP_5",
        88 => "KP_6",
        89 => "KP_7",
        91 => "KP_8",
        92 => "KP_9",
        96 => "F5",
        97 => "F6",
        98 => "F7",
        99 => "F3",
        100 => "F8",
        101 => "F9",
        103 => "F11",
        105 => "F13",
        107 => "F14",
        109 => "F10",
        111 => "F12",
        113 => "F15",
        115 => "Home",
        116 => "Page_Up",
        117 => "Delete",
        118 => "F4",
        119 => "End",
        120 => "F2",
        121 => "Page_Down",
        122 => "F1",
        123 => "Left",
        124 => "Right",
        125 => "Down",
        126 => "Up",
        _ => return None,
    })
}

pub fn name_to_keycode(name: &str) -> Option<u16> {
    let lower = name.to_lowercase();
    match lower.as_str() {
        "a" => Some(0),
        "s" => Some(1),
        "d" => Some(2),
        "f" => Some(3),
        "h" => Some(4),
        "g" => Some(5),
        "z" => Some(6),
        "x" => Some(7),
        "c" => Some(8),
        "v" => Some(9),
        "b" => Some(11),
        "q" => Some(12),
        "w" => Some(13),
        "e" => Some(14),
        "r" => Some(15),
        "y" => Some(16),
        "t" => Some(17),
        "1" => Some(18),
        "2" => Some(19),
        "3" => Some(20),
        "4" => Some(21),
        "6" => Some(22),
        "5" => Some(23),
        "equal" | "plus" => Some(24),
        "9" => Some(25),
        "7" => Some(26),
        "minus" => Some(27),
        "8" => Some(28),
        "0" => Some(29),
        "bracketright" => Some(30),
        "o" => Some(31),
        "u" => Some(32),
        "bracketleft" => Some(33),
        "i" => Some(34),
        "p" => Some(35),
        "return" => Some(36),
        "l" => Some(37),
        "j" => Some(38),
        "apostrophe" => Some(39),
        "k" => Some(40),
        "semicolon" => Some(41),
        "backslash" => Some(42),
        "comma" => Some(43),
        "slash" => Some(44),
        "n" => Some(45),
        "m" => Some(46),
        "period" => Some(47),
        "tab" => Some(48),
        "space" => Some(49),
        "grave" | "above_tab" | "dead_grave" => Some(50),
        "backspace" => Some(51),
        "escape" => Some(53),
        "super_r" => Some(54),
        "super_l" => Some(55),
        "shift_l" => Some(56),
        "caps_lock" => Some(57),
        "alt_l" => Some(58),
        "control_l" => Some(59),
        "shift_r" => Some(60),
        "alt_r" => Some(61),
        "control_r" => Some(62),
        "kp_decimal" => Some(65),
        "kp_multiply" => Some(67),
        "kp_add" => Some(69),
        "kp_divide" => Some(75),
        "kp_enter" => Some(76),
        "kp_subtract" => Some(78),
        "kp_equal" => Some(81),
        "kp_0" => Some(82),
        "kp_1" => Some(83),
        "kp_2" => Some(84),
        "kp_3" => Some(85),
        "kp_4" => Some(86),
        "kp_5" => Some(87),
        "kp_6" => Some(88),
        "kp_7" => Some(89),
        "kp_8" => Some(91),
        "kp_9" => Some(92),
        "f5" => Some(96),
        "f6" => Some(97),
        "f7" => Some(98),
        "f3" => Some(99),
        "f8" => Some(100),
        "f9" => Some(101),
        "f11" => Some(103),
        "f13" => Some(105),
        "f14" => Some(107),
        "f10" => Some(109),
        "f12" => Some(111),
        "f15" => Some(113),
        "home" => Some(115),
        "page_up" | "prior" => Some(116),
        "delete" => Some(117),
        "f4" => Some(118),
        "end" => Some(119),
        "f2" => Some(120),
        "page_down" | "next" => Some(121),
        "f1" => Some(122),
        "left" => Some(123),
        "right" => Some(124),
        "down" => Some(125),
        "up" => Some(126),
        _ => None,
    }
}

pub fn modifier_flag(name: &str) -> Option<CGEventFlags> {
    match name {
        "Shift_L" | "Shift_R" => Some(CGEventFlags::MaskShift),
        "Control_L" | "Control_R" => Some(CGEventFlags::MaskControl),
        "Alt_L" | "Alt_R" => Some(CGEventFlags::MaskAlternate),
        "Super_L" | "Super_R" => Some(CGEventFlags::MaskCommand),
        _ => None,
    }
}

pub fn is_modifier_name(name: &str) -> bool {
    modifier_flag(name).is_some()
}

pub fn flags_to_mods(flags: CGEventFlags) -> u8 {
    let mut mods = 0u8;
    if flags.contains(CGEventFlags::MaskShift) {
        mods |= MOD_SHIFT;
    }
    if flags.contains(CGEventFlags::MaskControl) {
        mods |= MOD_CONTROL;
    }
    if flags.contains(CGEventFlags::MaskAlternate) {
        mods |= MOD_ALT;
    }
    if flags.contains(CGEventFlags::MaskCommand) {
        mods |= MOD_SUPER;
    }
    mods
}

fn mod_token(tok: &str) -> Option<u8> {
    match tok.to_lowercase().as_str() {
        "shift" => Some(MOD_SHIFT),
        "control" | "ctrl" | "primary" => Some(MOD_CONTROL),
        "alt" | "option" | "mod1" => Some(MOD_ALT),
        "super" | "meta" | "cmd" | "command" | "mod4" | "hyper" => Some(MOD_SUPER),
        _ => None,
    }
}

/// `<Control><Alt>Left` -> `Some((keycode, mods))` or `None`.
pub fn parse_accel(accel: &str) -> Option<(u16, u8)> {
    if accel.is_empty() {
        return None;
    }
    let mut mods = 0u8;
    let mut rest = String::new();
    let mut chars = accel.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut tok = String::new();
            let mut closed = false;
            for ch in chars.by_ref() {
                if ch == '>' {
                    closed = true;
                    break;
                }
                tok.push(ch);
            }
            if closed {
                mods |= mod_token(&tok)?;
            } else {
                rest.push('<');
                rest.push_str(&tok);
            }
        } else {
            rest.push(c);
        }
    }
    let code = name_to_keycode(rest.trim())?;
    Some((code, mods))
}

pub fn accel_name(keycode: u16, mods: u8) -> String {
    let Some(name) = keycode_name(keycode) else {
        return String::new();
    };
    let mut out = String::new();
    for (bit, tok) in [
        (MOD_SHIFT, "<Shift>"),
        (MOD_CONTROL, "<Control>"),
        (MOD_ALT, "<Alt>"),
        (MOD_SUPER, "<Super>"),
    ] {
        if (mods & bit) != 0 {
            out.push_str(tok);
        }
    }
    out.push_str(name);
    out
}

pub fn mods_label(mods: u8) -> String {
    let mut out = String::new();
    for (bit, sym) in [
        (MOD_CONTROL, "⌃"),
        (MOD_ALT, "⌥"),
        (MOD_SHIFT, "⇧"),
        (MOD_SUPER, "⌘"),
    ] {
        if (mods & bit) != 0 {
            out.push_str(sym);
        }
    }
    out
}

fn key_display_label(name: &str) -> String {
    match name {
        "grave" => "`".to_string(),
        "minus" => "-".to_string(),
        "equal" => "=".to_string(),
        "bracketleft" => "[".to_string(),
        "bracketright" => "]".to_string(),
        "backslash" => "\\".to_string(),
        "semicolon" => ";".to_string(),
        "apostrophe" => "'".to_string(),
        "comma" => ",".to_string(),
        "period" => ".".to_string(),
        "slash" => "/".to_string(),
        "Left" => "←".to_string(),
        "Right" => "→".to_string(),
        "Up" => "↑".to_string(),
        "Down" => "↓".to_string(),
        "Page_Up" => "Page Up".to_string(),
        "Page_Down" => "Page Down".to_string(),
        "Return" => "↩".to_string(),
        "BackSpace" => "⌫".to_string(),
        "Delete" => "⌦".to_string(),
        "Escape" => "⎋".to_string(),
        "Tab" => "⇥".to_string(),
        "space" => "Space".to_string(),
        other if other.len() == 1 => other.to_uppercase(),
        other => other.replace('_', " "),
    }
}

pub fn accel_label(accel: &str) -> String {
    let Some((code, mods)) = parse_accel(accel) else {
        return "Disabled".to_string();
    };
    let Some(name) = keycode_name(code) else {
        return "Disabled".to_string();
    };
    format!("{}{}", mods_label(mods), key_display_label(name))
}
