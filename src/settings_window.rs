//! foenixZones settings window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::process::Command;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DeclaredClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSBackingStoreType, NSBorderType, NSButton, NSColor,
    NSColorSpace, NSColorWell, NSControl, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType,
    NSFont, NSSlider, NSStackView, NSText, NSTextDelegate, NSTextView, NSTextViewDelegate, NSView,
    NSWindow, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSEdgeInsets, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};

use crate::config::{self, Settings};
use crate::draw::parse_color;
use crate::keys;
use crate::launcher;
use crate::macos;
use crate::ui::{self, FlippedView};
use crate::wm::is_trusted;
use crate::{APP_NAME, VERSION};

const PAGE_WIDTH: f64 = 640.0;
const TEXT_WIDTH: f64 = 400.0;
const PRIVACY_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

struct ShortcutState {
    accel: String,
    monitor: Option<Retained<AnyObject>>,
    on_change: Box<dyn FnMut(String)>,
}

/// Button that captures a keyboard shortcut.
struct ShortcutButton {
    view: Retained<NSButton>,
}

impl ShortcutButton {
    fn new<F: FnMut(String) + 'static>(mtm: MainThreadMarker, accel: &str, on_change: F) -> Self {
        let state = Rc::new(RefCell::new(ShortcutState {
            accel: accel.to_string(),
            monitor: None,
            on_change: Box::new(on_change),
        }));

        let view = ui::button(mtm, &keys::accel_label(accel), None, false, false);
        ui::no_autoresize(&view);
        ui::activate(&[view
            .widthAnchor()
            .constraintGreaterThanOrEqualToConstant(120.0)]);

        let btn_clone = view.clone();
        let st_clone = Rc::clone(&state);
        ui::connect(&*view, mtm, move |_| {
            let active = st_clone.borrow().monitor.is_some();
            if active {
                stop_capture(&st_clone, &btn_clone);
                return;
            }
            btn_clone.setTitle(&NSString::from_str("Type shortcut… (⌫ clears)"));
            let mask = NSEventMask::KeyDown | NSEventMask::LeftMouseDown;
            let st_ev = Rc::clone(&st_clone);
            let btn_ev = btn_clone.clone();
            let block = RcBlock::new(move |ev_ptr: NonNull<NSEvent>| -> *mut NSEvent {
                let e = unsafe { ev_ptr.as_ref() };
                if e.r#type() == NSEventType::LeftMouseDown {
                    stop_capture(&st_ev, &btn_ev);
                    return ev_ptr.as_ptr();
                }
                let code = e.keyCode();
                let flags = e.modifierFlags();
                let mut mods = 0u8;
                if flags.contains(NSEventModifierFlags::Shift) {
                    mods |= keys::MOD_SHIFT;
                }
                if flags.contains(NSEventModifierFlags::Control) {
                    mods |= keys::MOD_CONTROL;
                }
                if flags.contains(NSEventModifierFlags::Option) {
                    mods |= keys::MOD_ALT;
                }
                if flags.contains(NSEventModifierFlags::Command) {
                    mods |= keys::MOD_SUPER;
                }
                let name = keys::keycode_name(code).unwrap_or("");
                if name == "Escape" && mods == 0 {
                    stop_capture(&st_ev, &btn_ev);
                    return std::ptr::null_mut();
                }
                let new_accel = if matches!(name, "BackSpace" | "Delete") && mods == 0 {
                    String::new()
                } else if !name.is_empty() && !keys::is_modifier_name(name) {
                    keys::accel_name(code, mods)
                } else {
                    return std::ptr::null_mut();
                };
                st_ev.borrow_mut().accel = new_accel.clone();
                stop_capture(&st_ev, &btn_ev);
                (st_ev.borrow_mut().on_change)(new_accel);
                std::ptr::null_mut()
            });
            let mon =
                unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) };
            st_clone.borrow_mut().monitor = mon;
        });

        Self { view }
    }
}

fn stop_capture(state: &Rc<RefCell<ShortcutState>>, btn: &NSButton) {
    let (mon, accel) = {
        let mut st = state.borrow_mut();
        (st.monitor.take(), st.accel.clone())
    };
    if let Some(m) = mon {
        unsafe {
            NSEvent::removeMonitor(&m);
        }
    }
    btn.setTitle(&NSString::from_str(&keys::accel_label(&accel)));
}

struct TextDelegateIvars {
    cb: RefCell<Box<dyn FnMut(String)>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TextDelegateIvars]
    struct TextDelegate;

    unsafe impl NSObjectProtocol for TextDelegate {}

    unsafe impl NSTextDelegate for TextDelegate {
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, note: &NSNotification) {
            if let Some(obj) = note.object()
                && let Ok(tv) = obj.downcast::<NSText>()
            {
                let s = tv.string().to_string();
                if let Ok(mut cb) = self.ivars().cb.try_borrow_mut() {
                    cb(s);
                }
            }
        }
    }

    unsafe impl NSTextViewDelegate for TextDelegate {}
);

impl TextDelegate {
    fn new<F: FnMut(String) + 'static>(mtm: MainThreadMarker, cb: F) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(TextDelegateIvars {
            cb: RefCell::new(Box::new(cb)),
        });
        unsafe { msg_send![super(this), init] }
    }
}

enum DependentWidget {
    Control(Retained<NSControl>),
    TextView(Retained<NSTextView>),
}

struct SettingsState {
    s: Settings,
    dependent: Vec<DependentWidget>,
    color_controls: Vec<Retained<NSColorWell>>,
}

impl SettingsState {
    fn update_sensitivity(&self) {
        let enabled = self.s.enabled;
        for w in &self.dependent {
            match w {
                DependentWidget::Control(c) => c.setEnabled(enabled),
                DependentWidget::TextView(tv) => tv.setEditable(enabled),
            }
        }
        let custom_colors = enabled && !self.s.use_system_theme;
        for cw in &self.color_controls {
            cw.setEnabled(custom_colors);
        }
    }

    fn mutate<F: FnOnce(&mut Settings)>(&mut self, f: F) {
        let before = self.s.clone();
        f(&mut self.s);
        if self.s != before {
            config::save_settings(&self.s);
            if self.s.enabled != before.enabled
                || self.s.use_system_theme != before.use_system_theme
            {
                self.update_sensitivity();
            }
        }
    }
}

pub struct SettingsWindow {
    pub window: Retained<NSWindow>,
}

impl SettingsWindow {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let state = Rc::new(RefCell::new(SettingsState {
            s: config::load_settings(),
            dependent: Vec::new(),
            color_controls: Vec::new(),
        }));

        let w = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc::<NSWindow>(),
                NSRect::new(
                    NSPoint::new(0.0, 0.0),
                    NSSize::new(PAGE_WIDTH + 80.0, 860.0),
                ),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        w.setTitle(&NSString::from_str(&format!("{APP_NAME} Settings")));
        w.setSubtitle(&NSString::from_str(&format!("Version {VERSION}")));
        unsafe {
            w.setReleasedWhenClosed(false);
        }
        w.setContentMinSize(NSSize::new(PAGE_WIDTH + 40.0, 400.0));

        let page = ui::vstack(mtm, &[], 8.0, None);
        page.setEdgeInsets(NSEdgeInsets {
            top: 28.0,
            left: 0.0,
            bottom: 28.0,
            right: 0.0,
        });
        let doc = FlippedView::new_with_frame(
            mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0)),
        );
        ui::no_autoresize(&page);
        doc.addSubview(&page);
        ui::activate(&[
            page.topAnchor().constraintEqualToAnchor(&doc.topAnchor()),
            page.bottomAnchor()
                .constraintEqualToAnchor(&doc.bottomAnchor()),
            page.centerXAnchor()
                .constraintEqualToAnchor(&doc.centerXAnchor()),
            page.widthAnchor().constraintEqualToConstant(PAGE_WIDTH),
        ]);
        w.setContentView(Some(&ui::scrolling(mtm, &doc)));

        build_page(mtm, &page, &state);
        state.borrow().update_sensitivity();
        w.center();

        Self { window: w }
    }
}

fn add_group(
    mtm: MainThreadMarker,
    page: &NSStackView,
    title: Option<&str>,
) -> Retained<NSStackView> {
    if let Some(t) = title {
        let lbl = ui::label(mtm, t, Some(14.0), true, false, None, None);
        page.addArrangedSubview(&lbl);
        page.setCustomSpacing_afterView(6.0, &lbl);
    }
    let rows = ui::vstack(mtm, &[], 10.0, None);
    let box_view = ui::card(mtm, &rows, 14.0);
    ui::no_autoresize(&box_view);
    page.addArrangedSubview(&box_view);
    ui::activate(&[box_view.widthAnchor().constraintEqualToConstant(PAGE_WIDTH)]);
    let arranged = page.arrangedSubviews();
    if title.is_some() && arranged.len() > 1 {
        let prev = arranged.objectAtIndex(arranged.len() - 2);
        page.setCustomSpacing_afterView(6.0, &prev);
    }
    page.setCustomSpacing_afterView(18.0, &box_view);
    rows
}

fn add_row(
    mtm: MainThreadMarker,
    group: &NSStackView,
    title: &str,
    subtitle: Option<&str>,
    widget: &NSView,
    dependent_control: Option<Retained<NSControl>>,
    state: &Rc<RefCell<SettingsState>>,
) {
    let title_lbl = ui::label(mtm, title, None, false, false, Some(TEXT_WIDTH), None);
    let texts = ui::vstack(mtm, &[title_lbl.as_ref()], 2.0, None);
    if let Some(sub) = subtitle {
        let sub_lbl = ui::label(mtm, sub, Some(11.0), false, true, Some(TEXT_WIDTH), None);
        texts.addArrangedSubview(&sub_lbl);
    }
    ui::no_autoresize(&texts);
    ui::activate(&[texts.widthAnchor().constraintEqualToConstant(TEXT_WIDTH)]);

    let spacer = NSView::new(mtm);
    spacer.setContentHuggingPriority_forOrientation(
        1.0,
        objc2_app_kit::NSLayoutConstraintOrientation::Horizontal,
    );
    let row = ui::hstack(mtm, &[texts.as_ref(), spacer.as_ref(), widget], 12.0, None);
    ui::no_autoresize(&row);
    if !group.arrangedSubviews().is_empty() {
        let sep = ui::separator(mtm);
        group.addArrangedSubview(&sep);
        ui::no_autoresize(&sep);
        ui::activate(&[sep
            .widthAnchor()
            .constraintEqualToConstant(PAGE_WIDTH - 28.0)]);
    }
    group.addArrangedSubview(&row);
    ui::activate(&[row
        .widthAnchor()
        .constraintEqualToConstant(PAGE_WIDTH - 28.0)]);
    if let Some(ctrl) = dependent_control {
        state
            .borrow_mut()
            .dependent
            .push(DependentWidget::Control(ctrl));
    }
}

#[allow(clippy::too_many_arguments)]
fn switch_row<G, S>(
    mtm: MainThreadMarker,
    group: &NSStackView,
    state: &Rc<RefCell<SettingsState>>,
    title: &str,
    subtitle: Option<&str>,
    dependent: bool,
    get: G,
    set: S,
) where
    G: Fn(&Settings) -> bool,
    S: Fn(&mut Settings, bool) + 'static,
{
    let initial = get(&state.borrow().s);
    let st = Rc::clone(state);
    let sw = ui::switch(
        mtm,
        initial,
        Some(Box::new(move |on| {
            st.borrow_mut().mutate(|s| set(s, on));
        })),
    );
    let dep = if dependent {
        Some(Retained::into_super(sw.clone()))
    } else {
        None
    };
    add_row(mtm, group, title, subtitle, sw.as_ref(), dep, state);
}

fn color_row<G, S>(
    mtm: MainThreadMarker,
    group: &NSStackView,
    state: &Rc<RefCell<SettingsState>>,
    title: &str,
    get: G,
    set: S,
) where
    G: Fn(&Settings) -> &str,
    S: Fn(&mut Settings, String) + 'static,
{
    let well = NSColorWell::initWithFrame(
        mtm.alloc::<NSColorWell>(),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(44.0, 24.0)),
    );
    let (r, g, b) = parse_color(get(&state.borrow().s), (0.0, 0.0, 0.0));
    well.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0));
    let well_clone = well.clone();
    let st = Rc::clone(state);
    ui::connect(&*well, mtm, move |_| {
        let hex = rgb_hex(&well_clone.color());
        st.borrow_mut().mutate(|s| set(s, hex));
    });
    ui::no_autoresize(&well);
    ui::activate(&[
        well.widthAnchor().constraintEqualToConstant(44.0),
        well.heightAnchor().constraintEqualToConstant(24.0),
    ]);
    state.borrow_mut().color_controls.push(well.clone());
    add_row(mtm, group, title, None, well.as_ref(), None, state);
}

fn shortcut_row<G, S>(
    mtm: MainThreadMarker,
    group: &NSStackView,
    state: &Rc<RefCell<SettingsState>>,
    title: &str,
    subtitle: Option<&str>,
    get: G,
    set: S,
) where
    G: Fn(&Settings) -> &str,
    S: Fn(&mut Settings, String) + 'static,
{
    let initial = get(&state.borrow().s).to_string();
    let st = Rc::clone(state);
    let btn = ShortcutButton::new(mtm, &initial, move |accel| {
        st.borrow_mut().mutate(|s| set(s, accel));
    });
    let dep: Retained<NSControl> = Retained::into_super(btn.view.clone());
    add_row(
        mtm,
        group,
        title,
        subtitle,
        btn.view.as_ref(),
        Some(dep),
        state,
    );
}

fn build_page(mtm: MainThreadMarker, page: &NSStackView, state: &Rc<RefCell<SettingsState>>) {
    page.addArrangedSubview(&ui::label(
        mtm,
        APP_NAME,
        Some(26.0),
        true,
        false,
        None,
        None,
    ));
    page.addArrangedSubview(&ui::label(
        mtm,
        "Create window layouts to help make multi-tasking easy. Drag a window while holding Shift \
         (configurable) to snap it into a zone.",
        None,
        false,
        true,
        Some(PAGE_WIDTH),
        None,
    ));

    // Top group
    let g = add_group(mtm, page, None);
    switch_row(
        mtm,
        &g,
        state,
        &format!("Enable {APP_NAME}"),
        None,
        false,
        |s| s.enabled,
        |s, v| s.enabled = v,
    );
    let trusted = is_trusted(false);
    let priv_btn = ui::button(
        mtm,
        "Open Privacy Settings",
        Some(Box::new(|| {
            let _ = Command::new("open").arg(PRIVACY_URL).spawn();
        })),
        false,
        false,
    );
    add_row(
        mtm,
        &g,
        "Accessibility access",
        Some(if trusted {
            "Granted"
        } else {
            "Required to move windows. Add the app that runs foenixZones (e.g. Terminal or \
             foenixZones.app) in Privacy & Security > Accessibility."
        }),
        priv_btn.as_ref(),
        None,
        state,
    );

    // Editor
    let g = add_group(mtm, page, Some("Editor"));
    let launch_btn = ui::button(
        mtm,
        "Launch layout editor",
        Some(Box::new(|| {
            launcher::launch_editor(None);
        })),
        false,
        false,
    );
    let launch_dep: Retained<NSControl> = Retained::into_super(launch_btn.clone());
    add_row(
        mtm,
        &g,
        "Launch layout editor",
        Some("Set zone layouts for each monitor"),
        launch_btn.as_ref(),
        Some(launch_dep),
        state,
    );
    shortcut_row(
        mtm,
        &g,
        state,
        "Activation shortcut",
        Some("Customize the shortcut to open the editor"),
        |s| &s.editor_hotkey,
        |s, v| s.editor_hotkey = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Open the editor on the display where the mouse is",
        Some("Otherwise the display of the active window is used"),
        true,
        |s| s.use_cursor_monitor_for_editor,
        |s, v| s.use_cursor_monitor_for_editor = v,
    );

    // Zones
    let g = add_group(mtm, page, Some("Zones"));
    switch_row(
        mtm,
        &g,
        state,
        "Hold a key to activate zones while dragging a window",
        Some("When off, zones appear whenever a window is dragged"),
        true,
        |s| s.shift_drag,
        |s, v| s.shift_drag = v,
    );
    let act_items: Vec<(String, String)> = [
        ("shift", "Shift ⇧"),
        ("ctrl", "Control ⌃ (span zones with Option)"),
        ("alt", "Option ⌥"),
        ("cmd", "Command ⌘"),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    let act_sel = state.borrow().s.activation_key.clone();
    let st_act = Rc::clone(state);
    let act_pop = ui::popup(
        mtm,
        &act_items,
        Some(&act_sel),
        Some(Box::new(move |v| {
            st_act.borrow_mut().mutate(|s| s.activation_key = v);
        })),
    );
    let act_dep: Retained<NSControl> = Retained::into_super(Retained::into_super(act_pop.clone()));
    add_row(
        mtm,
        &g,
        "Zone activation key",
        None,
        act_pop.as_ref(),
        Some(act_dep),
        state,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Use a non-primary mouse button to toggle zone activation",
        None,
        true,
        |s| s.mouse_switch,
        |s, v| s.mouse_switch = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Use middle-click to toggle multiple zones spanning",
        Some("Otherwise hold Control while dragging to span multiple zones"),
        true,
        |s| s.mouse_middle_click_spanning,
        |s, v| s.mouse_middle_click_spanning = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Show zones on all displays while dragging a window",
        None,
        true,
        |s| s.show_on_all_monitors,
        |s, v| s.show_on_all_monitors = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Allow zones to span across displays",
        Some("All displays are treated as one surface; set the layout again after changing this"),
        true,
        |s| s.span_zones_across_monitors,
        |s, v| s.span_zones_across_monitors = v,
    );
    let ov_items: Vec<(String, String)> = [
        "Activate the smallest zone by area",
        "Activate the largest zone by area",
        "Split the overlapped area into multiple activation targets",
        "Activate the zone whose center is closest to the cursor",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, t)| (i.to_string(), t.to_string()))
    .collect();
    let ov_sel = state.borrow().s.overlapping_zones_algorithm.to_string();
    let st_ov = Rc::clone(state);
    let ov_pop = ui::popup(
        mtm,
        &ov_items,
        Some(&ov_sel),
        Some(Box::new(move |v| {
            if let Ok(n) = v.parse::<i32>() {
                st_ov
                    .borrow_mut()
                    .mutate(|s| s.overlapping_zones_algorithm = n);
            }
        })),
    );
    let ov_dep: Retained<NSControl> = Retained::into_super(Retained::into_super(ov_pop.clone()));
    add_row(
        mtm,
        &g,
        "When multiple zones overlap",
        None,
        ov_pop.as_ref(),
        Some(ov_dep),
        state,
    );

    // Zone appearance
    let g = add_group(mtm, page, Some("Zone appearance"));
    switch_row(
        mtm,
        &g,
        state,
        "Use the system accent and appearance colors",
        Some("Turn off to pick custom colors below"),
        true,
        |s| s.use_system_theme,
        |s, v| s.use_system_theme = v,
    );
    color_row(
        mtm,
        &g,
        state,
        "Highlight color",
        |s| &s.zone_highlight_color,
        |s, v| s.zone_highlight_color = v,
    );
    color_row(
        mtm,
        &g,
        state,
        "Inactive color",
        |s| &s.zone_color,
        |s, v| s.zone_color = v,
    );
    color_row(
        mtm,
        &g,
        state,
        "Border color",
        |s| &s.zone_border_color,
        |s, v| s.zone_border_color = v,
    );
    color_row(
        mtm,
        &g,
        state,
        "Number color",
        |s| &s.zone_number_color,
        |s, v| s.zone_number_color = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Show zone number",
        None,
        true,
        |s| s.show_zone_number,
        |s, v| s.show_zone_number = v,
    );
    let op_val = state.borrow().s.highlight_opacity;
    let slider = unsafe {
        NSSlider::sliderWithValue_minValue_maxValue_target_action(
            op_val as f64,
            0.0,
            100.0,
            None,
            None,
            mtm,
        )
    };
    let val_lbl = ui::label(mtm, &format!("{op_val}%"), None, false, true, None, None);
    let slider_clone = slider.clone();
    let val_lbl_clone = val_lbl.clone();
    let st_op = Rc::clone(state);
    ui::connect(&*slider, mtm, move |_| {
        let v = slider_clone.integerValue() as i32;
        val_lbl_clone.setStringValue(&NSString::from_str(&format!("{v}%")));
        st_op.borrow_mut().mutate(|s| s.highlight_opacity = v);
    });
    ui::no_autoresize(&slider);
    ui::activate(&[slider.widthAnchor().constraintEqualToConstant(180.0)]);
    let slider_dep: Retained<NSControl> = Retained::into_super(slider.clone());
    state
        .borrow_mut()
        .dependent
        .push(DependentWidget::Control(slider_dep));
    let op_row = ui::hstack(mtm, &[val_lbl.as_ref(), slider.as_ref()], 8.0, None);
    add_row(mtm, &g, "Opacity", None, op_row.as_ref(), None, state);

    // Window behavior
    let g = add_group(mtm, page, Some("Window behavior"));
    switch_row(
        mtm,
        &g,
        state,
        "Keep windows in their zones when the screen resolution or work area changes",
        None,
        true,
        |s| s.display_or_workarea_change_move_windows,
        |s, v| s.display_or_workarea_change_move_windows = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "During zone layout changes, windows assigned to a zone will match new size/positions",
        None,
        true,
        |s| s.zone_set_change_move_windows,
        |s, v| s.zone_set_change_move_windows = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Move newly created windows to their last known zone",
        None,
        true,
        |s| s.app_last_zone_move_windows,
        |s, v| s.app_last_zone_move_windows = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Move newly created windows to the current active display",
        None,
        true,
        |s| s.open_window_on_active_monitor,
        |s, v| s.open_window_on_active_monitor = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Restore the original size of windows when unsnapping",
        None,
        true,
        |s| s.restore_size,
        |s, v| s.restore_size = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Allow child windows (dialogs, panels) snapping",
        None,
        true,
        |s| s.allow_child_windows_snapping,
        |s, v| s.allow_child_windows_snapping = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        &format!("Turn off macOS window tiling while {APP_NAME} runs"),
        Some(&format!(
            "Stops macOS tiling windows dragged to a screen edge (Desktop & Dock > Windows); \
             restored when {APP_NAME} quits"
        )),
        true,
        |s| s.disable_macos_edge_tiling,
        |s, v| s.disable_macos_edge_tiling = v,
    );

    // Keyboard snapping
    let g = add_group(mtm, page, Some("Keyboard snapping"));
    switch_row(
        mtm,
        &g,
        state,
        "Use ⌃⌥ + arrow keys to move windows between zones",
        Some("⌃⌥⌘ + arrow keys extend a window across zones"),
        true,
        |s| s.override_snap_hotkeys,
        |s, v| s.override_snap_hotkeys = v,
    );
    let by_pos = state.borrow().s.move_windows_based_on_position;
    let st_r1 = Rc::clone(state);
    let r1 = ui::radio(
        mtm,
        "Zone index (⌃⌥←→)",
        !by_pos,
        Some(Box::new(move |on| {
            if on {
                st_r1
                    .borrow_mut()
                    .mutate(|s| s.move_windows_based_on_position = false);
            }
        })),
    );
    let st_r2 = Rc::clone(state);
    let r2 = ui::radio(
        mtm,
        "Relative position (⌃⌥ arrows)",
        by_pos,
        Some(Box::new(move |on| {
            if on {
                st_r2
                    .borrow_mut()
                    .mutate(|s| s.move_windows_based_on_position = true);
            }
        })),
    );
    {
        let mut st = state.borrow_mut();
        st.dependent
            .push(DependentWidget::Control(Retained::into_super(r1.clone())));
        st.dependent
            .push(DependentWidget::Control(Retained::into_super(r2.clone())));
    }
    let radio_stack = ui::vstack(mtm, &[r1.as_ref(), r2.as_ref()], 4.0, None);
    add_row(
        mtm,
        &g,
        "Move windows based on",
        None,
        radio_stack.as_ref(),
        None,
        state,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Move windows between zones across all displays",
        None,
        true,
        |s| s.move_windows_across_monitors,
        |s, v| s.move_windows_across_monitors = v,
    );

    // Window switching
    let g = add_group(mtm, page, Some("Window switching"));
    switch_row(
        mtm,
        &g,
        state,
        "Switch between windows in the current zone",
        None,
        true,
        |s| s.window_switching,
        |s, v| s.window_switching = v,
    );
    shortcut_row(
        mtm,
        &g,
        state,
        "Next window",
        None,
        |s| &s.next_tab_hotkey,
        |s, v| s.next_tab_hotkey = v,
    );
    shortcut_row(
        mtm,
        &g,
        state,
        "Previous window",
        None,
        |s| &s.prev_tab_hotkey,
        |s, v| s.prev_tab_hotkey = v,
    );

    // Layout switching
    let g = add_group(mtm, page, Some("Layout switching"));
    switch_row(
        mtm,
        &g,
        state,
        "Enable quick layout switch",
        Some("⌃⌥⌘ + number, or press the number while dragging (assign numbers in the editor)"),
        true,
        |s| s.quick_layout_switch,
        |s, v| s.quick_layout_switch = v,
    );
    switch_row(
        mtm,
        &g,
        state,
        "Flash zones when the active layout changes",
        None,
        true,
        |s| s.flash_zones_on_quick_switch,
        |s, v| s.flash_zones_on_quick_switch = v,
    );

    // Excluded apps
    let g = add_group(mtm, page, Some("Excluded apps"));
    g.addArrangedSubview(&ui::label(
        mtm,
        "Excludes an application from snapping to zones. Add one application per line \
         (bundle identifier, app name or part of the name, e.g. “com.apple.finder” or “firefox”).",
        None,
        false,
        true,
        Some(PAGE_WIDTH - 40.0),
        None,
    ));
    let sv = NSTextView::scrollableTextView(mtm);
    if let Some(doc_view) = sv.documentView()
        && let Ok(tv) = doc_view.downcast::<NSTextView>()
    {
        tv.setString(&NSString::from_str(&state.borrow().s.excluded_apps));
        tv.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(12.0, 0.0)));
        tv.setRichText(false);
        tv.setAutomaticQuoteSubstitutionEnabled(false);
        tv.setAutomaticDashSubstitutionEnabled(false);
        sv.setBorderType(NSBorderType::BezelBorder);
        ui::no_autoresize(&sv);
        ui::activate(&[
            sv.heightAnchor().constraintEqualToConstant(110.0),
            sv.widthAnchor()
                .constraintEqualToConstant(PAGE_WIDTH - 28.0),
        ]);
        let st_tv = Rc::clone(state);
        let delegate = TextDelegate::new(mtm, move |text| {
            st_tv.borrow_mut().mutate(|s| s.excluded_apps = text);
        });
        let proto: &ProtocolObject<dyn NSTextViewDelegate> = ProtocolObject::from_ref(&*delegate);
        tv.setDelegate(Some(proto));
        ui::keep_alive(Retained::into_super(delegate));
        g.addArrangedSubview(&sv);

        let tv_pick = tv.clone();
        let st_pick = Rc::clone(state);
        let pick = ui::button(
            mtm,
            "Pick a running app…",
            Some(Box::new(move || {
                pick_app(mtm, &tv_pick, &st_pick);
            })),
            false,
            false,
        );
        g.addArrangedSubview(&pick);
        let mut st = state.borrow_mut();
        st.dependent.push(DependentWidget::TextView(tv));
        st.dependent
            .push(DependentWidget::Control(Retained::into_super(pick)));
    }

    // General
    let g = add_group(mtm, page, Some("General"));
    switch_row(
        mtm,
        &g,
        state,
        "Show icon in the menu bar",
        None,
        true,
        |s| s.show_tray_icon,
        |s, v| s.show_tray_icon = v,
    );
    let auto_sw = ui::switch(
        mtm,
        macos::autostart_enabled(),
        Some(Box::new(macos::set_autostart)),
    );
    add_row(
        mtm,
        &g,
        &format!("Start {APP_NAME} when you log in"),
        None,
        auto_sw.as_ref(),
        None,
        state,
    );
}

fn pick_app(mtm: MainThreadMarker, textview: &NSTextView, state: &Rc<RefCell<SettingsState>>) {
    let mut names: HashMap<String, String> = HashMap::new();
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    for i in 0..apps.len() {
        let app = apps.objectAtIndex(i);
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular {
            continue;
        }
        let ident = app
            .bundleIdentifier()
            .or_else(|| app.localizedName())
            .map(|s| s.to_string().to_lowercase())
            .unwrap_or_default();
        if !ident.is_empty() {
            let disp = app
                .localizedName()
                .map(|s| s.to_string())
                .unwrap_or_else(|| ident.clone());
            names.entry(ident).or_insert(disp);
        }
    }
    if names.is_empty() {
        return;
    }
    let mut items: Vec<(String, String)> = names.into_iter().collect();
    items.sort_by_key(|(_, name)| name.to_lowercase());
    let pop_items: Vec<(String, String)> = items
        .into_iter()
        .map(|(ident, name)| (ident.clone(), format!("{name}  ({ident})")))
        .collect();
    let pop = ui::popup(mtm, &pop_items, None, None);
    pop.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(380.0, 26.0),
    ));
    if ui::alert(
        mtm,
        "Pick an application",
        "The app will no longer snap to zones.",
        &["Exclude", "Cancel"],
        None,
        Some(pop.as_ref()),
    ) != 0
    {
        return;
    }
    let Some(app) = ui::popup_value(&pop) else {
        return;
    };
    let text = textview.string().to_string();
    let trimmed = text.trim_end_matches('\n');
    let exists = trimmed.to_lowercase().lines().any(|line| line == app);
    if !exists {
        let updated = if trimmed.is_empty() {
            app
        } else {
            format!("{trimmed}\n{app}")
        };
        textview.setString(&NSString::from_str(&updated));
        state.borrow_mut().mutate(|s| s.excluded_apps = updated);
    }
}

fn rgb_hex(color: &NSColor) -> String {
    let srgb = NSColorSpace::sRGBColorSpace();
    if let Some(c) = color.colorUsingColorSpace(&srgb) {
        let r = (c.redComponent() * 255.0)
            .round_ties_even()
            .clamp(0.0, 255.0) as u8;
        let g = (c.greenComponent() * 255.0)
            .round_ties_even()
            .clamp(0.0, 255.0) as u8;
        let b = (c.blueComponent() * 255.0)
            .round_ties_even()
            .clamp(0.0, 255.0) as u8;
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        "#000000".to_string()
    }
}

pub fn run_settings() -> i32 {
    let mtm = MainThreadMarker::new().expect("Settings window must run on the main thread");
    let app = ui::make_app(mtm, true);
    ui::quit_on_last_window(&app, mtm);
    let win = SettingsWindow::new(mtm);
    win.window.makeKeyAndOrderFront(None);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    app.run();
    0
}
