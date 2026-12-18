//! foenixZones layout editor.

pub mod common;
pub mod zone_editor;

use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DeclaredClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAlertStyle, NSBackingStoreType, NSControlStateValueOff, NSModalResponseOK, NSOpenPanel,
    NSScrollView, NSSegmentedControl, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSArray, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use serde_json::Value;

use crate::APP_NAME;
use crate::config::{
    self, AppliedLayout, CanvasInfo, CustomLayout, CustomLayoutContent, DefaultLayoutRef, Settings,
    Store,
};
use crate::editor::common::{CARD_W, CardView};
use crate::editor::zone_editor::{EditorResult, ZoneEditor};
use crate::launcher;
use crate::layouts::{self, Rect};
use crate::monitors::{Monitor, list_monitors, spanning_monitor};
use crate::spaces::current_desktop;
use crate::ui::{self, FlippedView, FormRow, NumberControl};

const MARGIN: f64 = 24.0;
const GAP: f64 = 12.0;

struct ResizeDelegateIvars {
    cb: RefCell<Box<dyn FnMut()>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ResizeDelegateIvars]
    struct ResizeDelegate;

    unsafe impl NSObjectProtocol for ResizeDelegate {}

    unsafe impl NSWindowDelegate for ResizeDelegate {
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _note: &NSNotification) {
            if let Ok(mut cb) = self.ivars().cb.try_borrow_mut() {
                cb();
            }
        }
    }
);

impl ResizeDelegate {
    fn new<F: FnMut() + 'static>(mtm: MainThreadMarker, cb: F) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(ResizeDelegateIvars {
            cb: RefCell::new(Box::new(cb)),
        });
        unsafe { msg_send![super(this), init] }
    }
}

struct EditorState {
    mtm: MainThreadMarker,
    #[allow(dead_code)]
    settings: Settings,
    store: Store,
    desktop: usize,
    monitors: Vec<Monitor>,
    monitor: Monitor,
    zone_editor: Option<ZoneEditor>,
    window: Retained<NSWindow>,
    monitor_bar: Retained<NSSegmentedControl>,
    scroll: Retained<NSScrollView>,
    doc: Retained<FlippedView>,
    sections: Vec<(Retained<NSView>, Vec<Retained<NSView>>)>,
}

impl EditorState {
    fn applied(&self) -> AppliedLayout {
        if let Some(a) = self.store.applied_for(&self.monitor.id, self.desktop)
            && self.store.resolve(a).is_some()
        {
            return a.clone();
        }
        self.store.default_applied(self.monitor.vertical())
    }

    fn next_custom_name(&self) -> String {
        let names: HashSet<&str> = self
            .store
            .custom_layouts
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        let mut i = 1usize;
        loop {
            let cand = format!("Custom layout {i}");
            if !names.contains(cand.as_str()) {
                return cand;
            }
            i += 1;
        }
    }

    fn default_badge(&self, ltype: Option<&str>, uuid: Option<&str>) -> String {
        let mut out = Vec::new();
        for (orient, d) in [
            ("horizontal", &self.store.default_layouts.horizontal),
            ("vertical", &self.store.default_layouts.vertical),
        ] {
            let matched = (uuid.is_some() && d.uuid.as_deref() == uuid)
                || (ltype.is_some() && d.uuid.is_none() && Some(d.layout_type.as_str()) == ltype);
            if matched {
                out.push(format!("Default {orient}"));
            }
        }
        out.join(", ")
    }

    fn is_default(&self, orient: &str, ltype: Option<&str>, uuid: Option<&str>) -> bool {
        let d = if orient == "vertical" {
            &self.store.default_layouts.vertical
        } else {
            &self.store.default_layouts.horizontal
        };
        (uuid.is_some() && d.uuid.as_deref() == uuid)
            || (ltype.is_some() && d.uuid.is_none() && Some(d.layout_type.as_str()) == ltype)
    }

    fn save_defaults(
        &mut self,
        horiz_on: bool,
        vert_on: bool,
        ltype: Option<&str>,
        uuid: Option<&str>,
    ) {
        for (orient, on) in [("horizontal", horiz_on), ("vertical", vert_on)] {
            let is_now = self.is_default(orient, ltype, uuid);
            let slot = if orient == "vertical" {
                &mut self.store.default_layouts.vertical
            } else {
                &mut self.store.default_layouts.horizontal
            };
            if on {
                *slot = DefaultLayoutRef {
                    layout_type: if uuid.is_some() {
                        "custom".to_string()
                    } else {
                        ltype.unwrap_or("priority-grid").to_string()
                    },
                    uuid: uuid.map(|u| u.to_string()),
                };
            } else if is_now {
                *slot = config::default_layout_for_orient(orient);
            }
        }
        self.store.save_default_layouts();
    }

    fn layout_cards(&self) {
        let content_size = self.scroll.contentSize();
        let width = content_size.width;
        let cols = (((width - 2.0 * MARGIN + GAP) / (CARD_W + GAP)).floor() as usize).max(1);
        let mut y = MARGIN - 8.0;
        for (header, cards) in &self.sections {
            let h_height = header.fittingSize().height.max(header.frame().size.height);
            let h_width = header.fittingSize().width.max(header.frame().size.width);
            header.setFrame(NSRect::new(
                NSPoint::new(MARGIN, y),
                NSSize::new(h_width, h_height),
            ));
            y += h_height + 10.0;
            let mut row_h: f64 = 0.0;
            for (i, c) in cards.iter().enumerate() {
                let col = i % cols;
                if col == 0 && i > 0 {
                    y += row_h + GAP;
                    row_h = 0.0;
                }
                c.setFrameOrigin(NSPoint::new(MARGIN + col as f64 * (CARD_W + GAP), y));
                row_h = row_h.max(c.frame().size.height);
            }
            y += row_h + if cards.is_empty() { 6.0 } else { 18.0 };
        }
        self.doc
            .setFrameSize(NSSize::new(width, (y + MARGIN).max(content_size.height)));
    }
}

fn rebuild(state: &Rc<RefCell<EditorState>>) {
    {
        let mut st = state.borrow_mut();
        let mtm = st.mtm;
        let mb = st.monitor_bar.clone();
        mb.setHidden(st.monitors.len() < 2);
        mb.setSegmentCount(st.monitors.len() as isize);
        for (i, m) in st.monitors.iter().enumerate() {
            mb.setLabel_forSegment(
                &NSString::from_str(&format!(
                    "{}   {} × {}",
                    m.index + 1,
                    m.geometry.w,
                    m.geometry.h
                )),
                i as isize,
            );
            mb.setToolTip_forSegment(Some(&NSString::from_str(&m.name)), i as isize);
            if m.id == st.monitor.id {
                mb.setSelectedSegment(i as isize);
            }
        }

        let existing = st.doc.subviews();
        let to_remove: Vec<Retained<NSView>> = (0..existing.len())
            .map(|i| existing.objectAtIndex(i))
            .collect();
        for v in to_remove {
            v.removeFromSuperview();
        }
        st.sections.clear();

        let applied = st.applied();
        let work = Rect::new(0, 0, st.monitor.workarea.w, st.monitor.workarea.h);

        // Templates section
        let mut tmpl_cards: Vec<Retained<NSView>> = Vec::new();
        for &ltype in layouts::TEMPLATE_ORDER {
            let app_tmpl = st.store.applied_from_template(ltype);
            let res = st.store.resolve(&app_tmpl);
            let selected = applied.layout_type == ltype;
            let badge = st.default_badge(Some(ltype), None);
            let st_apply = Rc::clone(state);
            let lt_apply = ltype.to_string();
            let st_edit = Rc::clone(state);
            let lt_edit = ltype.to_string();
            let card = CardView::new(
                mtm,
                layouts::template_name(ltype).to_string(),
                res,
                work,
                selected,
                Box::new(move || apply_template(&st_apply, &lt_apply)),
                Box::new(move || edit_template(&st_edit, &lt_edit)),
                badge,
            );
            tmpl_cards.push(Retained::into_super(card));
        }
        let tmpl_hdr = ui::label(mtm, "Templates", Some(15.0), true, false, None, None);
        st.sections.push((
            Retained::into_super(Retained::into_super(tmpl_hdr)),
            tmpl_cards,
        ));

        // Custom section
        let mut custom_cards: Vec<Retained<NSView>> = Vec::new();
        let customs = st.store.custom_layouts.clone();
        for c in &customs {
            let app_c = st.store.applied_from_custom(c);
            let res = st.store.resolve(&app_c);
            let selected =
                applied.layout_type == "custom" && applied.uuid.as_deref() == Some(c.uuid.as_str());
            let mut badges = Vec::new();
            if let Some(k) = st.store.hotkey_for(&c.uuid) {
                badges.push(format!("⌃⌥⌘{k}"));
            }
            let db = st.default_badge(None, Some(&c.uuid));
            if !db.is_empty() {
                badges.push(db);
            }
            let st_apply = Rc::clone(state);
            let u_apply = c.uuid.clone();
            let st_edit = Rc::clone(state);
            let u_edit = c.uuid.clone();
            let name = if c.name.is_empty() {
                "Custom".to_string()
            } else {
                c.name.clone()
            };
            let card = CardView::new(
                mtm,
                name,
                res,
                work,
                selected,
                Box::new(move || apply_custom(&st_apply, &u_apply)),
                Box::new(move || edit_custom(&st_edit, &u_edit)),
                badges.join(" · "),
            );
            custom_cards.push(Retained::into_super(card));
        }
        let empty_custom = custom_cards.is_empty();
        let custom_hdr = ui::label(mtm, "Custom", Some(15.0), true, false, None, None);
        st.sections.push((
            Retained::into_super(Retained::into_super(custom_hdr)),
            custom_cards,
        ));
        if empty_custom {
            let note = ui::label(
                mtm,
                "No custom layouts yet. Use “Create new layout” to design one.",
                None,
                false,
                true,
                None,
                None,
            );
            st.sections
                .push((Retained::into_super(Retained::into_super(note)), Vec::new()));
        }

        for (header, cards) in &st.sections {
            st.doc.addSubview(header);
            for c in cards {
                st.doc.addSubview(c);
            }
        }
        st.layout_cards();
    }
}

fn apply_layout(state: &Rc<RefCell<EditorState>>, applied: AppliedLayout) {
    {
        let mut st = state.borrow_mut();
        let mid = st.monitor.id.clone();
        let desk = st.desktop;
        st.store.set_applied(&mid, desk, applied);
        st.store.save_applied();
    }
    rebuild(state);
}

fn apply_template(state: &Rc<RefCell<EditorState>>, ltype: &str) {
    let applied = state.borrow().store.applied_from_template(ltype);
    apply_layout(state, applied);
}

fn apply_custom(state: &Rc<RefCell<EditorState>>, uuid: &str) {
    let applied = {
        let st = state.borrow();
        st.store
            .custom(uuid)
            .map(|c| st.store.applied_from_custom(c))
    };
    if let Some(a) = applied {
        apply_layout(state, a);
    }
}

fn edit_template(state: &Rc<RefCell<EditorState>>, ltype: &str) {
    let (mtm, t, h_def, v_def) = {
        let st = state.borrow();
        let Some(t) = st.store.template(ltype).cloned() else {
            return;
        };
        (
            st.mtm,
            t,
            st.is_default("horizontal", Some(ltype), None),
            st.is_default("vertical", Some(ltype), None),
        )
    };

    let mut rows: Vec<FormRow> = Vec::new();
    let mut count_ctrl = None;
    let mut spacing_switch = None;
    let mut spacing_ctrl = None;

    if ltype != "blank" {
        let c = NumberControl::new(mtm, t.zone_count, 1, layouts::MAX_ZONES);
        rows.push(FormRow::Labeled(
            "Number of zones".to_string(),
            Retained::into_super(c.view.clone()),
        ));
        count_ctrl = Some(c);
        if ltype != "focus" {
            let sw = ui::switch(mtm, t.show_spacing, None);
            rows.push(FormRow::Labeled(
                "Show space around zones".to_string(),
                Retained::into_super(Retained::into_super(sw.clone())),
            ));
            spacing_switch = Some(sw);
            let sp = NumberControl::new(mtm, t.spacing, 0, 200);
            rows.push(FormRow::Labeled(
                "Space around zones (pt)".to_string(),
                Retained::into_super(sp.view.clone()),
            ));
            spacing_ctrl = Some(sp);
        }
    }
    let sens_ctrl = NumberControl::new(mtm, t.sensitivity_radius, 0, 200);
    rows.push(FormRow::Labeled(
        "Highlight distance (pt)".to_string(),
        Retained::into_super(sens_ctrl.view.clone()),
    ));
    let h_check = ui::checkbox(mtm, "Default layout for horizontal displays", h_def, None);
    let v_check = ui::checkbox(mtm, "Default layout for vertical displays", v_def, None);
    rows.push(FormRow::Full(Retained::into_super(Retained::into_super(
        h_check.clone(),
    ))));
    rows.push(FormRow::Full(Retained::into_super(Retained::into_super(
        v_check.clone(),
    ))));

    let form_view = ui::form(mtm, &rows, 380.0);
    let buttons: Vec<&str> = if ltype != "blank" {
        vec!["Save", "Cancel", "Edit zones…"]
    } else {
        vec!["Save", "Cancel"]
    };
    let resp = ui::alert(
        mtm,
        &format!("Edit “{}”", layouts::template_name(ltype)),
        "Highlight distance is how close to a zone edge the pointer must be to highlight \
         neighbouring zones.",
        &buttons,
        None,
        Some(form_view.as_ref()),
    );
    if resp == 1 {
        return;
    }

    let needs_apply = {
        let mut st = state.borrow_mut();
        if let Some(tmpl) = st.store.template_mut(ltype) {
            if let Some(ref c) = count_ctrl {
                tmpl.zone_count = c.get();
            }
            if let (Some(sw), Some(sp)) = (&spacing_switch, &spacing_ctrl) {
                tmpl.show_spacing = ui::is_on_switch(sw);
                tmpl.spacing = sp.get();
            }
            tmpl.sensitivity_radius = sens_ctrl.get();
        }
        st.store.save_templates();
        st.save_defaults(
            ui::is_on_button(&h_check),
            ui::is_on_button(&v_check),
            Some(ltype),
            None,
        );
        let refreshed = st.store.applied_from_template(ltype);
        for a in &mut st.store.applied {
            if a.applied_layout.layout_type == ltype {
                a.applied_layout = refreshed.clone();
            }
        }
        st.store.save_applied();
        st.applied().layout_type != ltype
    };

    if resp == 2 {
        template_to_custom(state, ltype);
        return;
    }
    if needs_apply {
        apply_template(state, ltype);
    } else {
        rebuild(state);
    }
}

fn template_to_custom(state: &Rc<RefCell<EditorState>>, ltype: &str) {
    let custom = {
        let st = state.borrow();
        let Some(t) = st.store.template(ltype) else {
            return;
        };
        let work = Rect::new(0, 0, st.monitor.workarea.w, st.monitor.workarea.h);
        let uuid = config::new_uuid();
        let name = st.next_custom_name();
        if ltype == "focus" {
            let mut info =
                layouts::canvas_from_rects(&layouts::focus_rects(t.zone_count, work), work);
            info.sensitivity_radius = Some(t.sensitivity_radius);
            CustomLayout {
                uuid,
                name,
                content: CustomLayoutContent::Canvas(info),
            }
        } else {
            let Some(mut info) = layouts::template_grid(ltype, t.zone_count) else {
                return;
            };
            info.show_spacing = Some(t.show_spacing);
            info.spacing = Some(t.spacing);
            info.sensitivity_radius = Some(t.sensitivity_radius);
            CustomLayout {
                uuid,
                name,
                content: CustomLayoutContent::Grid(info),
            }
        }
    };
    open_zone_editor(state, custom, true);
}

fn edit_custom(state: &Rc<RefCell<EditorState>>, uuid: &str) {
    let (mtm, c, items, cur_key, h_def, v_def) = {
        let st = state.borrow();
        let Some(c) = st.store.custom(uuid).cloned() else {
            return;
        };
        let mut items = vec![("none".to_string(), "None".to_string())];
        for k in 0..10 {
            let mut text = format!("⌃⌥⌘{k}");
            if let Some(owner) = st.store.layout_for_hotkey(k)
                && owner != uuid
            {
                let oname = st
                    .store
                    .custom(owner)
                    .map(|oc| oc.name.as_str())
                    .unwrap_or("another layout");
                text.push_str(&format!("  (used by {oname})"));
            }
            items.push((k.to_string(), text));
        }
        let cur = st
            .store
            .hotkey_for(uuid)
            .map(|k| k.to_string())
            .unwrap_or_else(|| "none".to_string());
        (
            st.mtm,
            c,
            items,
            cur,
            st.is_default("horizontal", None, Some(uuid)),
            st.is_default("vertical", None, Some(uuid)),
        )
    };

    let name_field = ui::text_field(mtm, &c.name, 220.0);
    let mut rows: Vec<FormRow> = vec![FormRow::Labeled(
        "Name".to_string(),
        Retained::into_super(Retained::into_super(name_field.clone())),
    )];
    let mut spacing_switch = None;
    let mut spacing_ctrl = None;
    if let CustomLayoutContent::Grid(ref info) = c.content {
        let sw = ui::switch(mtm, info.show_spacing.unwrap_or(true), None);
        rows.push(FormRow::Labeled(
            "Show space around zones".to_string(),
            Retained::into_super(Retained::into_super(sw.clone())),
        ));
        spacing_switch = Some(sw);
        let sp = NumberControl::new(mtm, info.spacing.unwrap_or(16), 0, 200);
        rows.push(FormRow::Labeled(
            "Space around zones (pt)".to_string(),
            Retained::into_super(sp.view.clone()),
        ));
        spacing_ctrl = Some(sp);
    }
    let sens_ctrl = NumberControl::new(mtm, c.sensitivity_radius(), 0, 200);
    rows.push(FormRow::Labeled(
        "Highlight distance (pt)".to_string(),
        Retained::into_super(sens_ctrl.view.clone()),
    ));
    let key_popup = ui::popup(mtm, &items, Some(&cur_key), None);
    rows.push(FormRow::Labeled(
        "Layout shortcut".to_string(),
        Retained::into_super(Retained::into_super(Retained::into_super(
            key_popup.clone(),
        ))),
    ));
    let h_check = ui::checkbox(mtm, "Default layout for horizontal displays", h_def, None);
    let v_check = ui::checkbox(mtm, "Default layout for vertical displays", v_def, None);
    rows.push(FormRow::Full(Retained::into_super(Retained::into_super(
        h_check.clone(),
    ))));
    rows.push(FormRow::Full(Retained::into_super(Retained::into_super(
        v_check.clone(),
    ))));

    let form_view = ui::form(mtm, &rows, 380.0);
    let resp = ui::alert(
        mtm,
        &format!("Edit “{}”", c.name),
        "Press ⌃⌥⌘ + the shortcut number to switch to this layout.",
        &["Save", "Cancel", "Edit zones…", "Duplicate", "Delete"],
        None,
        Some(form_view.as_ref()),
    );
    if resp == 1 {
        return;
    }
    if resp == 4 {
        if ui::alert(
            mtm,
            &format!("Delete “{}”?", c.name),
            "Displays using this layout will fall back to the default layout.",
            &["Delete", "Cancel"],
            Some(NSAlertStyle::Warning),
            None,
        ) == 0
        {
            delete_custom(state, uuid);
        }
        rebuild(state);
        return;
    }

    let updated_custom = {
        let mut st = state.borrow_mut();
        let fallback_name = st.next_custom_name();
        let entered = name_field.stringValue().to_string();
        let entered = entered.trim();
        let Some(cmut) = st.store.custom_mut(uuid) else {
            return;
        };
        if !entered.is_empty() {
            cmut.name = entered.to_string();
        } else if cmut.name.is_empty() {
            cmut.name = fallback_name;
        }
        if let (CustomLayoutContent::Grid(g), Some(sw), Some(sp)) =
            (&mut cmut.content, &spacing_switch, &spacing_ctrl)
        {
            g.show_spacing = Some(ui::is_on_switch(sw));
            g.spacing = Some(sp.get());
        }
        cmut.set_sensitivity_radius(sens_ctrl.get());
        let cloned = cmut.clone();

        let kid = ui::popup_value(&key_popup);
        let key_opt = kid
            .as_deref()
            .filter(|&k| k != "none")
            .and_then(|k| k.parse::<i32>().ok());
        st.store.set_hotkey(uuid, key_opt);
        st.save_defaults(
            ui::is_on_button(&h_check),
            ui::is_on_button(&v_check),
            None,
            Some(uuid),
        );
        st.store.save_custom();
        st.store.save_hotkeys();
        let refreshed = st.store.applied_from_custom(&cloned);
        for a in &mut st.store.applied {
            if a.applied_layout.uuid.as_deref() == Some(uuid) {
                a.applied_layout = refreshed.clone();
            }
        }
        st.store.save_applied();
        if resp == 3 {
            let mut dup = cloned.clone();
            dup.uuid = config::new_uuid();
            let base = if cloned.name.is_empty() {
                "Custom"
            } else {
                &cloned.name
            };
            dup.name = format!("{base} (copy)");
            st.store.custom_layouts.push(dup);
            st.store.save_custom();
        }
        cloned
    };

    if resp == 2 {
        open_zone_editor(state, updated_custom, false);
        return;
    }
    rebuild(state);
}

fn delete_custom(state: &Rc<RefCell<EditorState>>, uuid: &str) {
    let mut st = state.borrow_mut();
    st.store.custom_layouts.retain(|c| c.uuid != uuid);
    st.store.set_hotkey(uuid, None);
    st.store
        .applied
        .retain(|a| a.applied_layout.uuid.as_deref() != Some(uuid));
    if st.store.default_layouts.horizontal.uuid.as_deref() == Some(uuid) {
        st.store.default_layouts.horizontal = config::default_layout_for_orient("horizontal");
    }
    if st.store.default_layouts.vertical.uuid.as_deref() == Some(uuid) {
        st.store.default_layouts.vertical = config::default_layout_for_orient("vertical");
    }
    st.store.save_all();
}

fn create_layout(state: &Rc<RefCell<EditorState>>) {
    let (mtm, default_name, work) = {
        let st = state.borrow();
        (
            st.mtm,
            st.next_custom_name(),
            Rect::new(0, 0, st.monitor.workarea.w, st.monitor.workarea.h),
        )
    };

    let name_field = ui::text_field(mtm, &default_name, 220.0);
    let grid_radio = ui::radio(mtm, "Grid", true, None);
    let canvas_radio = ui::radio(mtm, "Canvas", false, None);
    // Ensure mutual exclusivity explicitly across grid cells.
    let cr_clone = canvas_radio.clone();
    ui::connect(&*grid_radio, mtm, move |_| {
        cr_clone.setState(NSControlStateValueOff);
    });
    let gr_clone = grid_radio.clone();
    ui::connect(&*canvas_radio, mtm, move |_| {
        gr_clone.setState(NSControlStateValueOff);
    });

    let grid_desc = ui::label(
        mtm,
        "     Zones are split and merged on a grid; they never overlap.",
        Some(11.0),
        false,
        true,
        None,
        None,
    );
    let canvas_desc = ui::label(
        mtm,
        "     Zones are free-form rectangles that can overlap.",
        Some(11.0),
        false,
        true,
        None,
        None,
    );
    let rows = vec![
        FormRow::Labeled(
            "Name".to_string(),
            Retained::into_super(Retained::into_super(name_field.clone())),
        ),
        FormRow::Full(Retained::into_super(Retained::into_super(
            grid_radio.clone(),
        ))),
        FormRow::Full(Retained::into_super(Retained::into_super(grid_desc))),
        FormRow::Full(Retained::into_super(Retained::into_super(
            canvas_radio.clone(),
        ))),
        FormRow::Full(Retained::into_super(Retained::into_super(canvas_desc))),
    ];
    let form_view = ui::form(mtm, &rows, 380.0);
    if ui::alert(
        mtm,
        "Create new layout",
        "",
        &["Create", "Cancel"],
        None,
        Some(form_view.as_ref()),
    ) != 0
    {
        return;
    }

    let entered = name_field.stringValue().to_string();
    let nm = if entered.trim().is_empty() {
        default_name
    } else {
        entered.trim().to_string()
    };
    let uuid = config::new_uuid();
    let custom = if ui::is_on_button(&grid_radio) {
        let mut info = layouts::template_grid("columns", 2).unwrap();
        info.show_spacing = Some(true);
        info.spacing = Some(16);
        info.sensitivity_radius = Some(20);
        CustomLayout {
            uuid,
            name: nm,
            content: CustomLayoutContent::Grid(info),
        }
    } else {
        CustomLayout {
            uuid,
            name: nm,
            content: CustomLayoutContent::Canvas(CanvasInfo {
                ref_width: work.w,
                ref_height: work.h,
                zones: Vec::new(),
                sensitivity_radius: Some(20),
            }),
        }
    };
    open_zone_editor(state, custom, true);
}

fn open_zone_editor(state: &Rc<RefCell<EditorState>>, custom: CustomLayout, is_new: bool) {
    let (mtm, monitor, window) = {
        let st = state.borrow();
        (st.mtm, st.monitor.clone(), st.window.clone())
    };
    window.orderOut(None);

    let init_name = custom.name.clone();
    let init_content = custom.content.clone();
    let mut custom = custom;
    let state_done = Rc::clone(state);
    let win_done = window.clone();
    let on_done = move |result: Option<EditorResult>| {
        {
            state_done.borrow_mut().zone_editor = None;
        }
        win_done.makeKeyAndOrderFront(None);
        let Some(result) = result else {
            rebuild(&state_done);
            return;
        };
        match (&mut custom.content, result) {
            (CustomLayoutContent::Grid(info), EditorResult::Grid(res)) => {
                info.rows = res.rows;
                info.columns = res.columns;
                info.rows_percentage = res.rows_percentage;
                info.columns_percentage = res.columns_percentage;
                info.cell_child_map = res.cell_child_map;
            }
            (CustomLayoutContent::Canvas(info), EditorResult::Canvas(res)) => {
                info.ref_width = res.ref_width;
                info.ref_height = res.ref_height;
                info.zones = res.zones;
            }
            _ => {}
        }
        let uuid = custom.uuid.clone();
        {
            let mut st = state_done.borrow_mut();
            if is_new {
                st.store.custom_layouts.push(custom);
            } else if let Some(existing) = st.store.custom_mut(&uuid) {
                *existing = custom;
            }
            st.store.save_custom();
        }
        apply_custom(&state_done, &uuid);
    };

    let editor = match &init_content {
        CustomLayoutContent::Grid(info) => {
            let sp = if info.show_spacing.unwrap_or(false) {
                info.spacing.unwrap_or(0)
            } else {
                0
            };
            ZoneEditor::new_grid(mtm, monitor, &init_name, info.clone(), sp, on_done)
        }
        CustomLayoutContent::Canvas(info) => {
            ZoneEditor::new_canvas(mtm, monitor, &init_name, info, on_done)
        }
    };
    editor.present();
    state.borrow_mut().zone_editor = Some(editor);
}

fn import_layouts(state: &Rc<RefCell<EditorState>>) {
    let mtm = state.borrow().mtm;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setTitle(Some(&NSString::from_str("Import layouts")));
    panel.setPrompt(Some(&NSString::from_str("Import")));
    let json_ext = NSString::from_str("json");
    let types = NSArray::from_slice(&[&*json_ext]);
    #[allow(deprecated)]
    panel.setAllowedFileTypes(Some(&types));
    if panel.runModal() != NSModalResponseOK {
        return;
    }
    let Some(url) = panel.URL() else {
        return;
    };
    let Some(path_ns) = url.path() else {
        return;
    };
    let path_str = path_ns.to_string();

    let msg = match fs::read_to_string(&path_str) {
        Err(e) => format!("Could not import: {e}"),
        Ok(raw) => {
            let trimmed = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
            match serde_json::from_str::<Value>(trimmed) {
                Err(e) => format!("Could not import: {e}"),
                Ok(data) => {
                    let items = data
                        .get("custom-layouts")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let mut st = state.borrow_mut();
                    let mut existing: HashSet<String> = st
                        .store
                        .custom_layouts
                        .iter()
                        .map(|c| c.uuid.clone())
                        .collect();
                    let mut added = 0usize;
                    for mut item in items {
                        let Some(obj) = item.as_object_mut() else {
                            continue;
                        };
                        let ok_type = matches!(
                            obj.get("type").and_then(|v| v.as_str()),
                            Some("grid" | "canvas")
                        );
                        if !ok_type || !obj.contains_key("info") {
                            continue;
                        }
                        let need_uuid = !matches!(
                            obj.get("uuid").and_then(|v| v.as_str()),
                            Some(u) if !u.is_empty() && !existing.contains(u)
                        );
                        if need_uuid {
                            obj.insert("uuid".to_string(), Value::String(config::new_uuid()));
                        }
                        if !obj.contains_key("name")
                            || obj
                                .get("name")
                                .and_then(|v| v.as_str())
                                .map(|s| s.is_empty())
                                .unwrap_or(true)
                        {
                            let nm = st.next_custom_name();
                            obj.insert("name".to_string(), Value::String(nm));
                        }
                        if let Ok(parsed) = serde_json::from_value::<CustomLayout>(item) {
                            existing.insert(parsed.uuid.clone());
                            st.store.custom_layouts.push(parsed);
                            added += 1;
                        }
                    }
                    st.store.save_custom();
                    format!(
                        "Imported {added} layout{}.",
                        if added == 1 { "" } else { "s" }
                    )
                }
            }
        }
    };
    ui::alert(mtm, &msg, "", &["OK"], None, None);
    rebuild(state);
}

pub struct EditorWindow {
    pub window: Retained<NSWindow>,
    #[allow(dead_code)]
    state: Rc<RefCell<EditorState>>,
}

impl EditorWindow {
    pub fn new(mtm: MainThreadMarker, monitor_id: Option<&str>) -> Self {
        let settings = config::load_settings();
        let store = Store::new();
        let desktop = current_desktop();
        let mut monitors = list_monitors(mtm);
        if settings.span_zones_across_monitors && monitors.len() > 1 {
            monitors = vec![spanning_monitor(&monitors)];
        }
        let monitor = monitor_id
            .and_then(|mid| monitors.iter().find(|m| m.id == mid))
            .or_else(|| monitors.iter().find(|m| m.primary))
            .or_else(|| monitors.first())
            .cloned()
            .unwrap_or_else(|| Monitor {
                index: 0,
                id: "Display 1".to_string(),
                name: "1: Display 1 (main)".to_string(),
                geometry: Rect::new(0, 0, 1440, 900),
                workarea: Rect::new(0, 25, 1440, 875),
                scale: 1,
                primary: true,
            });

        let w = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc::<NSWindow>(),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(980.0, 760.0)),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        w.setTitle(&NSString::from_str(&format!("{APP_NAME} Layout")));
        w.setSubtitle(&NSString::from_str(&format!("Desktop {}", desktop + 1)));
        unsafe {
            w.setReleasedWhenClosed(false);
        }
        w.setContentMinSize(NSSize::new(CARD_W * 2.0 + GAP + MARGIN * 2.0, 420.0));

        let monitor_bar = NSSegmentedControl::new(mtm);
        let doc = FlippedView::new_with_frame(
            mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0)),
        );
        let scroll = NSScrollView::initWithFrame(
            mtm.alloc::<NSScrollView>(),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0)),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        scroll.setAutohidesScrollers(true);
        scroll.setDocumentView(Some(&doc));

        let state = Rc::new(RefCell::new(EditorState {
            mtm,
            settings,
            store,
            desktop,
            monitors,
            monitor,
            zone_editor: None,
            window: w.clone(),
            monitor_bar: monitor_bar.clone(),
            scroll: scroll.clone(),
            doc,
            sections: Vec::new(),
        }));

        let st_resize = Rc::clone(&state);
        let del = ResizeDelegate::new(mtm, move || {
            st_resize.borrow().layout_cards();
        });
        let proto: &ProtocolObject<dyn NSWindowDelegate> = ProtocolObject::from_ref(&*del);
        w.setDelegate(Some(proto));
        ui::keep_alive(Retained::into_super(del));

        let st_mb = Rc::clone(&state);
        let mb_clone = monitor_bar.clone();
        ui::connect(&*monitor_bar, mtm, move |_| {
            let idx = mb_clone.selectedSegment();
            if idx >= 0 {
                let changed = {
                    let mut st = st_mb.borrow_mut();
                    if let Some(m) = st.monitors.get(idx as usize).cloned() {
                        st.monitor = m;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    rebuild(&st_mb);
                }
            }
        });

        let st_imp = Rc::clone(&state);
        let imp = ui::icon_button(
            mtm,
            "square.and.arrow.down",
            "Import FancyZones / foenixZones custom-layouts.json",
            move || import_layouts(&st_imp),
        );
        let gear = ui::icon_button(mtm, "gearshape", "Settings", || {
            launcher::launch_settings();
        });
        let st_create = Rc::clone(&state);
        let create = ui::button(
            mtm,
            "+  Create new layout",
            Some(Box::new(move || create_layout(&st_create))),
            true,
            false,
        );

        if let Some(root) = w.contentView() {
            for v in [
                monitor_bar.as_ref(),
                imp.as_ref(),
                gear.as_ref(),
                create.as_ref(),
                scroll.as_ref(),
            ] {
                ui::no_autoresize(v);
                root.addSubview(v);
            }
            ui::activate(&[
                monitor_bar
                    .topAnchor()
                    .constraintEqualToAnchor_constant(&root.topAnchor(), 12.0),
                monitor_bar
                    .centerXAnchor()
                    .constraintEqualToAnchor(&root.centerXAnchor()),
                gear.trailingAnchor()
                    .constraintEqualToAnchor_constant(&root.trailingAnchor(), -16.0),
                gear.centerYAnchor()
                    .constraintEqualToAnchor(&monitor_bar.centerYAnchor()),
                imp.trailingAnchor()
                    .constraintEqualToAnchor_constant(&gear.leadingAnchor(), -12.0),
                imp.centerYAnchor()
                    .constraintEqualToAnchor(&monitor_bar.centerYAnchor()),
                scroll
                    .topAnchor()
                    .constraintEqualToAnchor_constant(&monitor_bar.bottomAnchor(), 8.0),
                scroll
                    .leadingAnchor()
                    .constraintEqualToAnchor(&root.leadingAnchor()),
                scroll
                    .trailingAnchor()
                    .constraintEqualToAnchor(&root.trailingAnchor()),
                scroll
                    .bottomAnchor()
                    .constraintEqualToAnchor_constant(&create.topAnchor(), -12.0),
                create
                    .trailingAnchor()
                    .constraintEqualToAnchor_constant(&root.trailingAnchor(), -20.0),
                create
                    .bottomAnchor()
                    .constraintEqualToAnchor_constant(&root.bottomAnchor(), -16.0),
            ]);
        }

        w.layoutIfNeeded();
        rebuild(&state);
        w.center();

        Self { window: w, state }
    }
}

pub fn run_editor(args: &[String]) -> i32 {
    let mut monitor_id: Option<String> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--monitor" {
            monitor_id = iter.next().cloned();
        } else if let Some(val) = arg.strip_prefix("--monitor=") {
            monitor_id = Some(val.to_string());
        }
    }
    let mtm = MainThreadMarker::new().expect("Editor must run on the main thread");
    let app = ui::make_app(mtm, true);
    ui::quit_on_last_window(&app, mtm);
    let win = EditorWindow::new(mtm, monitor_id.as_deref());
    win.window.makeKeyAndOrderFront(None);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    app.run();
    0
}
