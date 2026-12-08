"""The foenixZones background service.

Watches window drags, shows zones, snaps windows, handles keyboard shortcuts,
remembers application zones and reacts to layout / monitor changes.
"""

import fcntl
import os
import signal
import sys

import AppKit
import objc
import Quartz
from PyObjCTools import AppHelper, MachSignals

from . import APP_NAME, __version__, config, launcher, layouts, macos, mainloop
from .input_monitor import InputMonitor
from .layouts import Rect
from .monitors import list_monitors, monitor_at, monitor_for_rect, pointer_position, spanning_monitor
from .overlay import ZoneOverlay
from .wm import WindowManager, is_trusted

DIGITS = [str(i) for i in range(10)]
KP_DIGITS = {"KP_%d" % i: str(i) for i in range(10)}
MODIFIER_KEYS = {
    "shift": {"Shift_L", "Shift_R"},
    "ctrl": {"Control_L", "Control_R"},
    "alt": {"Alt_L", "Alt_R"},
    "cmd": {"Super_L", "Super_R"},
}
ALL_MODIFIER_NAMES = set().union(*MODIFIER_KEYS.values())
MOVE_MODS = "<Control><Alt>"
EXTEND_MODS = "<Control><Alt><Super>"
LAYOUT_MODS = "<Control><Alt><Super>"


def log(*a):
    if os.environ.get("FOENIXZONES_DEBUG"):
        print("foenixzones:", *a, file=sys.stderr)


class Daemon:
    def __init__(self):
        self.started = False

    # ================================================================== lifecycle
    def startup(self):
        self.settings = config.load_settings()
        self.store = config.Store()
        self.history = config.History()
        self.wm = WindowManager()
        self.edge = macos.EdgeTiling()
        self.overlays = {}
        self.monitors = []
        self.drag = None
        self.keys = set()
        self.buttons = set()
        self.last_pointer = (0, 0)
        self.extend_state = {}
        self._mon_refresh_id = None
        self._applied_snapshot = self._snapshot_applied()
        self._settings_snapshot = dict(self.settings)
        self._cfg_mtimes = self._config_mtimes()
        self._known_windows = None
        self.status_item = None

        self.refresh_monitors(move_windows=False)
        self.apply_edge_tiling()

        self.input = InputMonitor(self.on_button, self.on_motion, self.on_key)
        if not self.input.start():
            print("%s: could not create the event tap; grant Accessibility (and Input Monitoring) access "
                  "in System Settings > Privacy & Security, then start it again." % APP_NAME, file=sys.stderr)
            AppKit.NSApp().terminate_(None)
            return
        self.register_hotkeys()

        nc = AppKit.NSNotificationCenter.defaultCenter()
        self._observer = _Observer.alloc().initWithCallback_(self._schedule_monitor_refresh)
        nc.addObserver_selector_name_object_(self._observer, "fire:",
                                             AppKit.NSApplicationDidChangeScreenParametersNotification, None)

        mainloop.timeout_add(500, self._poll_config)
        mainloop.timeout_add(700, self._poll_new_windows)
        mainloop.timeout_add(15000, lambda: (self.wm.forget_dead(), True)[1])

        if self.settings.get("show_tray_icon", True):
            self.create_tray()
        self.started = True
        log("started", __version__)

    def shutdown(self):
        if self.started:
            self.started = False
            self.input.stop()
            self.edge.restore()
            for o in self.overlays.values():
                o.destroy()

    def quit(self):
        AppKit.NSApp().terminate_(None)

    # ================================================================== menu bar
    def create_tray(self):
        item = AppKit.NSStatusBar.systemStatusBar().statusItemWithLength_(AppKit.NSVariableStatusItemLength)
        item.button().setImage_(_status_image())
        item.button().setToolTip_(APP_NAME)
        menu = AppKit.NSMenu.alloc().init()
        menu.setAutoenablesItems_(False)
        self._menu_target = _MenuTarget.alloc().initWithDaemon_(self)

        def add(title, sel, key=""):
            mi = menu.addItemWithTitle_action_keyEquivalent_(title, sel, key)
            mi.setTarget_(self._menu_target)
            return mi

        add("Launch layout editor", "editor:")
        add("Settings…", "settings:", ",")
        self.tray_toggle = add("Enabled", "toggle:")
        self.tray_toggle.setState_(AppKit.NSControlStateValueOn if self.settings["enabled"] else
                                   AppKit.NSControlStateValueOff)
        menu.addItem_(AppKit.NSMenuItem.separatorItem())
        add("Quit %s" % APP_NAME, "quit:", "q")
        item.setMenu_(menu)
        self.status_item = item

    def remove_tray(self):
        if self.status_item is not None:
            AppKit.NSStatusBar.systemStatusBar().removeStatusItem_(self.status_item)
            self.status_item = None
            self.tray_toggle = None

    def set_enabled(self, enabled):
        self.settings["enabled"] = bool(enabled)
        config.save_settings(self.settings)
        self._settings_snapshot = dict(self.settings)
        self._cfg_mtimes = self._config_mtimes()
        self.apply_enabled()

    def apply_enabled(self):
        if not self.settings["enabled"]:
            self.cancel_drag()
        self.register_hotkeys()
        self.apply_edge_tiling()
        if getattr(self, "tray_toggle", None) is not None:
            self.tray_toggle.setState_(AppKit.NSControlStateValueOn if self.settings["enabled"] else
                                       AppKit.NSControlStateValueOff)

    def apply_edge_tiling(self):
        if self.settings["enabled"] and self.settings.get("disable_macos_edge_tiling", True):
            self.edge.disable()
        else:
            self.edge.restore()

    # ================================================================== monitors / layouts
    def _schedule_monitor_refresh(self):
        if self._mon_refresh_id:
            mainloop.source_remove(self._mon_refresh_id)
        self._mon_refresh_id = mainloop.timeout_add(500, self._do_monitor_refresh)

    def _do_monitor_refresh(self):
        self._mon_refresh_id = None
        self.refresh_monitors(move_windows=self.settings.get("display_or_workarea_change_move_windows", True))
        return False

    def refresh_monitors(self, move_windows):
        self.monitors = list_monitors()
        for o in self.overlays.values():
            o.destroy()
        self.overlays = {}
        for m in self.zone_monitors():
            self.overlays[m.id] = ZoneOverlay(m, self.settings)
        if move_windows:
            self.resnap_windows()

    def zone_monitors(self):
        if self.settings.get("span_zones_across_monitors") and len(self.monitors) > 1:
            return [spanning_monitor(self.monitors)]
        return self.monitors

    def zone_monitor_by_id(self, mid):
        for m in self.zone_monitors():
            if m.id == mid:
                return m
        return None

    def applied_layout(self, monitor, desktop):
        a = self.store.applied_for(monitor.id, desktop)
        if a is None or self.store.resolve(a) is None:
            a = self.store.default_applied(monitor.vertical)
        return a

    def zones_for(self, monitor, desktop):
        applied = self.applied_layout(monitor, desktop)
        resolved = self.store.resolve(applied)
        return applied, resolved, layouts.zone_rects(resolved, monitor.workarea)

    def _snapshot_applied(self):
        return {(a.get("device", {}).get("monitor"), a.get("device", {}).get("virtual-desktop")):
                config.layout_id(a.get("applied-layout")) + repr(sorted((a.get("applied-layout") or {}).items(),
                                                                         key=lambda kv: kv[0]))
                for a in self.store.applied}

    # ================================================================== config reload
    def _config_mtimes(self):
        out = {}
        d = config.config_dir()
        try:
            names = os.listdir(d)
        except OSError:
            return out
        for name in names:
            if name.startswith(".") or name in (config.STATE_FILE, config.APP_ZONE_HISTORY_FILE):
                continue
            try:
                out[name] = os.stat(os.path.join(d, name)).st_mtime_ns
            except OSError:
                pass
        return out

    def _poll_config(self):
        m = self._config_mtimes()
        if m != self._cfg_mtimes:
            log("config files changed:", sorted(k for k in set(m) | set(self._cfg_mtimes)
                                                if m.get(k) != self._cfg_mtimes.get(k)))
            self._cfg_mtimes = m
            self.reload_config()
        return True

    def reload_config(self):
        new_settings = config.load_settings()
        changed = {k for k in new_settings if new_settings[k] != self._settings_snapshot.get(k)}
        self.settings.clear()
        self.settings.update(new_settings)
        self._settings_snapshot = dict(new_settings)
        old_custom = repr(self.store.custom_layouts)
        self.store.reload()
        if changed:
            log("settings changed:", changed)
            if "span_zones_across_monitors" in changed:
                self.refresh_monitors(move_windows=False)
            if "enabled" in changed or "disable_macos_edge_tiling" in changed:
                self.apply_enabled()
            else:
                self.register_hotkeys()
            if "show_tray_icon" in changed:
                if new_settings.get("show_tray_icon") and self.status_item is None:
                    self.create_tray()
                elif not new_settings.get("show_tray_icon"):
                    self.remove_tray()
            for o in self.overlays.values():
                o.queue_draw()
        snapshot = self._snapshot_applied()
        changed_devices = {k for k in set(snapshot) | set(self._applied_snapshot)
                           if snapshot.get(k) != self._applied_snapshot.get(k)}
        self._applied_snapshot = snapshot
        custom_changed = old_custom != repr(self.store.custom_layouts)
        if changed_devices or custom_changed:
            self.on_layouts_changed(changed_devices, custom_changed)

    def on_layouts_changed(self, devices, custom_changed):
        desktop = self.wm.current_desktop()
        for m in self.zone_monitors():
            if (m.id, desktop) in devices and self.settings.get("flash_zones_on_quick_switch", True):
                self.flash(m, desktop)
        if self.settings.get("zone_set_change_move_windows"):
            self.resnap_windows(devices=devices if not custom_changed else None, remap_layout=True)

    # ================================================================== window snapping
    def snap(self, win, monitor, desktop, zones, remember=True):
        applied, resolved, rects = self.zones_for(monitor, desktop)
        zones = sorted({z for z in zones if 0 <= z < len(rects)})
        if not zones:
            return False
        target = layouts.union_all(rects[z] for z in zones)
        if self.settings.get("restore_size") and self.wm.get_restore_size(win) is None \
                and self.wm.get_zone_info(win) is None:
            fr = self.wm.frame_rect(win)
            self.wm.set_restore_size(win, (fr.w, fr.h))
        self.wm.move_resize(win, target)
        self.wm.set_zone_info(win, monitor.id, desktop, config.layout_id(applied), zones)
        if remember:
            self.history.set(self.wm.app_id(win), monitor.id, desktop, config.layout_id(applied), zones)
        log("snapped", win.get_name(), monitor.id, zones, target)
        return True

    def unsnap(self, win, pointer=None):
        info = self.wm.get_zone_info(win)
        if info is None:
            return
        self.wm.set_zone_info(win, None, 0, "", None)
        self.history.remove(self.wm.app_id(win), info["monitor"], info["desktop"])
        size = self.wm.get_restore_size(win)
        self.wm.set_restore_size(win, None)
        if size and self.settings.get("restore_size"):
            fr = self.wm.frame_rect(win)
            w, h = size
            if pointer:
                px, py = pointer
                relx = (px - fr.x) / float(max(1, fr.w))
                x = int(px - w * min(max(relx, 0), 1))
                y = fr.y
            else:
                x, y = int(fr.cx - w / 2), int(fr.cy - h / 2)
            self.wm.move_resize(win, Rect(x, y, w, h))

    def resnap_windows(self, devices=None, remap_layout=False):
        """Re-apply zone geometry for windows that are snapped (layout/monitor changes)."""
        for win in self.wm.snapped_windows():
            info = self.wm.get_zone_info(win)
            if not info:
                continue
            if not win.is_alive():
                self.wm.set_zone_info(win, None, 0, "", None)
                continue
            if devices is not None and (info["monitor"], info["desktop"]) not in devices:
                continue
            mon = self.zone_monitor_by_id(info["monitor"])
            if mon is None:
                continue
            applied, _res, rects = self.zones_for(mon, info["desktop"])
            if not rects:
                continue
            if config.layout_id(applied) != info["layout"] and not remap_layout:
                continue
            zones = [z for z in info["zones"] if z < len(rects)] or [len(rects) - 1]
            self.snap(win, mon, info["desktop"], zones, remember=False)

    # ================================================================== dragging
    def activation_key(self):
        key = self.settings.get("activation_key", "shift")
        return key if key in MODIFIER_KEYS else "shift"

    def spanning_key(self):
        return "alt" if self.activation_key() == "ctrl" else "ctrl"

    def zones_active(self):
        held = bool(self.keys & MODIFIER_KEYS[self.activation_key()])
        active = held if self.settings.get("shift_drag", True) else True
        if self.drag and self.drag.get("toggled"):
            active = not active
        return active

    def multi_zone(self):
        held = bool(self.keys & MODIFIER_KEYS[self.spanning_key()])
        return held or bool(self.drag and self.drag.get("span_toggled"))

    def on_button(self, button, pressed, x, y):
        self.last_pointer = (x, y)
        if pressed:
            self.buttons.add(button)
        else:
            self.buttons.discard(button)
        if not self.settings["enabled"]:
            return
        if button == 1:
            if pressed:
                win = self.wm.window_at(x, y)
                if win is not None and self.wm.is_snappable(win, self.settings.get("allow_child_windows_snapping")) \
                        and not self.wm.is_excluded(win, config.excluded_apps(self.settings)):
                    geom = win.geometry()
                    self.drag = None if geom is None else {
                        "win": win, "geom": geom, "started": False, "maximized": self.wm.is_maximized(win),
                        "toggled": False, "span_toggled": False, "anchor": None, "monitor": None, "highlight": []}
                else:
                    self.drag = None
            else:
                if self.drag and self.drag["started"]:
                    self.finish_drag(x, y)
                self.drag = None
        elif pressed and self.drag and self.drag["started"]:
            if button == 2 and self.settings.get("mouse_middle_click_spanning"):
                self.drag["span_toggled"] = not self.drag["span_toggled"]
                if not self.drag["span_toggled"]:
                    self.drag["anchor"] = None
            elif self.settings.get("mouse_switch"):
                self.drag["toggled"] = not self.drag["toggled"]
            self.update_drag(x, y)

    def on_motion(self, x, y):
        self.last_pointer = (x, y)
        d = self.drag
        if not d or not self.settings["enabled"] or 1 not in self.buttons:
            return
        if not d["started"]:
            g = d["win"].geometry()
            if g is None:
                self.drag = None
                return
            moved = (g[0], g[1]) != d["geom"][:2]
            same_size = (g[2], g[3]) == d["geom"][2:]
            if moved and (same_size or d["maximized"]):
                d["started"] = True
                if d["maximized"]:
                    self.wm.restore_frames.pop(d["win"], None)
                log("drag started", d["win"].get_name())
            elif not same_size:
                self.drag = None  # a resize, not a move
                return
            else:
                return
        self.update_drag(x, y)

    def on_key(self, name, pressed):
        if pressed:
            self.keys.add(name)
        else:
            self.keys.discard(name)
        d = self.drag
        if name in ALL_MODIFIER_NAMES:
            log("key", name, "down" if pressed else "up", "| drag", "started" if d and d["started"] else
                ("pending" if d else "none"), "| buttons", sorted(self.buttons))
        if not d or not d["started"] or not self.settings["enabled"]:
            return
        if pressed and name == "Escape":
            self.cancel_drag()
            return
        digit = KP_DIGITS.get(name, name if name in DIGITS else None)
        if pressed and digit is not None and self.settings.get("quick_layout_switch", True):
            mon = monitor_at(self.zone_monitors(), *self.last_pointer)
            if mon:
                self.apply_layout_hotkey(int(digit), mon)
        if name in ALL_MODIFIER_NAMES or digit is not None:
            if name in MODIFIER_KEYS[self.spanning_key()] and not pressed and not d["span_toggled"]:
                d["anchor"] = None
            self.update_drag(*self.last_pointer)

    def update_drag(self, x, y):
        d = self.drag
        if not d:
            return
        active = self.zones_active()
        if active != d.get("logged_active"):
            d["logged_active"] = active
            log("zones", "SHOWN" if active else "hidden", "keys", sorted(self.keys))
        if not active:
            for o in self.overlays.values():
                o.hide_zones()
            d["highlight"] = []
            d["anchor"] = None
            return
        desktop = self.wm.current_desktop()
        mon = monitor_at(self.zone_monitors(), x, y)
        if mon is None:
            return
        show_all = self.settings.get("show_on_all_monitors")
        for m in self.zone_monitors():
            ov = self.overlays.get(m.id)
            if ov is None:
                continue
            if m.id == mon.id or show_all:
                _a, _r, rects = self.zones_for(m, desktop)
                ov.set_zones(rects, ov.highlighted if m.id == mon.id else ())
                ov.show_zones()
            else:
                ov.hide_zones()
        applied, resolved, rects = self.zones_for(mon, desktop)
        sens = resolved["sensitivity"] if resolved else 20
        hl = layouts.zones_at_point(rects, x, y, sens, self.settings.get("overlapping_zones_algorithm", 0))
        if self.multi_zone() and hl:
            if d["anchor"] is None or d["anchor"][0] != mon.id:
                d["anchor"] = (mon.id, list(hl))
            hl = layouts.expand_selection(rects, set(d["anchor"][1]) | set(hl))
        elif not self.multi_zone():
            d["anchor"] = None
        d["highlight"] = hl
        d["monitor"] = mon
        d["desktop"] = desktop
        for mid, ov in self.overlays.items():
            ov.set_highlight(hl if mid == mon.id else ())

    def cancel_drag(self):
        for o in self.overlays.values():
            o.hide_zones()
        self.drag = None

    def finish_drag(self, x, y):
        d = self.drag
        for o in self.overlays.values():
            o.hide_zones()
        win = d["win"]
        log("drop at", (x, y), "active", self.zones_active(), "keys", sorted(self.keys),
            "zones", d["highlight"])
        if self.zones_active() and d["highlight"] and d["monitor"] is not None:
            mon, zones, desktop = d["monitor"], list(d["highlight"]), d.get("desktop", 0)
            mainloop.timeout_add(60, lambda: (self.snap(win, mon, desktop, zones), False)[1])
        elif self.wm.get_zone_info(win) is not None:
            mainloop.timeout_add(60, lambda: (self.unsnap(win, (x, y)), False)[1])

    def flash(self, monitor, desktop):
        ov = self.overlays.get(monitor.id)
        if ov is None or (self.drag and self.drag["started"]):
            return
        _a, _r, rects = self.zones_for(monitor, desktop)
        ov.set_zones(rects)
        ov.flash()

    # ================================================================== hotkeys
    def register_hotkeys(self):
        inp = self.input
        inp.clear_hotkeys()
        s = self.settings
        failures = []

        def add(accel, cb):
            if accel and not inp.add_hotkey(accel, cb):
                failures.append(accel)

        add(s.get("editor_hotkey"), self.launch_editor)
        if s["enabled"]:
            if s.get("quick_layout_switch", True):
                for i in range(10):
                    add("%s%d" % (LAYOUT_MODS, i), lambda i=i: self.apply_layout_hotkey(i))
            if s.get("override_snap_hotkeys"):
                for direction, key in (("left", "Left"), ("right", "Right"), ("up", "Up"), ("down", "Down")):
                    add(MOVE_MODS + key, lambda d=direction: self.keyboard_move(d))
                    add(EXTEND_MODS + key, lambda d=direction: self.keyboard_extend(d))
            if s.get("window_switching", True):
                add(s.get("next_tab_hotkey"), lambda: self.switch_zone_window(1))
                add(s.get("prev_tab_hotkey"), lambda: self.switch_zone_window(-1))
        state = config.load_json(config.STATE_FILE, {})
        if state.get("hotkey-failures") != failures:
            state["hotkey-failures"] = failures
            config.save_json(config.STATE_FILE, state)
        if failures:
            log("could not register hotkeys:", failures)

    def cursor_monitor(self):
        return monitor_at(self.zone_monitors(), *pointer_position())

    def launch_editor(self):
        mon = self.cursor_monitor() if self.settings.get("use_cursor_monitor_for_editor", True) else None
        if mon is None:
            win = self.wm.active_window()
            if win:
                mon = monitor_for_rect(self.zone_monitors(), self.wm.frame_rect(win))
        launcher.launch_editor(mon.id if mon else None)

    def apply_layout_hotkey(self, key, monitor=None):
        uuid = self.store.layout_for_hotkey(key)
        if not uuid:
            return
        custom = self.store.custom(uuid)
        if not custom:
            return
        if monitor is None:
            win = self.wm.active_window()
            if win is not None and self.wm.is_snappable(win, True):
                monitor = monitor_for_rect(self.zone_monitors(), self.wm.frame_rect(win))
            else:
                monitor = self.cursor_monitor()
        if monitor is None:
            return
        desktop = self.wm.current_desktop()
        self.store.set_applied(monitor.id, desktop, self.store.applied_from_custom(custom))
        self.store.save_applied()
        # Update immediately rather than waiting for the config poll.
        self._applied_snapshot = self._snapshot_applied()
        self._cfg_mtimes = self._config_mtimes()
        self.on_layouts_changed({(monitor.id, desktop)}, False)
        if self.drag and self.drag["started"]:
            self.update_drag(*self.last_pointer)

    def _active_snappable(self):
        win = self.wm.active_window()
        if win is None or not self.wm.is_snappable(win, self.settings.get("allow_child_windows_snapping")):
            return None
        if self.wm.is_excluded(win, config.excluded_apps(self.settings)):
            return None
        return win

    def _window_context(self, win):
        desktop = self.wm.window_desktop(win)
        info = self.wm.get_zone_info(win)
        mon = None
        if info and info["desktop"] == desktop:
            mon = self.zone_monitor_by_id(info["monitor"])
        if mon is None:
            mon = monitor_for_rect(self.zone_monitors(), self.wm.frame_rect(win))
            info = None
        return mon, desktop, info

    def keyboard_move(self, direction):
        win = self._active_snappable()
        if win is None:
            return
        mon, desktop, info = self._window_context(win)
        if mon is None:
            return
        self.extend_state.pop(win, None)
        if self.settings.get("move_windows_based_on_position"):
            self._move_by_position(win, mon, desktop, info, direction)
            return
        if direction in ("up", "down"):
            if direction == "up":
                self.wm.set_zone_info(win, None, 0, "", None)
                self.wm.maximize(win, mon.workarea)
            elif info is not None:
                self.unsnap(win)
            elif self.wm.is_maximized(win):
                self.wm.unmaximize(win)
            else:
                self.wm.minimize(win)
            return
        _a, _r, rects = self.zones_for(mon, desktop)
        n = len(rects)
        current = info["zones"] if info else None
        mons = self.zone_monitors()
        across = self.settings.get("move_windows_across_monitors") and len(mons) > 1
        if current is None:
            target = 0 if direction == "right" else n - 1
        else:
            target = (max(current) + 1) if direction == "right" else (min(current) - 1)
        if n == 0 or target < 0 or target >= n:
            if across:
                i = [m.id for m in mons].index(mon.id)
                step = 1 if direction == "right" else -1
                for k in range(1, len(mons) + 1):
                    m2 = mons[(i + step * k) % len(mons)]
                    _a2, _r2, rects2 = self.zones_for(m2, desktop)
                    if rects2:
                        self.snap(win, m2, desktop, [0 if direction == "right" else len(rects2) - 1])
                        return
                return
            if n == 0:
                return
            target %= n
        self.snap(win, mon, desktop, [target])

    def _all_zone_targets(self, desktop, only=None):
        targets = []
        for m in self.zone_monitors():
            if only is not None and m.id != only.id:
                continue
            _a, _r, rects = self.zones_for(m, desktop)
            for i, r in enumerate(rects):
                targets.append((m, i, r))
        return targets

    def _move_by_position(self, win, mon, desktop, info, direction):
        across = self.settings.get("move_windows_across_monitors")
        targets = self._all_zone_targets(desktop, None if across else mon)
        if info:
            _a, _r, rects = self.zones_for(mon, desktop)
            cur_rect = layouts.union_all(rects[z] for z in info["zones"] if z < len(rects)) or \
                self.wm.frame_rect(win)
            targets = [t for t in targets if not (t[0].id == mon.id and t[1] in info["zones"])]
        else:
            cur_rect = self.wm.frame_rect(win)
        idx = layouts.next_zone_in_direction([t[2] for t in targets], cur_rect, direction)
        if idx is None:
            if not across and info is None and targets:
                # unsnapped window with nothing in that direction: snap to the closest zone
                idx = min(range(len(targets)), key=lambda i: (targets[i][2].cx - cur_rect.cx) ** 2 +
                          (targets[i][2].cy - cur_rect.cy) ** 2)
            else:
                return
        m, z, _r = targets[idx]
        self.snap(win, m, desktop, [z])

    def keyboard_extend(self, direction):
        win = self._active_snappable()
        if win is None:
            return
        mon, desktop, info = self._window_context(win)
        if mon is None:
            return
        _a, _r, rects = self.zones_for(mon, desktop)
        if not rects:
            return
        st = self.extend_state.get(win)
        if info is None:
            self.extend_state.pop(win, None)
            self._move_by_position(win, mon, desktop, None, direction)
            return
        if st is None or st["zones"] != info["zones"] or st["monitor"] != mon.id:
            st = {"origin": min(info["zones"]), "cursor": max(info["zones"]), "monitor": mon.id}
            if len(info["zones"]) == 1:
                st["cursor"] = st["origin"]
        cur = rects[st["cursor"]] if st["cursor"] < len(rects) else rects[-1]
        nxt = layouts.next_zone_in_direction(rects, cur, direction)
        if nxt is None:
            return
        st["cursor"] = nxt
        zones = layouts.expand_selection(rects, [st["origin"], nxt])
        self.snap(win, mon, desktop, zones)
        st["zones"] = zones
        self.extend_state[win] = st

    def switch_zone_window(self, step):
        win = self.wm.active_window()
        if win is None:
            return
        info = self.wm.get_zone_info(win)
        if not info:
            return
        same = []
        for w in self.wm.windows_stacked():
            if w.is_minimized():
                continue
            i2 = self.wm.get_zone_info(w)
            if i2 and i2["monitor"] == info["monitor"] and i2["zones"] == info["zones"] \
                    and i2["desktop"] == info["desktop"]:
                same.append(w)
        if len(same) < 2 or win not in same:
            return
        same.sort(key=hash)
        i = same.index(win)
        self.wm.activate(same[(i + step) % len(same)])

    # ================================================================== new windows
    def _window_list(self):
        info = Quartz.CGWindowListCopyWindowInfo(
            Quartz.kCGWindowListOptionOnScreenOnly | Quartz.kCGWindowListExcludeDesktopElements,
            Quartz.kCGNullWindowID) or []
        return {int(d["kCGWindowNumber"]): d for d in info if d.get("kCGWindowLayer", 1) == 0}

    def _poll_new_windows(self):
        s = self.settings
        wanted = s["enabled"] and (s.get("app_last_zone_move_windows") or s.get("open_window_on_active_monitor"))
        if not wanted:
            self._known_windows = None
            return True
        current = self._window_list()
        if self._known_windows is None:
            self._known_windows = set(current)
            return True
        new = [current[n] for n in current if n not in self._known_windows]
        self._known_windows = set(current)
        for d in new:
            mainloop.timeout_add(250, lambda d=d: (self.on_window_opened(d), False)[1])
        return True

    def on_window_opened(self, d):
        pid = int(d.get("kCGWindowOwnerPID", 0))
        b = d.get("kCGWindowBounds") or {}
        want = (int(b.get("X", 0)), int(b.get("Y", 0)), int(b.get("Width", 0)), int(b.get("Height", 0)))
        for win in self.wm.app_windows(pid):
            if win.geometry() == want:
                self._place_new_window(win)
                return

    def _place_new_window(self, win):
        if not self.wm.is_snappable(win, self.settings.get("allow_child_windows_snapping")):
            return
        if self.wm.is_excluded(win, config.excluded_apps(self.settings)) or self.wm.get_zone_info(win):
            return
        desktop = self.wm.window_desktop(win)
        mons = self.zone_monitors()
        if self.settings.get("open_window_on_active_monitor"):
            target_mon = self.cursor_monitor()
        else:
            target_mon = monitor_for_rect(mons, self.wm.frame_rect(win))
        if target_mon is None:
            return
        if self.settings.get("app_last_zone_move_windows"):
            for h in self.history.get(self.wm.app_id(win)):
                dev = h.get("device", {})
                if dev.get("monitor") != target_mon.id or dev.get("virtual-desktop") != desktop:
                    continue
                applied, _r, rects = self.zones_for(target_mon, desktop)
                if h.get("layout-id") != config.layout_id(applied):
                    continue
                zones = [z for z in h.get("zone-index-set", []) if z < len(rects)]
                if zones:
                    self.snap(win, target_mon, desktop, zones)
                    return
        if self.settings.get("open_window_on_active_monitor"):
            fr = self.wm.frame_rect(win)
            if monitor_for_rect(mons, fr).id != target_mon.id:
                wa = target_mon.workarea
                w, h = min(fr.w, wa.w), min(fr.h, wa.h)
                self.wm.move_resize(win, Rect(wa.cx - w / 2, wa.cy - h / 2, w, h))


# ====================================================================== Cocoa glue

class _Observer(AppKit.NSObject):
    def initWithCallback_(self, cb):
        self = objc.super(_Observer, self).init()
        self.cb = cb
        return self

    def fire_(self, _note):
        self.cb()


class _MenuTarget(AppKit.NSObject):
    def initWithDaemon_(self, daemon):
        self = objc.super(_MenuTarget, self).init()
        self.daemon = daemon
        return self

    def editor_(self, _sender):
        self.daemon.launch_editor()

    def settings_(self, _sender):
        launcher.launch_settings()

    def toggle_(self, _sender):
        self.daemon.set_enabled(not self.daemon.settings["enabled"])

    def quit_(self, _sender):
        self.daemon.quit()


class _AppDelegate(AppKit.NSObject):
    def initWithDaemon_(self, daemon):
        self = objc.super(_AppDelegate, self).init()
        self.daemon = daemon
        return self

    def applicationDidFinishLaunching_(self, _note):
        if is_trusted():
            self.daemon.startup()
            return
        print("%s needs Accessibility access: System Settings > Privacy & Security > Accessibility." % APP_NAME,
              file=sys.stderr)
        is_trusted(prompt=True)
        # Without a Dock icon nothing would show until access is granted, so say what is going on.
        AppKit.NSApp().activateIgnoringOtherApps_(True)
        a = AppKit.NSAlert.alloc().init()
        a.setMessageText_("%s needs Accessibility access" % APP_NAME)
        a.setInformativeText_("Turn on %s in System Settings > Privacy & Security > Accessibility. It starts "
                              "automatically once access is granted, and its icon appears in the menu bar."
                              % APP_NAME)
        a.addButtonWithTitle_("Open Privacy Settings")
        a.addButtonWithTitle_("Wait")
        a.addButtonWithTitle_("Quit")
        resp = a.runModal()
        if resp == AppKit.NSAlertFirstButtonReturn:
            import subprocess
            subprocess.Popen(["open", "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"])
        elif resp == AppKit.NSAlertThirdButtonReturn:
            AppKit.NSApp().terminate_(None)
            return

        def wait():
            if not is_trusted():
                return True
            self.daemon.startup()
            return False
        mainloop.timeout_add(1500, wait)

    def applicationWillTerminate_(self, _note):
        self.daemon.shutdown()


def _status_image():
    """Template menu-bar icon: a window split into three zones."""
    size = 18
    img = AppKit.NSImage.alloc().initWithSize_((size, size))
    img.lockFocus()
    AppKit.NSColor.blackColor().set()
    outer = AppKit.NSBezierPath.bezierPathWithRoundedRect_xRadius_yRadius_(((2, 3), (14, 12)), 2.5, 2.5)
    outer.setLineWidth_(1.5)
    outer.stroke()
    AppKit.NSBezierPath.fillRect_(((4, 5), (5, 8)))
    AppKit.NSBezierPath.fillRect_(((10, 9.5), (4, 3.5)))
    AppKit.NSBezierPath.fillRect_(((10, 5), (4, 3.5)))
    img.unlockFocus()
    img.setTemplate_(True)
    return img


def _single_instance_lock():
    """Returns an open, locked file, or None when another daemon is already running."""
    f = open(os.path.join(config.config_dir(), ".daemon.lock"), "w")
    try:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        f.close()
        return None
    f.write(str(os.getpid()))
    f.flush()
    return f


def main(argv=None):
    argv = list(sys.argv if argv is None else argv)
    if "--version" in argv:
        print("%s %s" % (APP_NAME, __version__))
        return 0
    if "--editor" in argv:
        from .editor import main as editor_main
        return editor_main([a for a in argv if a != "--editor"])
    if "--settings" in argv:
        from .settings_window import main as settings_main
        return settings_main([a for a in argv if a != "--settings"])
    if "--restore-macos" in argv:
        macos.EdgeTiling().restore()
        print("Restored the macOS window tiling settings")
        return 0
    lock = _single_instance_lock()
    if lock is None:
        # A second launch of the daemon opens the settings window.
        launcher.launch_settings()
        return 0
    app = AppKit.NSApplication.sharedApplication()
    app.setActivationPolicy_(AppKit.NSApplicationActivationPolicyAccessory)
    daemon = Daemon()
    delegate = _AppDelegate.alloc().initWithDaemon_(daemon)
    app.setDelegate_(delegate)
    for sig in (signal.SIGINT, signal.SIGTERM):
        MachSignals.signal(sig, lambda _s: app.terminate_(None))
    AppHelper.runEventLoop()
    lock.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
