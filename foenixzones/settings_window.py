"""foenixZones settings window."""

import subprocess
import sys

import AppKit
from PyObjCTools import AppHelper

from . import APP_NAME, __version__, config, keys, launcher, macos, ui
from .wm import is_trusted

PAGE_WIDTH = 640
TEXT_WIDTH = 400
PRIVACY_URL = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"


class ShortcutButton:
    """Button that captures a keyboard shortcut."""

    def __init__(self, accel, on_change):
        self.accel = accel or ""
        self.on_change = on_change
        self.monitor = None
        self.view = ui.button(keys.accel_label(self.accel), self._start)
        ui.no_autoresize(self.view)
        ui.activate(self.view.widthAnchor().constraintGreaterThanOrEqualToConstant_(120))

    def _start(self):
        if self.monitor is not None:
            return self._stop()
        self.view.setTitle_("Type shortcut… (⌫ clears)")
        mask = AppKit.NSEventMaskKeyDown | AppKit.NSEventMaskLeftMouseDown
        self.monitor = AppKit.NSEvent.addLocalMonitorForEventsMatchingMask_handler_(mask, self._event)

    def _stop(self):
        if self.monitor is not None:
            AppKit.NSEvent.removeMonitor_(self.monitor)
            self.monitor = None
        self.view.setTitle_(keys.accel_label(self.accel))

    def _event(self, e):
        if e.type() == AppKit.NSEventTypeLeftMouseDown:
            self._stop()
            return e
        code = e.keyCode()
        flags = e.modifierFlags()
        mods = 0
        for bit, m in ((AppKit.NSEventModifierFlagShift, keys.MOD_SHIFT),
                       (AppKit.NSEventModifierFlagControl, keys.MOD_CONTROL),
                       (AppKit.NSEventModifierFlagOption, keys.MOD_ALT),
                       (AppKit.NSEventModifierFlagCommand, keys.MOD_SUPER)):
            if flags & bit:
                mods |= m
        name = keys.KEYCODE_NAMES.get(code, "")
        if name == "Escape" and not mods:
            self._stop()
            return None
        if name in ("BackSpace", "Delete") and not mods:
            self.accel = ""
        elif name and name not in keys.MODIFIER_FLAGS:
            self.accel = keys.accel_name(code, mods)
        else:
            return None
        self._stop()
        self.on_change(self.accel)
        return None


class SettingsWindow:
    def __init__(self):
        self.s = config.load_settings()
        self.dependent = []  # controls disabled while foenixZones is off
        self.color_controls = []
        self.keep = []

        w = AppKit.NSWindow.alloc().initWithContentRect_styleMask_backing_defer_(
            ((0, 0), (PAGE_WIDTH + 80, 860)),
            AppKit.NSWindowStyleMaskTitled | AppKit.NSWindowStyleMaskClosable |
            AppKit.NSWindowStyleMaskMiniaturizable | AppKit.NSWindowStyleMaskResizable,
            AppKit.NSBackingStoreBuffered, False)
        w.setTitle_("%s Settings" % APP_NAME)
        w.setSubtitle_("Version %s" % __version__)
        w.setReleasedWhenClosed_(False)
        w.setContentMinSize_((PAGE_WIDTH + 40, 400))
        self.window = w

        self.page = ui.vstack([], spacing=8)
        self.page.setEdgeInsets_((28, 0, 28, 0))
        doc = ui.FlippedView.alloc().initWithFrame_(((0, 0), (100, 100)))
        ui.no_autoresize(self.page)
        doc.addSubview_(self.page)
        ui.activate(self.page.topAnchor().constraintEqualToAnchor_(doc.topAnchor()),
                    self.page.bottomAnchor().constraintEqualToAnchor_(doc.bottomAnchor()),
                    self.page.centerXAnchor().constraintEqualToAnchor_(doc.centerXAnchor()),
                    self.page.widthAnchor().constraintEqualToConstant_(PAGE_WIDTH))
        w.setContentView_(ui.scrolling(doc))
        self.build()
        self.update_sensitivity()
        w.center()

    # ------------------------------------------------------------------ page
    def build(self):
        self.page.addArrangedSubview_(ui.label(APP_NAME, size=26, bold=True))
        self.page.addArrangedSubview_(ui.label(
            "Create window layouts to help make multi-tasking easy. Drag a window while holding Shift "
            "(configurable) to snap it into a zone.", secondary=True, wrap_width=PAGE_WIDTH))

        g = self.group(None)
        self.switch_row(g, "enabled", "Enable %s" % APP_NAME, dependent=False)
        trusted = is_trusted()
        self.add_row(g, "Accessibility access", "Granted" if trusted else
                     "Required to move windows. Add the app that runs foenixZones (e.g. Terminal or "
                     "foenixZones.app) in Privacy & Security > Accessibility.",
                     ui.button("Open Privacy Settings", lambda: subprocess.Popen(["open", PRIVACY_URL])),
                     dependent=False)

        g = self.group("Editor")
        self.add_row(g, "Launch layout editor", "Set zone layouts for each monitor",
                     ui.button("Launch layout editor", lambda: launcher.launch_editor()))
        self.shortcut_row(g, "editor_hotkey", "Activation shortcut", "Customize the shortcut to open the editor")
        self.switch_row(g, "use_cursor_monitor_for_editor", "Open the editor on the display where the mouse is",
                        "Otherwise the display of the active window is used")

        g = self.group("Zones")
        self.switch_row(g, "shift_drag", "Hold a key to activate zones while dragging a window",
                        "When off, zones appear whenever a window is dragged")
        self.add_row(g, "Zone activation key", None, ui.popup(
            [("shift", "Shift ⇧"), ("ctrl", "Control ⌃ (span zones with Option)"), ("alt", "Option ⌥"),
             ("cmd", "Command ⌘")], self.s.get("activation_key", "shift"),
            lambda v: self.set("activation_key", v)))
        self.switch_row(g, "mouse_switch", "Use a non-primary mouse button to toggle zone activation")
        self.switch_row(g, "mouse_middle_click_spanning", "Use middle-click to toggle multiple zones spanning",
                        "Otherwise hold Control while dragging to span multiple zones")
        self.switch_row(g, "show_on_all_monitors", "Show zones on all displays while dragging a window")
        self.switch_row(g, "span_zones_across_monitors", "Allow zones to span across displays",
                        "All displays are treated as one surface; set the layout again after changing this")
        self.add_row(g, "When multiple zones overlap", None, ui.popup(
            list(enumerate(["Activate the smallest zone by area", "Activate the largest zone by area",
                            "Split the overlapped area into multiple activation targets",
                            "Activate the zone whose center is closest to the cursor"])),
            self.s.get("overlapping_zones_algorithm", 0), lambda v: self.set("overlapping_zones_algorithm", int(v))))

        g = self.group("Zone appearance")
        self.switch_row(g, "use_system_theme", "Use the system accent and appearance colors",
                        "Turn off to pick custom colors below")
        self.color_row(g, "zone_highlight_color", "Highlight color")
        self.color_row(g, "zone_color", "Inactive color")
        self.color_row(g, "zone_border_color", "Border color")
        self.color_row(g, "zone_number_color", "Number color")
        self.switch_row(g, "show_zone_number", "Show zone number")
        slider = AppKit.NSSlider.sliderWithValue_minValue_maxValue_target_action_(
            self.s.get("highlight_opacity", 50), 0, 100, None, None)
        value = ui.label("%d%%" % self.s.get("highlight_opacity", 50), secondary=True)
        ui.connect(slider, lambda sl: (value.setStringValue_("%d%%" % sl.integerValue()),
                                       self.set("highlight_opacity", int(sl.integerValue()))))
        ui.no_autoresize(slider)
        ui.activate(slider.widthAnchor().constraintEqualToConstant_(180))
        self.dependent.append(slider)
        self.add_row(g, "Opacity", None, ui.hstack([value, slider]))

        g = self.group("Window behavior")
        self.switch_row(g, "display_or_workarea_change_move_windows",
                        "Keep windows in their zones when the screen resolution or work area changes")
        self.switch_row(g, "zone_set_change_move_windows",
                        "During zone layout changes, windows assigned to a zone will match new size/positions")
        self.switch_row(g, "app_last_zone_move_windows", "Move newly created windows to their last known zone")
        self.switch_row(g, "open_window_on_active_monitor", "Move newly created windows to the current active display")
        self.switch_row(g, "restore_size", "Restore the original size of windows when unsnapping")
        self.switch_row(g, "allow_child_windows_snapping", "Allow child windows (dialogs, panels) snapping")
        self.switch_row(g, "disable_macos_edge_tiling",
                        "Turn off macOS window tiling while %s runs" % APP_NAME,
                        "Stops macOS tiling windows dragged to a screen edge (Desktop & Dock > Windows); "
                        "restored when %s quits" % APP_NAME)

        g = self.group("Keyboard snapping")
        self.switch_row(g, "override_snap_hotkeys", "Use ⌃⌥ + arrow keys to move windows between zones",
                        "⌃⌥⌘ + arrow keys extend a window across zones")
        r1 = ui.radio("Zone index (⌃⌥←→)", not self.s.get("move_windows_based_on_position"),
                      lambda on: on and self.set("move_windows_based_on_position", False))
        r2 = ui.radio("Relative position (⌃⌥ arrows)", bool(self.s.get("move_windows_based_on_position")),
                      lambda on: on and self.set("move_windows_based_on_position", True))
        self.dependent += [r1, r2]
        self.add_row(g, "Move windows based on", None, ui.vstack([r1, r2], spacing=4))
        self.switch_row(g, "move_windows_across_monitors", "Move windows between zones across all displays")

        g = self.group("Window switching")
        self.switch_row(g, "window_switching", "Switch between windows in the current zone")
        self.shortcut_row(g, "next_tab_hotkey", "Next window")
        self.shortcut_row(g, "prev_tab_hotkey", "Previous window")

        g = self.group("Layout switching")
        self.switch_row(g, "quick_layout_switch", "Enable quick layout switch",
                        "⌃⌥⌘ + number, or press the number while dragging (assign numbers in the editor)")
        self.switch_row(g, "flash_zones_on_quick_switch", "Flash zones when the active layout changes")

        g = self.group("Excluded apps")
        g.addArrangedSubview_(ui.label(
            "Excludes an application from snapping to zones. Add one application per line "
            "(bundle identifier, app name or part of the name, e.g. “com.apple.finder” or “firefox”).",
            secondary=True, wrap_width=PAGE_WIDTH - 40))
        sv = AppKit.NSTextView.scrollableTextView()
        tv = sv.documentView()
        tv.setString_(self.s.get("excluded_apps", ""))
        tv.setFont_(AppKit.NSFont.monospacedSystemFontOfSize_weight_(12, 0))
        tv.setRichText_(False)
        tv.setAutomaticQuoteSubstitutionEnabled_(False)
        tv.setAutomaticDashSubstitutionEnabled_(False)
        sv.setBorderType_(AppKit.NSBezelBorder)
        ui.no_autoresize(sv)
        ui.activate(sv.heightAnchor().constraintEqualToConstant_(110),
                    sv.widthAnchor().constraintEqualToConstant_(PAGE_WIDTH - 28))
        self._text_delegate = _TextDelegate.alloc().initWithCallback_(lambda text: self.set("excluded_apps", text))
        tv.setDelegate_(self._text_delegate)
        g.addArrangedSubview_(sv)
        pick = ui.button("Pick a running app…", lambda: self.pick_app(tv))
        g.addArrangedSubview_(pick)
        self.dependent += [tv, pick]

        g = self.group("General")
        self.switch_row(g, "show_tray_icon", "Show icon in the menu bar")
        self.add_row(g, "Start %s when you log in" % APP_NAME, None,
                     ui.switch(macos.autostart_enabled(), macos.set_autostart), dependent=False)

    # ------------------------------------------------------------------ building blocks
    def group(self, title):
        if title:
            t = ui.label(title, size=14, bold=True)
            self.page.addArrangedSubview_(t)
            self.page.setCustomSpacing_afterView_(6, t)
        rows = ui.vstack([], spacing=10)
        box = ui.card(rows)
        ui.no_autoresize(box)
        self.page.addArrangedSubview_(box)
        ui.activate(box.widthAnchor().constraintEqualToConstant_(PAGE_WIDTH))
        prev = self.page.arrangedSubviews()[-2] if len(self.page.arrangedSubviews()) > 1 else None
        if prev is not None and title:
            self.page.setCustomSpacing_afterView_(6, prev)
        self.page.setCustomSpacing_afterView_(18, box)
        return rows

    def add_row(self, group, title, subtitle, widget, dependent=True):
        texts = ui.vstack([ui.label(title, wrap_width=TEXT_WIDTH)], spacing=2)
        if subtitle:
            texts.addArrangedSubview_(ui.label(subtitle, size=11, secondary=True, wrap_width=TEXT_WIDTH))
        ui.no_autoresize(texts)
        ui.activate(texts.widthAnchor().constraintEqualToConstant_(TEXT_WIDTH))
        spacer = AppKit.NSView.alloc().init()
        spacer.setContentHuggingPriority_forOrientation_(1, 0)
        row = ui.hstack([texts, spacer, widget], spacing=12)
        ui.no_autoresize(row)
        if group.arrangedSubviews():
            sep = ui.separator()
            group.addArrangedSubview_(sep)
            ui.no_autoresize(sep)
            ui.activate(sep.widthAnchor().constraintEqualToConstant_(PAGE_WIDTH - 28))
        group.addArrangedSubview_(row)
        ui.activate(row.widthAnchor().constraintEqualToConstant_(PAGE_WIDTH - 28))
        if dependent and hasattr(widget, "setEnabled_"):
            self.dependent.append(widget)
        return row, texts

    def switch_row(self, group, key, title, subtitle=None, dependent=True):
        sw = ui.switch(bool(self.s.get(key)), lambda on: self.set(key, on))
        return self.add_row(group, title, subtitle, sw, dependent)

    def color_row(self, group, key, title):
        well = AppKit.NSColorWell.alloc().initWithFrame_(((0, 0), (44, 24)))
        r, g, b = _hex_rgb(self.s.get(key) or "#000000")
        well.setColor_(AppKit.NSColor.colorWithSRGBRed_green_blue_alpha_(r, g, b, 1.0))
        ui.connect(well, lambda w: self.set(key, _rgb_hex(w.color())))
        ui.no_autoresize(well)
        ui.activate(well.widthAnchor().constraintEqualToConstant_(44), well.heightAnchor().constraintEqualToConstant_(24))
        self.color_controls.append(well)
        self.add_row(group, title, None, well, dependent=False)

    def shortcut_row(self, group, key, title, subtitle=None):
        btn = ShortcutButton(self.s.get(key), lambda accel: self.set(key, accel))
        self.keep.append(btn)
        self.add_row(group, title, subtitle, btn.view)

    # ------------------------------------------------------------------ behaviour
    def set(self, key, value, force=False):
        if self.s.get(key) == value and not force:
            return
        self.s[key] = value
        config.save_settings(self.s)
        if key in ("enabled", "use_system_theme"):
            self.update_sensitivity()

    def update_sensitivity(self):
        enabled = bool(self.s.get("enabled", True))
        for w in self.dependent:
            if hasattr(w, "setEditable_"):
                w.setEditable_(enabled)
            else:
                w.setEnabled_(enabled)
        for w in self.color_controls:
            w.setEnabled_(enabled and not self.s.get("use_system_theme", True))

    def pick_app(self, textview):
        names = {}
        for app in AppKit.NSWorkspace.sharedWorkspace().runningApplications():
            if app.activationPolicy() != AppKit.NSApplicationActivationPolicyRegular:
                continue
            ident = str(app.bundleIdentifier() or app.localizedName() or "").lower()
            if ident:
                names.setdefault(ident, str(app.localizedName() or ident))
        if not names:
            return
        items = sorted(names.items(), key=lambda kv: kv[1].lower())
        pop = ui.popup([(ident, "%s  (%s)" % (name, ident)) for ident, name in items])
        pop.setFrame_(((0, 0), (380, 26)))
        if ui.alert("Pick an application", "The app will no longer snap to zones.", ("Exclude", "Cancel"),
                    accessory=pop) != 0:
            return
        app = ui.popup_value(pop)
        text = str(textview.string()).rstrip("\n")
        if app not in text.lower().splitlines():
            textview.setString_((text + "\n" if text else "") + app)
            self.set("excluded_apps", str(textview.string()))


class _TextDelegate(AppKit.NSObject):
    def initWithCallback_(self, cb):
        self = self.init()
        self.cb = cb
        return self

    def textDidChange_(self, note):
        self.cb(str(note.object().string()))


def _hex_rgb(h):
    from .draw import parse_color
    return parse_color(h, (0, 0, 0))


def _rgb_hex(color):
    c = color.colorUsingColorSpace_(AppKit.NSColorSpace.sRGBColorSpace())
    return "#%02X%02X%02X" % (int(round(c.redComponent() * 255)), int(round(c.greenComponent() * 255)),
                              int(round(c.blueComponent() * 255)))


def main(argv=None):
    app = ui.make_app()
    ui.quit_on_last_window(app)
    win = SettingsWindow()
    win.window.makeKeyAndOrderFront_(None)
    app.activateIgnoringOtherApps_(True)
    AppHelper.runEventLoop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
