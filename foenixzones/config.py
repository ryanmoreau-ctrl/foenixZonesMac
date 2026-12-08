"""Configuration storage.

All state lives as JSON in ``~/Library/Application Support/foenixZones`` (override with
``FOENIXZONES_CONFIG_DIR``). File names and the layout JSON schema follow the
FancyZones conventions so layouts exported from Windows can be imported.
"""

import copy
import json
import os
import tempfile
import uuid as uuidlib

SETTINGS_FILE = "settings.json"
CUSTOM_LAYOUTS_FILE = "custom-layouts.json"
APPLIED_LAYOUTS_FILE = "applied-layouts.json"
LAYOUT_HOTKEYS_FILE = "layout-hotkeys.json"
LAYOUT_TEMPLATES_FILE = "layout-templates.json"
DEFAULT_LAYOUTS_FILE = "default-layouts.json"
APP_ZONE_HISTORY_FILE = "app-zone-history.json"
STATE_FILE = "state.json"

# Overlapping zones algorithms
OVERLAP_SMALLEST = 0
OVERLAP_LARGEST = 1
OVERLAP_POSITIONAL = 2
OVERLAP_CLOSEST_CENTER = 3

DEFAULT_SETTINGS = {
    "enabled": True,
    # Zone activation
    "shift_drag": True,
    # Key held to show zones while dragging: "shift", "ctrl", "alt" (Option) or "cmd".
    "activation_key": "shift",
    "mouse_switch": False,
    "mouse_middle_click_spanning": False,
    "show_on_all_monitors": False,
    "span_zones_across_monitors": False,
    "overlapping_zones_algorithm": OVERLAP_SMALLEST,
    # Zone appearance
    "use_system_theme": True,
    "zone_highlight_color": "#008CFF",
    "zone_color": "#F5FCFF",
    "zone_border_color": "#FFFFFF",
    "zone_number_color": "#000000",
    "highlight_opacity": 50,
    "show_zone_number": True,
    # Window behaviour
    "display_or_workarea_change_move_windows": True,
    "zone_set_change_move_windows": False,
    "app_last_zone_move_windows": False,
    "open_window_on_active_monitor": False,
    "restore_size": False,
    "allow_child_windows_snapping": False,
    # Turn off macOS's own "drag windows to screen edges to tile" while foenixZones runs.
    "disable_macos_edge_tiling": True,
    # Keyboard snapping
    "override_snap_hotkeys": False,
    "move_windows_based_on_position": False,
    "move_windows_across_monitors": False,
    # Window switching
    "window_switching": True,
    "next_tab_hotkey": "<Control><Alt>Page_Down",
    "prev_tab_hotkey": "<Control><Alt>Page_Up",
    # Layout switching
    "quick_layout_switch": True,
    "flash_zones_on_quick_switch": True,
    # Editor
    "editor_hotkey": "<Control><Alt><Super>grave",
    "use_cursor_monitor_for_editor": True,
    # Excluded apps, one per line (matched against bundle id, app name, executable)
    "excluded_apps": "",
    "show_tray_icon": True,
}

DEFAULT_TEMPLATES = [
    {"type": "blank", "zone-count": 0, "show-spacing": False, "spacing": 0, "sensitivity-radius": 20},
    {"type": "focus", "zone-count": 3, "show-spacing": False, "spacing": 0, "sensitivity-radius": 20},
    {"type": "columns", "zone-count": 3, "show-spacing": True, "spacing": 16, "sensitivity-radius": 20},
    {"type": "rows", "zone-count": 3, "show-spacing": True, "spacing": 16, "sensitivity-radius": 20},
    {"type": "grid", "zone-count": 4, "show-spacing": True, "spacing": 16, "sensitivity-radius": 20},
    {"type": "priority-grid", "zone-count": 3, "show-spacing": True, "spacing": 16, "sensitivity-radius": 20},
]

SIXTEEN_GRID_UUID = "{04C1C28F-A9AB-4B56-A09E-77C9EB8329E6}"

# Custom layouts shipped with foenixZones, added when a user has no custom layouts file yet.
BUNDLED_CUSTOM_LAYOUTS = [
    {
        "uuid": SIXTEEN_GRID_UUID,
        "name": "16 grid",
        "type": "grid",
        "info": {
            "rows": 4,
            "columns": 4,
            "rows-percentage": [2500, 2500, 2500, 2500],
            "columns-percentage": [2500, 2500, 2500, 2500],
            "cell-child-map": [[0, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11], [12, 13, 14, 15]],
            "show-spacing": False,
            "spacing": 16,
            "sensitivity-radius": 20,
        },
    },
]

DEFAULT_DEFAULT_LAYOUTS = {
    "horizontal": {"type": "custom", "uuid": SIXTEEN_GRID_UUID},
    "vertical": {"type": "rows", "uuid": None},
}
FALLBACK_TEMPLATE = {"horizontal": "priority-grid", "vertical": "rows"}


def config_dir():
    d = os.environ.get("FOENIXZONES_CONFIG_DIR")
    if not d:
        d = os.path.expanduser("~/Library/Application Support/foenixZones")
    os.makedirs(d, exist_ok=True)
    return d


def path(name):
    return os.path.join(config_dir(), name)


def new_uuid():
    # FancyZones style braced upper-case GUID
    return "{" + str(uuidlib.uuid4()).upper() + "}"


def load_json(name, default):
    try:
        with open(path(name), "r", encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return copy.deepcopy(default)


def save_json(name, data):
    target = path(name)
    fd, tmp = tempfile.mkstemp(prefix="." + name, dir=config_dir())
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        json.dump(data, f, indent=2)
    os.replace(tmp, target)


# ---------------------------------------------------------------- settings

def load_settings():
    data = load_json(SETTINGS_FILE, {})
    s = copy.deepcopy(DEFAULT_SETTINGS)
    if isinstance(data, dict):
        for k, v in data.items():
            if k in s:
                s[k] = v
    return s


def save_settings(settings):
    save_json(SETTINGS_FILE, settings)


def excluded_apps(settings):
    return [l.strip().lower() for l in settings.get("excluded_apps", "").splitlines() if l.strip()]


# ---------------------------------------------------------------- layouts

class Store:
    """In-memory view of all layout related JSON files."""

    def __init__(self):
        self.reload()

    def reload(self):
        if not os.path.exists(path(CUSTOM_LAYOUTS_FILE)):
            save_json(CUSTOM_LAYOUTS_FILE, {"custom-layouts": copy.deepcopy(BUNDLED_CUSTOM_LAYOUTS)})
        self.custom_layouts = load_json(CUSTOM_LAYOUTS_FILE, {"custom-layouts": []}).get("custom-layouts", [])
        self.applied = load_json(APPLIED_LAYOUTS_FILE, {"applied-layouts": []}).get("applied-layouts", [])
        self.hotkeys = load_json(LAYOUT_HOTKEYS_FILE, {"layout-hotkeys": []}).get("layout-hotkeys", [])
        templates = load_json(LAYOUT_TEMPLATES_FILE, {"layout-templates": []}).get("layout-templates", [])
        self.templates = copy.deepcopy(DEFAULT_TEMPLATES)
        for t in templates:
            for i, d in enumerate(self.templates):
                if d["type"] == t.get("type"):
                    self.templates[i].update(t)
        self.default_layouts = copy.deepcopy(DEFAULT_DEFAULT_LAYOUTS)
        dl = load_json(DEFAULT_LAYOUTS_FILE, {}).get("default-layouts", {})
        if isinstance(dl, dict):
            self.default_layouts.update(dl)

    # -- persistence
    def save_custom(self):
        save_json(CUSTOM_LAYOUTS_FILE, {"custom-layouts": self.custom_layouts})

    def save_applied(self):
        save_json(APPLIED_LAYOUTS_FILE, {"applied-layouts": self.applied})

    def save_hotkeys(self):
        save_json(LAYOUT_HOTKEYS_FILE, {"layout-hotkeys": self.hotkeys})

    def save_templates(self):
        save_json(LAYOUT_TEMPLATES_FILE, {"layout-templates": self.templates})

    def save_default_layouts(self):
        save_json(DEFAULT_LAYOUTS_FILE, {"default-layouts": self.default_layouts})

    def save_all(self):
        self.save_custom()
        self.save_applied()
        self.save_hotkeys()
        self.save_templates()
        self.save_default_layouts()

    # -- lookups
    def template(self, ltype):
        for t in self.templates:
            if t["type"] == ltype:
                return t
        return None

    def custom(self, uuid):
        for c in self.custom_layouts:
            if c.get("uuid") == uuid:
                return c
        return None

    def hotkey_for(self, uuid):
        for h in self.hotkeys:
            if h.get("layout-id") == uuid:
                return h.get("key")
        return None

    def layout_for_hotkey(self, key):
        for h in self.hotkeys:
            if h.get("key") == key:
                return h.get("layout-id")
        return None

    def set_hotkey(self, uuid, key):
        self.hotkeys = [h for h in self.hotkeys if h.get("layout-id") != uuid and h.get("key") != key]
        if key is not None:
            self.hotkeys.append({"key": key, "layout-id": uuid})

    def applied_for(self, monitor_id, desktop):
        for a in self.applied:
            dev = a.get("device", {})
            if dev.get("monitor") == monitor_id and dev.get("virtual-desktop") == desktop:
                return a.get("applied-layout")
        return None

    def set_applied(self, monitor_id, desktop, layout):
        self.applied = [a for a in self.applied
                        if not (a.get("device", {}).get("monitor") == monitor_id
                                and a.get("device", {}).get("virtual-desktop") == desktop)]
        self.applied.append({"device": {"monitor": monitor_id, "virtual-desktop": desktop},
                             "applied-layout": layout})

    def applied_from_template(self, ltype):
        t = self.template(ltype) or {"type": ltype, "zone-count": 3, "show-spacing": True,
                                     "spacing": 16, "sensitivity-radius": 20}
        return {"uuid": None, "type": ltype, "show-spacing": t["show-spacing"], "spacing": t["spacing"],
                "zone-count": t["zone-count"], "sensitivity-radius": t["sensitivity-radius"]}

    def applied_from_custom(self, custom):
        info = custom.get("info", {})
        return {"uuid": custom["uuid"], "type": "custom",
                "show-spacing": info.get("show-spacing", False), "spacing": info.get("spacing", 0),
                "zone-count": 0, "sensitivity-radius": info.get("sensitivity-radius", 20)}

    def default_applied(self, vertical):
        orient = "vertical" if vertical else "horizontal"
        d = self.default_layouts.get(orient) or {}
        if d.get("uuid"):
            c = self.custom(d["uuid"])
            if c:
                return self.applied_from_custom(c)
        ltype = d.get("type")
        if ltype not in {t["type"] for t in DEFAULT_TEMPLATES}:
            ltype = FALLBACK_TEMPLATE[orient]  # default custom layout was deleted
        return self.applied_from_template(ltype)

    def resolve(self, applied):
        """Return a concrete layout description for an applied-layout entry.

        Result: dict(kind='grid'|'canvas'|'focus'|'blank', info=..., spacing=int,
        sensitivity=int, uuid=..., name=...)
        """
        from . import layouts
        if applied is None:
            return None
        ltype = applied.get("type")
        spacing = applied.get("spacing", 0) if applied.get("show-spacing") else 0
        sens = applied.get("sensitivity-radius", 20)
        if ltype == "custom":
            c = self.custom(applied.get("uuid"))
            if not c:
                return None
            info = c.get("info", {})
            if c.get("type") == "canvas":
                return {"kind": "canvas", "info": info, "spacing": 0, "sensitivity": info.get("sensitivity-radius", sens),
                        "uuid": c["uuid"], "name": c.get("name", "Custom")}
            sp = info.get("spacing", 0) if info.get("show-spacing") else 0
            return {"kind": "grid", "info": info, "spacing": sp, "sensitivity": info.get("sensitivity-radius", sens),
                    "uuid": c["uuid"], "name": c.get("name", "Custom")}
        if ltype == "blank":
            return {"kind": "blank", "info": None, "spacing": 0, "sensitivity": sens, "uuid": None, "name": "No layout"}
        if ltype == "focus":
            return {"kind": "focus", "info": {"zone-count": applied.get("zone-count", 3)}, "spacing": 0,
                    "sensitivity": sens, "uuid": None, "name": layouts.TEMPLATE_NAMES["focus"]}
        info = layouts.template_grid(ltype, applied.get("zone-count", 3))
        if info is None:
            return None
        return {"kind": "grid", "info": info, "spacing": spacing, "sensitivity": sens, "uuid": None,
                "name": layouts.TEMPLATE_NAMES.get(ltype, ltype)}


def layout_id(applied):
    """Stable identifier of an applied layout used in window zone bookkeeping."""
    if not applied:
        return ""
    if applied.get("type") == "custom":
        return applied.get("uuid") or ""
    return "%s:%s" % (applied.get("type"), applied.get("zone-count"))


# ---------------------------------------------------------------- app zone history

class History:
    """Remembers the zones each application was last snapped to."""

    def __init__(self):
        data = load_json(APP_ZONE_HISTORY_FILE, {"app-zone-history": []})
        self.entries = data.get("app-zone-history", [])

    def save(self):
        save_json(APP_ZONE_HISTORY_FILE, {"app-zone-history": self.entries})

    def set(self, app, monitor_id, desktop, layout, zones):
        for e in self.entries:
            if e.get("app-path") == app:
                hist = [h for h in e.get("history", [])
                        if not (h.get("device", {}).get("monitor") == monitor_id
                                and h.get("device", {}).get("virtual-desktop") == desktop)]
                hist.insert(0, {"device": {"monitor": monitor_id, "virtual-desktop": desktop},
                                "layout-id": layout, "zone-index-set": list(zones)})
                e["history"] = hist[:16]
                break
        else:
            self.entries.append({"app-path": app, "history": [
                {"device": {"monitor": monitor_id, "virtual-desktop": desktop},
                 "layout-id": layout, "zone-index-set": list(zones)}]})
        self.save()

    def remove(self, app, monitor_id, desktop):
        for e in self.entries:
            if e.get("app-path") == app:
                e["history"] = [h for h in e.get("history", [])
                                if not (h.get("device", {}).get("monitor") == monitor_id
                                        and h.get("device", {}).get("virtual-desktop") == desktop)]
        self.save()

    def get(self, app):
        for e in self.entries:
            if e.get("app-path") == app:
                return e.get("history", [])
        return []
