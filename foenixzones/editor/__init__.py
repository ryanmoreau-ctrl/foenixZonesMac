"""foenixZones layout editor."""

import argparse
import copy
import json
import sys

import AppKit
import objc
from PyObjCTools import AppHelper

from .. import APP_NAME, config, launcher, layouts, ui
from ..layouts import Rect
from ..monitors import list_monitors, spanning_monitor
from ..spaces import current_desktop
from .common import CARD_W, CardView
from .zone_editor import CanvasEditor, GridEditor

MARGIN = 24
GAP = 12


class _ResizeDelegate(AppKit.NSObject):
    def initWithCallback_(self, cb):
        self = objc.super(_ResizeDelegate, self).init()
        self.cb = cb
        return self

    def windowDidResize_(self, _note):
        self.cb()


class EditorWindow:
    def __init__(self, monitor_id=None):
        self.settings = config.load_settings()
        self.store = config.Store()
        self.desktop = current_desktop()
        self.monitors = list_monitors()
        if self.settings.get("span_zones_across_monitors") and len(self.monitors) > 1:
            self.monitors = [spanning_monitor(self.monitors)]
        self.monitor = next((m for m in self.monitors if m.id == monitor_id), None) or \
            next((m for m in self.monitors if m.primary), self.monitors[0])
        self.zone_editor = None

        w = AppKit.NSWindow.alloc().initWithContentRect_styleMask_backing_defer_(
            ((0, 0), (980, 760)), AppKit.NSWindowStyleMaskTitled | AppKit.NSWindowStyleMaskClosable |
            AppKit.NSWindowStyleMaskMiniaturizable | AppKit.NSWindowStyleMaskResizable,
            AppKit.NSBackingStoreBuffered, False)
        w.setTitle_("%s Layout" % APP_NAME)
        w.setSubtitle_("Desktop %d" % (self.desktop + 1))
        w.setReleasedWhenClosed_(False)
        w.setContentMinSize_((CARD_W * 2 + GAP + MARGIN * 2, 420))
        self.window = w
        self._delegate = _ResizeDelegate.alloc().initWithCallback_(self.layout_cards)
        w.setDelegate_(self._delegate)

        root = w.contentView()
        # top bar: monitor selector + import / settings buttons
        self.monitor_bar = AppKit.NSSegmentedControl.alloc().init()
        ui.connect(self.monitor_bar, lambda s: self.select_monitor(self.monitors[s.selectedSegment()]))
        imp = ui.icon_button("square.and.arrow.down", "Import FancyZones / foenixZones custom-layouts.json",
                             self.import_layouts)
        gear = ui.icon_button("gearshape", "Settings", launcher.launch_settings)
        create = ui.button("+  Create new layout", self.create_layout, primary=True)

        self.doc = ui.FlippedView.alloc().initWithFrame_(((0, 0), (100, 100)))
        self.scroll = AppKit.NSScrollView.alloc().initWithFrame_(((0, 0), (100, 100)))
        self.scroll.setHasVerticalScroller_(True)
        self.scroll.setDrawsBackground_(False)
        self.scroll.setAutohidesScrollers_(True)
        self.scroll.setDocumentView_(self.doc)

        for v in (self.monitor_bar, imp, gear, create, self.scroll):
            ui.no_autoresize(v)
            root.addSubview_(v)
        ui.activate(
            self.monitor_bar.topAnchor().constraintEqualToAnchor_constant_(root.topAnchor(), 12),
            self.monitor_bar.centerXAnchor().constraintEqualToAnchor_(root.centerXAnchor()),
            gear.trailingAnchor().constraintEqualToAnchor_constant_(root.trailingAnchor(), -16),
            gear.centerYAnchor().constraintEqualToAnchor_(self.monitor_bar.centerYAnchor()),
            imp.trailingAnchor().constraintEqualToAnchor_constant_(gear.leadingAnchor(), -12),
            imp.centerYAnchor().constraintEqualToAnchor_(self.monitor_bar.centerYAnchor()),
            self.scroll.topAnchor().constraintEqualToAnchor_constant_(self.monitor_bar.bottomAnchor(), 8),
            self.scroll.leadingAnchor().constraintEqualToAnchor_(root.leadingAnchor()),
            self.scroll.trailingAnchor().constraintEqualToAnchor_(root.trailingAnchor()),
            self.scroll.bottomAnchor().constraintEqualToAnchor_constant_(create.topAnchor(), -12),
            create.trailingAnchor().constraintEqualToAnchor_constant_(root.trailingAnchor(), -20),
            create.bottomAnchor().constraintEqualToAnchor_constant_(root.bottomAnchor(), -16),
        )
        self.rebuild()
        w.center()

    # ------------------------------------------------------------------ data helpers
    def applied(self):
        a = self.store.applied_for(self.monitor.id, self.desktop)
        if a is None or self.store.resolve(a) is None:
            a = self.store.default_applied(self.monitor.vertical)
        return a

    def apply(self, applied):
        self.store.set_applied(self.monitor.id, self.desktop, applied)
        self.store.save_applied()
        self.rebuild()

    def apply_template(self, ltype):
        self.apply(self.store.applied_from_template(ltype))

    def apply_custom(self, uuid):
        c = self.store.custom(uuid)
        if c:
            self.apply(self.store.applied_from_custom(c))

    def next_custom_name(self):
        names = {c.get("name") for c in self.store.custom_layouts}
        i = 1
        while "Custom layout %d" % i in names:
            i += 1
        return "Custom layout %d" % i

    # ------------------------------------------------------------------ UI build
    def rebuild(self):
        mb = self.monitor_bar
        mb.setHidden_(len(self.monitors) < 2)
        mb.setSegmentCount_(len(self.monitors))
        for i, m in enumerate(self.monitors):
            mb.setLabel_forSegment_("%d   %d × %d" % (m.index + 1, m.geometry.w, m.geometry.h), i)
            mb.setToolTip_forSegment_(m.name, i)
            if m.id == self.monitor.id:
                mb.setSelectedSegment_(i)

        for v in list(self.doc.subviews()):
            v.removeFromSuperview()
        self.sections = []  # (header view, [cards])
        applied = self.applied()
        work = Rect(0, 0, self.monitor.workarea.w, self.monitor.workarea.h)

        cards = []
        for ltype in layouts.TEMPLATE_ORDER:
            res = self.store.resolve(self.store.applied_from_template(ltype))
            cards.append(self._card(layouts.TEMPLATE_NAMES[ltype], res, work, applied.get("type") == ltype,
                                    lambda lt=ltype: self.apply_template(lt),
                                    lambda lt=ltype: self.edit_template(lt), self._default_badge(ltype, None)))
        self.sections.append((ui.label("Templates", size=15, bold=True), cards))

        cards = []
        for c in self.store.custom_layouts:
            res = self.store.resolve(self.store.applied_from_custom(c))
            selected = applied.get("type") == "custom" and applied.get("uuid") == c["uuid"]
            key = self.store.hotkey_for(c["uuid"])
            badges = []
            if key is not None:
                badges.append("⌃⌥⌘%d" % key)
            db = self._default_badge(None, c["uuid"])
            if db:
                badges.append(db)
            cards.append(self._card(c.get("name", "Custom"), res, work, selected,
                                    lambda u=c["uuid"]: self.apply_custom(u),
                                    lambda u=c["uuid"]: self.edit_custom(u), " · ".join(badges)))
        header = ui.label("Custom", size=15, bold=True)
        self.sections.append((header, cards))
        if not cards:
            self.sections.append((ui.label("No custom layouts yet. Use “Create new layout” to design one.",
                                           secondary=True), []))
        for header, cards in self.sections:
            self.doc.addSubview_(header)
            for c in cards:
                self.doc.addSubview_(c)
        self.layout_cards()

    def layout_cards(self):
        width = self.scroll.contentSize().width
        cols = max(1, int((width - 2 * MARGIN + GAP) // (CARD_W + GAP)))
        y = MARGIN - 8
        for header, cards in self.sections:
            header.sizeToFit()
            header.setFrameOrigin_((MARGIN, y))
            y += header.frame().size.height + 10
            row_h = 0
            for i, c in enumerate(cards):
                col = i % cols
                if col == 0 and i:
                    y += row_h + GAP
                    row_h = 0
                c.setFrameOrigin_((MARGIN + col * (CARD_W + GAP), y))
                row_h = max(row_h, c.frame().size.height)
            y += row_h + (18 if cards else 6)
        self.doc.setFrameSize_((width, max(y + MARGIN, self.scroll.contentSize().height)))

    def _default_badge(self, ltype, uuid):
        out = []
        for orient in ("horizontal", "vertical"):
            d = self.store.default_layouts.get(orient) or {}
            if (uuid and d.get("uuid") == uuid) or (ltype and not d.get("uuid") and d.get("type") == ltype):
                out.append("Default " + orient)
        return ", ".join(out)

    @staticmethod
    def _card(name, resolved, work, selected, on_apply, on_edit, badge=""):
        return CardView.alloc().initWithName_resolved_work_selected_apply_edit_badge_(
            name, resolved, work, selected, on_apply, on_edit, badge)

    def select_monitor(self, m):
        self.monitor = m
        self.rebuild()

    # ------------------------------------------------------------------ dialogs
    def _default_checks(self, ltype, uuid):
        checks = {}
        for orient in ("horizontal", "vertical"):
            d = self.store.default_layouts.get(orient) or {}
            on = bool((uuid and d.get("uuid") == uuid) or (ltype and not d.get("uuid") and d.get("type") == ltype))
            checks[orient] = ui.checkbox("Default layout for %s displays" % orient, on)
        return checks

    def _save_defaults(self, checks, ltype, uuid):
        for orient, cb in checks.items():
            d = self.store.default_layouts.get(orient) or {}
            is_now = (uuid and d.get("uuid") == uuid) or (ltype and not d.get("uuid") and d.get("type") == ltype)
            if ui.is_on(cb):
                self.store.default_layouts[orient] = {"type": "custom" if uuid else ltype, "uuid": uuid}
            elif is_now:
                self.store.default_layouts[orient] = copy.deepcopy(config.DEFAULT_DEFAULT_LAYOUTS[orient])
        self.store.save_default_layouts()

    def edit_template(self, ltype):
        t = self.store.template(ltype)
        rows = []
        count = spacing_switch = spacing = None
        if ltype != "blank":
            count = ui.Number(t["zone-count"], 1, layouts.MAX_ZONES)
            rows.append(("Number of zones", count.view))
            if ltype != "focus":
                spacing_switch = ui.switch(t["show-spacing"])
                rows.append(("Show space around zones", spacing_switch))
                spacing = ui.Number(t["spacing"], 0, 200)
                rows.append(("Space around zones (pt)", spacing.view))
        sens = ui.Number(t["sensitivity-radius"], 0, 200)
        rows.append(("Highlight distance (pt)", sens.view))
        checks = self._default_checks(ltype, None)
        rows += [checks["horizontal"], checks["vertical"]]
        buttons = ["Save", "Cancel"] + (["Edit zones…"] if ltype != "blank" else [])
        resp = ui.alert("Edit “%s”" % layouts.TEMPLATE_NAMES[ltype],
                        "Highlight distance is how close to a zone edge the pointer must be to highlight "
                        "neighbouring zones.", buttons, accessory=ui.form(rows))
        if resp == 1:
            return
        if count:
            t["zone-count"] = count.get()
        if spacing_switch:
            t["show-spacing"] = ui.is_on(spacing_switch)
            t["spacing"] = spacing.get()
        t["sensitivity-radius"] = sens.get()
        self.store.save_templates()
        self._save_defaults(checks, ltype, None)
        # refresh the applied copy of this template on every device using it
        for a in self.store.applied:
            if a.get("applied-layout", {}).get("type") == ltype:
                a["applied-layout"] = self.store.applied_from_template(ltype)
        self.store.save_applied()
        if resp == 2:
            self.template_to_custom(ltype)
            return
        if self.applied().get("type") != ltype:
            self.apply_template(ltype)
        self.rebuild()

    def template_to_custom(self, ltype):
        t = self.store.template(ltype)
        work = Rect(0, 0, self.monitor.workarea.w, self.monitor.workarea.h)
        uuid = config.new_uuid()
        if ltype == "focus":
            info = layouts.canvas_from_rects(layouts.focus_rects(t["zone-count"], work), work)
            info["sensitivity-radius"] = t["sensitivity-radius"]
            custom = {"uuid": uuid, "name": self.next_custom_name(), "type": "canvas", "info": info}
        else:
            info = layouts.template_grid(ltype, t["zone-count"])
            info.update({"show-spacing": t["show-spacing"], "spacing": t["spacing"],
                         "sensitivity-radius": t["sensitivity-radius"]})
            custom = {"uuid": uuid, "name": self.next_custom_name(), "type": "grid", "info": info}
        self.open_zone_editor(custom, is_new=True)

    def edit_custom(self, uuid):
        c = self.store.custom(uuid)
        if not c:
            return
        info = c.setdefault("info", {})
        name = ui.text_field(c.get("name", ""))
        rows = [("Name", name)]
        spacing_switch = spacing = None
        if c.get("type") == "grid":
            spacing_switch = ui.switch(bool(info.get("show-spacing", True)))
            rows.append(("Show space around zones", spacing_switch))
            spacing = ui.Number(info.get("spacing", 16), 0, 200)
            rows.append(("Space around zones (pt)", spacing.view))
        sens = ui.Number(info.get("sensitivity-radius", 20), 0, 200)
        rows.append(("Highlight distance (pt)", sens.view))
        items = [("none", "None")]
        for k in range(10):
            owner = self.store.layout_for_hotkey(k)
            text = "⌃⌥⌘%d" % k
            if owner and owner != uuid:
                oc = self.store.custom(owner)
                text += "  (used by %s)" % (oc.get("name") if oc else "another layout")
            items.append((str(k), text))
        cur = self.store.hotkey_for(uuid)
        key_popup = ui.popup(items, "none" if cur is None else str(cur))
        rows.append(("Layout shortcut", key_popup))
        checks = self._default_checks(None, uuid)
        rows += [checks["horizontal"], checks["vertical"]]
        resp = ui.alert("Edit “%s”" % c.get("name"), "Press ⌃⌥⌘ + the shortcut number to switch to this layout.",
                        ["Save", "Cancel", "Edit zones…", "Duplicate", "Delete"], accessory=ui.form(rows))
        if resp == 1:
            return
        if resp == 4:
            if ui.alert("Delete “%s”?" % c.get("name"), "Displays using this layout will fall back to the "
                        "default layout.", ["Delete", "Cancel"], style=AppKit.NSAlertStyleWarning) == 0:
                self.delete_custom(uuid)
            self.rebuild()
            return
        c["name"] = str(name.stringValue()).strip() or c.get("name") or self.next_custom_name()
        if spacing_switch:
            info["show-spacing"] = ui.is_on(spacing_switch)
            info["spacing"] = spacing.get()
        info["sensitivity-radius"] = sens.get()
        kid = ui.popup_value(key_popup)
        self.store.set_hotkey(uuid, None if kid in (None, "none") else int(kid))
        self._save_defaults(checks, None, uuid)
        self.store.save_custom()
        self.store.save_hotkeys()
        for a in self.store.applied:
            if a.get("applied-layout", {}).get("uuid") == uuid:
                a["applied-layout"] = self.store.applied_from_custom(c)
        self.store.save_applied()
        if resp == 2:
            self.open_zone_editor(c, is_new=False)
            return
        if resp == 3:
            new = copy.deepcopy(c)
            new["uuid"] = config.new_uuid()
            new["name"] = "%s (copy)" % c.get("name", "Custom")
            self.store.custom_layouts.append(new)
            self.store.save_custom()
        self.rebuild()

    def delete_custom(self, uuid):
        self.store.custom_layouts = [c for c in self.store.custom_layouts if c.get("uuid") != uuid]
        self.store.set_hotkey(uuid, None)
        self.store.applied = [a for a in self.store.applied if a.get("applied-layout", {}).get("uuid") != uuid]
        for orient in ("horizontal", "vertical"):
            if (self.store.default_layouts.get(orient) or {}).get("uuid") == uuid:
                self.store.default_layouts[orient] = copy.deepcopy(config.DEFAULT_DEFAULT_LAYOUTS[orient])
        self.store.save_all()

    def create_layout(self):
        name = ui.text_field(self.next_custom_name())
        grid_radio = ui.radio("Grid", True)
        canvas_radio = ui.radio("Canvas", False)
        rows = [("Name", name), grid_radio,
                ui.label("     Zones are split and merged on a grid; they never overlap.", size=11, secondary=True),
                canvas_radio,
                ui.label("     Zones are free-form rectangles that can overlap.", size=11, secondary=True)]
        resp = ui.alert("Create new layout", "", ["Create", "Cancel"], accessory=ui.form(rows))
        if resp != 0:
            return
        nm = str(name.stringValue()).strip() or self.next_custom_name()
        uuid = config.new_uuid()
        if ui.is_on(grid_radio):
            info = layouts.template_grid("columns", 2)
            info.update({"show-spacing": True, "spacing": 16, "sensitivity-radius": 20})
            custom = {"uuid": uuid, "name": nm, "type": "grid", "info": info}
        else:
            work = Rect(0, 0, self.monitor.workarea.w, self.monitor.workarea.h)
            info = {"ref-width": work.w, "ref-height": work.h, "zones": [], "sensitivity-radius": 20}
            custom = {"uuid": uuid, "name": nm, "type": "canvas", "info": info}
        self.open_zone_editor(custom, is_new=True)

    def open_zone_editor(self, custom, is_new):
        info = custom["info"]

        def done(result):
            self.zone_editor = None
            self.window.makeKeyAndOrderFront_(None)
            if result is None:
                self.rebuild()
                return
            if custom["type"] == "grid":
                for k in ("rows", "columns", "rows-percentage", "columns-percentage", "cell-child-map"):
                    info[k] = result[k]
            else:
                info["ref-width"], info["ref-height"], info["zones"] = \
                    result["ref-width"], result["ref-height"], result["zones"]
            if is_new:
                self.store.custom_layouts.append(custom)
            self.store.save_custom()
            self.apply_custom(custom["uuid"])

        self.window.orderOut_(None)
        if custom["type"] == "grid":
            sp = info.get("spacing", 0) if info.get("show-spacing") else 0
            self.zone_editor = GridEditor(self.monitor, custom["name"], info, sp, done)
        else:
            self.zone_editor = CanvasEditor(self.monitor, custom["name"], info, done)
        self.zone_editor.present_editor()

    def import_layouts(self):
        panel = AppKit.NSOpenPanel.openPanel()
        panel.setTitle_("Import layouts")
        panel.setPrompt_("Import")
        panel.setAllowedFileTypes_(["json"])
        if panel.runModal() != AppKit.NSModalResponseOK:
            return
        path = str(panel.URL().path())
        try:
            with open(path, "r", encoding="utf-8-sig") as f:
                data = json.load(f)
            items = data.get("custom-layouts", []) if isinstance(data, dict) else []
            existing = {c.get("uuid") for c in self.store.custom_layouts}
            added = 0
            for c in items:
                if c.get("type") not in ("grid", "canvas") or "info" not in c:
                    continue
                c = copy.deepcopy(c)
                if not c.get("uuid") or c["uuid"] in existing:
                    c["uuid"] = config.new_uuid()
                c.setdefault("name", self.next_custom_name())
                self.store.custom_layouts.append(c)
                existing.add(c["uuid"])
                added += 1
            self.store.save_custom()
            msg = "Imported %d layout%s." % (added, "" if added == 1 else "s")
        except (OSError, ValueError, AttributeError) as e:
            msg = "Could not import: %s" % e
        ui.alert(msg)
        self.rebuild()


def main(argv=None):
    argv = list(sys.argv if argv is None else argv)
    p = argparse.ArgumentParser(prog="foenixzones-editor")
    p.add_argument("--monitor", default=None)
    args, _ = p.parse_known_args(argv[1:])
    app = ui.make_app()
    ui.quit_on_last_window(app)
    win = EditorWindow(args.monitor)
    win.window.makeKeyAndOrderFront_(None)
    app.activateIgnoringOtherApps_(True)
    AppHelper.runEventLoop()
    return 0
