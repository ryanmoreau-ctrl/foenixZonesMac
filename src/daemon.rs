//! The foenixZones background service.
//!
//! Watches window drags, shows zones, snaps windows, handles keyboard shortcuts,
//! remembers application zones and reacts to layout / monitor changes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::process::Command;
use std::rc::Rc;

use dispatch2::{
    _dispatch_source_type_signal, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertThirdButtonReturn, NSApplication,
    NSApplicationActivationPolicy, NSApplicationDelegate,
    NSApplicationDidChangeScreenParametersNotification, NSBezierPath, NSColor,
    NSControlStateValueOff, NSControlStateValueOn, NSImage, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString,
};
use serde_json::Value;

use crate::config::{self, AppliedLayout, History, ResolvedLayout, Settings, Store};
use crate::input_monitor::{HotkeyAction, InputEvent, InputMonitor};
use crate::launcher;
use crate::layouts::{self, Direction, Rect};
use crate::macos::EdgeTiling;
use crate::mainloop;
use crate::monitors::{
    Monitor, list_monitors, monitor_at, monitor_for_rect, pointer_position, spanning_monitor,
};
use crate::overlay::ZoneOverlay;
use crate::wm::{CgWindowEntry, Window, WindowManager, is_trusted, onscreen_layer0_windows};
use crate::{APP_NAME, VERSION};

const MOVE_MODS: &str = "<Control><Alt>";
const EXTEND_MODS: &str = "<Control><Alt><Super>";
const LAYOUT_MODS: &str = "<Control><Alt><Super>";
const PRIVACY_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

fn debug_enabled() -> bool {
    std::env::var("FOENIXZONES_DEBUG")
        .map(|v| !v.is_empty())
        .unwrap_or(false)
}

macro_rules! dlog {
    ($($arg:tt)*) => {
        if debug_enabled() {
            eprintln!("foenixzones: {}", format!($($arg)*));
        }
    };
}

fn modifier_keys_for(key: &str) -> &'static [&'static str] {
    match key {
        "ctrl" => &["Control_L", "Control_R"],
        "alt" => &["Alt_L", "Alt_R"],
        "cmd" => &["Super_L", "Super_R"],
        _ => &["Shift_L", "Shift_R"],
    }
}

fn is_any_modifier_name(name: &str) -> bool {
    matches!(
        name,
        "Shift_L"
            | "Shift_R"
            | "Control_L"
            | "Control_R"
            | "Alt_L"
            | "Alt_R"
            | "Super_L"
            | "Super_R"
    )
}

fn parse_digit_key(name: &str) -> Option<i32> {
    match name {
        "0" | "KP_0" => Some(0),
        "1" | "KP_1" => Some(1),
        "2" | "KP_2" => Some(2),
        "3" | "KP_3" => Some(3),
        "4" | "KP_4" => Some(4),
        "5" | "KP_5" => Some(5),
        "6" | "KP_6" => Some(6),
        "7" | "KP_7" => Some(7),
        "8" | "KP_8" => Some(8),
        "9" | "KP_9" => Some(9),
        _ => None,
    }
}

struct DragState {
    win: Window,
    geom: (i32, i32, i32, i32),
    started: bool,
    maximized: bool,
    toggled: bool,
    span_toggled: bool,
    anchor: Option<(String, Vec<usize>)>,
    monitor: Option<Monitor>,
    desktop: usize,
    highlight: Vec<usize>,
    logged_active: Option<bool>,
}

struct ExtendState {
    origin: usize,
    cursor: usize,
    monitor: String,
    zones: Vec<usize>,
}

thread_local! {
    static DAEMON_INSTANCE: RefCell<Option<Rc<RefCell<Daemon>>>> = const { RefCell::new(None) };
}

fn with_daemon<F: FnOnce(&mut Daemon)>(f: F) {
    let rc = DAEMON_INSTANCE.with(|cell| cell.borrow().clone());
    if let Some(rc) = rc
        && let Ok(mut d) = rc.try_borrow_mut()
    {
        f(&mut d);
    }
}

pub struct Daemon {
    mtm: MainThreadMarker,
    started: bool,
    settings: Settings,
    store: Store,
    history: History,
    wm: WindowManager,
    edge: EdgeTiling,
    overlays: HashMap<String, ZoneOverlay>,
    monitors: Vec<Monitor>,
    drag: Option<DragState>,
    keys: HashSet<&'static str>,
    buttons: HashSet<i32>,
    last_pointer: (f64, f64),
    extend_state: HashMap<Window, ExtendState>,
    mon_refresh_id: Option<u64>,
    applied_snapshot: HashMap<(String, usize), String>,
    settings_snapshot: Settings,
    cfg_mtimes: HashMap<String, i128>,
    known_windows: Option<HashSet<u32>>,
    status_item: Option<Retained<NSStatusItem>>,
    tray_toggle: Option<Retained<NSMenuItem>>,
    menu_target: Option<Retained<MenuTarget>>,
    screen_observer: Option<Retained<ScreenObserver>>,
    input: Option<InputMonitor>,
}

impl Daemon {
    pub fn new(mtm: MainThreadMarker) -> Self {
        Self {
            mtm,
            started: false,
            settings: Settings::default(),
            store: Store::default(),
            history: History::default(),
            wm: WindowManager::new(),
            edge: EdgeTiling,
            overlays: HashMap::new(),
            monitors: Vec::new(),
            drag: None,
            keys: HashSet::new(),
            buttons: HashSet::new(),
            last_pointer: (0.0, 0.0),
            extend_state: HashMap::new(),
            mon_refresh_id: None,
            applied_snapshot: HashMap::new(),
            settings_snapshot: Settings::default(),
            cfg_mtimes: HashMap::new(),
            known_windows: None,
            status_item: None,
            tray_toggle: None,
            menu_target: None,
            screen_observer: None,
            input: None,
        }
    }

    // ================================================================== lifecycle
    pub fn startup(&mut self) {
        self.settings = config::load_settings();
        self.store = Store::new();
        self.history = History::new();
        self.wm = WindowManager::new();
        self.edge = EdgeTiling;
        self.overlays.clear();
        self.monitors.clear();
        self.drag = None;
        self.keys.clear();
        self.buttons.clear();
        self.last_pointer = (0.0, 0.0);
        self.extend_state.clear();
        self.mon_refresh_id = None;
        self.applied_snapshot = self.snapshot_applied();
        self.settings_snapshot = self.settings.clone();
        self.cfg_mtimes = self.config_mtimes();
        self.known_windows = None;

        self.refresh_monitors(false);
        self.apply_edge_tiling();

        let mut input = InputMonitor::new(|ev| {
            with_daemon(|d| match ev {
                InputEvent::Button {
                    button,
                    pressed,
                    x,
                    y,
                } => d.on_button(button, pressed, x, y),
                InputEvent::Motion { x, y } => d.on_motion(x, y),
                InputEvent::Key { name, pressed } => d.on_key(name, pressed),
                InputEvent::Hotkey(act) => d.on_hotkey(act),
            });
        });

        if !input.start() {
            eprintln!(
                "{APP_NAME}: could not create the event tap; grant Accessibility (and Input Monitoring) access \
                 in System Settings > Privacy & Security, then start it again."
            );
            NSApplication::sharedApplication(self.mtm).terminate(None);
            return;
        }
        self.input = Some(input);
        self.register_hotkeys();

        let nc = NSNotificationCenter::defaultCenter();
        let obs = ScreenObserver::new(self.mtm);
        unsafe {
            nc.addObserver_selector_name_object(
                &obs,
                sel!(fire:),
                Some(NSApplicationDidChangeScreenParametersNotification),
                None,
            );
        }
        self.screen_observer = Some(obs);

        mainloop::timeout_add(500, || {
            with_daemon(|d| d.poll_config());
            true
        });
        mainloop::timeout_add(700, || {
            with_daemon(|d| d.poll_new_windows());
            true
        });
        mainloop::timeout_add(15_000, || {
            with_daemon(|d| d.wm.forget_dead());
            true
        });

        if self.settings.show_tray_icon {
            self.create_tray();
        }
        self.started = true;
        dlog!("started {VERSION}");
    }

    pub fn shutdown(&mut self) {
        if self.started {
            self.started = false;
            if let Some(mut inp) = self.input.take() {
                inp.stop();
            }
            self.edge.restore();
            for o in self.overlays.values() {
                o.destroy();
            }
            self.overlays.clear();
            if let Some(obs) = self.screen_observer.take() {
                unsafe {
                    NSNotificationCenter::defaultCenter().removeObserver(&obs);
                }
            }
        }
    }

    pub fn quit(&self) {
        NSApplication::sharedApplication(self.mtm).terminate(None);
    }

    // ================================================================== menu bar
    pub fn create_tray(&mut self) {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(btn) = item.button(self.mtm) {
            btn.setImage(Some(&status_image()));
            btn.setToolTip(Some(&NSString::from_str(APP_NAME)));
        }
        let menu = NSMenu::new(self.mtm);
        menu.setAutoenablesItems(false);
        let target = MenuTarget::new(self.mtm);

        let add = |title: &str, action: objc2::runtime::Sel, key: &str| -> Retained<NSMenuItem> {
            let mi = unsafe {
                menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(title),
                    Some(action),
                    &NSString::from_str(key),
                )
            };
            unsafe {
                mi.setTarget(Some(&target));
            }
            mi
        };

        let _ = add("Launch layout editor", sel!(editor:), "");
        let _ = add("Settings…", sel!(settings:), ",");
        let toggle = add("Enabled", sel!(toggle:), "");
        toggle.setState(if self.settings.enabled {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        let _ = add(&format!("Quit {APP_NAME}"), sel!(quit:), "q");

        item.setMenu(Some(&menu));
        self.tray_toggle = Some(toggle);
        self.menu_target = Some(target);
        self.status_item = Some(item);
    }

    pub fn remove_tray(&mut self) {
        if let Some(item) = self.status_item.take() {
            NSStatusBar::systemStatusBar().removeStatusItem(&item);
            self.tray_toggle = None;
            self.menu_target = None;
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.settings.enabled = enabled;
        config::save_settings(&self.settings);
        self.settings_snapshot = self.settings.clone();
        self.cfg_mtimes = self.config_mtimes();
        self.apply_enabled();
    }

    pub fn apply_enabled(&mut self) {
        if !self.settings.enabled {
            self.cancel_drag();
        }
        self.register_hotkeys();
        self.apply_edge_tiling();
        if let Some(ref toggle) = self.tray_toggle {
            toggle.setState(if self.settings.enabled {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
    }

    pub fn apply_edge_tiling(&self) {
        if self.settings.enabled && self.settings.disable_macos_edge_tiling {
            self.edge.disable();
        } else {
            self.edge.restore();
        }
    }

    // ================================================================== monitors / layouts
    fn schedule_monitor_refresh(&mut self) {
        if let Some(id) = self.mon_refresh_id.take() {
            mainloop::source_remove(id);
        }
        self.mon_refresh_id = Some(mainloop::timeout_add(500, || {
            with_daemon(|d| {
                d.mon_refresh_id = None;
                let mv = d.settings.display_or_workarea_change_move_windows;
                d.refresh_monitors(mv);
            });
            false
        }));
    }

    pub fn refresh_monitors(&mut self, move_windows: bool) {
        self.monitors = list_monitors(self.mtm);
        for o in self.overlays.values() {
            o.destroy();
        }
        self.overlays.clear();
        for m in self.zone_monitors() {
            self.overlays.insert(
                m.id.clone(),
                ZoneOverlay::new(m, self.settings.clone(), self.mtm),
            );
        }
        if move_windows {
            self.resnap_windows(None, false);
        }
    }

    pub fn zone_monitors(&self) -> Vec<Monitor> {
        if self.settings.span_zones_across_monitors && self.monitors.len() > 1 {
            vec![spanning_monitor(&self.monitors)]
        } else {
            self.monitors.clone()
        }
    }

    pub fn zone_monitor_by_id(&self, mid: &str) -> Option<Monitor> {
        self.zone_monitors().into_iter().find(|m| m.id == mid)
    }

    pub fn applied_layout(&self, monitor: &Monitor, desktop: usize) -> AppliedLayout {
        if let Some(a) = self.store.applied_for(&monitor.id, desktop)
            && self.store.resolve(a).is_some()
        {
            return a.clone();
        }
        self.store.default_applied(monitor.vertical())
    }

    pub fn zones_for(
        &self,
        monitor: &Monitor,
        desktop: usize,
    ) -> (AppliedLayout, Option<ResolvedLayout>, Vec<Rect>) {
        let applied = self.applied_layout(monitor, desktop);
        let resolved = self.store.resolve(&applied);
        let rects = layouts::zone_rects(resolved.as_ref(), monitor.workarea);
        (applied, resolved, rects)
    }

    fn snapshot_applied(&self) -> HashMap<(String, usize), String> {
        self.store
            .applied
            .iter()
            .map(|a| {
                let key = (a.device.monitor.clone(), a.device.virtual_desktop);
                let val = format!(
                    "{}{}",
                    config::layout_id(&a.applied_layout),
                    serde_json::to_string(&a.applied_layout).unwrap_or_default()
                );
                (key, val)
            })
            .collect()
    }

    // ================================================================== config reload
    fn config_mtimes(&self) -> HashMap<String, i128> {
        let mut out = HashMap::new();
        let d = config::config_dir();
        let Ok(entries) = fs::read_dir(d) else {
            return out;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.')
                || name == config::STATE_FILE
                || name == config::APP_ZONE_HISTORY_FILE
            {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                let ns = (meta.mtime() as i128) * 1_000_000_000 + (meta.mtime_nsec() as i128);
                out.insert(name, ns);
            }
        }
        out
    }

    fn poll_config(&mut self) {
        let m = self.config_mtimes();
        if m != self.cfg_mtimes {
            let mut changed_files: Vec<String> = m
                .keys()
                .chain(self.cfg_mtimes.keys())
                .filter(|k| m.get(*k) != self.cfg_mtimes.get(*k))
                .cloned()
                .collect();
            changed_files.sort();
            changed_files.dedup();
            dlog!("config files changed: {:?}", changed_files);
            self.cfg_mtimes = m;
            self.reload_config();
        }
    }

    pub fn reload_config(&mut self) {
        let new_settings = config::load_settings();
        let old = self.settings_snapshot.clone();
        let any_changed = new_settings != old;
        let span_changed =
            new_settings.span_zones_across_monitors != old.span_zones_across_monitors;
        let enabled_or_tiling_changed = new_settings.enabled != old.enabled
            || new_settings.disable_macos_edge_tiling != old.disable_macos_edge_tiling;
        let tray_changed = new_settings.show_tray_icon != old.show_tray_icon;

        self.settings = new_settings.clone();
        self.settings_snapshot = new_settings.clone();

        let old_custom = serde_json::to_string(&self.store.custom_layouts).unwrap_or_default();
        self.store.reload();

        if any_changed {
            dlog!("settings changed");
            if span_changed {
                self.refresh_monitors(false);
            }
            if enabled_or_tiling_changed {
                self.apply_enabled();
            } else {
                self.register_hotkeys();
            }
            if tray_changed {
                if new_settings.show_tray_icon && self.status_item.is_none() {
                    self.create_tray();
                } else if !new_settings.show_tray_icon {
                    self.remove_tray();
                }
            }
            for o in self.overlays.values() {
                o.update_settings(self.settings.clone());
            }
        }

        let snapshot = self.snapshot_applied();
        let changed_devices: HashSet<(String, usize)> = snapshot
            .keys()
            .chain(self.applied_snapshot.keys())
            .filter(|k| snapshot.get(*k) != self.applied_snapshot.get(*k))
            .cloned()
            .collect();
        self.applied_snapshot = snapshot;
        let new_custom = serde_json::to_string(&self.store.custom_layouts).unwrap_or_default();
        let custom_changed = old_custom != new_custom;
        if !changed_devices.is_empty() || custom_changed {
            self.on_layouts_changed(&changed_devices, custom_changed);
        }
    }

    fn on_layouts_changed(&mut self, devices: &HashSet<(String, usize)>, custom_changed: bool) {
        let desktop = self.wm.current_desktop();
        let mons = self.zone_monitors();
        for m in &mons {
            if devices.contains(&(m.id.clone(), desktop))
                && self.settings.flash_zones_on_quick_switch
            {
                self.flash(m, desktop);
            }
        }
        if self.settings.zone_set_change_move_windows {
            self.resnap_windows(if custom_changed { None } else { Some(devices) }, true);
        }
    }

    // ================================================================== window snapping
    pub fn snap(
        &mut self,
        win: &Window,
        monitor: &Monitor,
        desktop: usize,
        zones: &[usize],
        remember: bool,
    ) -> bool {
        let (applied, _resolved, rects) = self.zones_for(monitor, desktop);
        let mut zones: Vec<usize> = zones.iter().copied().filter(|&z| z < rects.len()).collect();
        zones.sort_unstable();
        zones.dedup();
        if zones.is_empty() {
            return false;
        }
        let Some(target) = layouts::union_all(zones.iter().map(|&z| rects[z])) else {
            return false;
        };
        if self.settings.restore_size
            && self.wm.get_restore_size(win).is_none()
            && self.wm.get_zone_info(win).is_none()
        {
            let fr = self.wm.frame_rect(win);
            self.wm.set_restore_size(win, Some((fr.w, fr.h)));
        }
        self.wm.move_resize(win, target);
        let lid = config::layout_id(&applied);
        self.wm
            .set_zone_info(win, Some(&monitor.id), desktop, &lid, Some(&zones));
        if remember {
            let app = self.wm.app_id(win);
            self.history.set(&app, &monitor.id, desktop, &lid, &zones);
        }
        dlog!(
            "snapped '{}' {} {:?} {:?}",
            win.get_name(),
            monitor.id,
            zones,
            target
        );
        true
    }

    pub fn unsnap(&mut self, win: &Window, pointer: Option<(f64, f64)>) {
        let Some(info) = self.wm.get_zone_info(win).cloned() else {
            return;
        };
        self.wm.set_zone_info(win, None, 0, "", None);
        let app = self.wm.app_id(win);
        self.history.remove(&app, &info.monitor, info.desktop);
        let size = self.wm.get_restore_size(win);
        self.wm.set_restore_size(win, None);
        if let (Some((w, h)), true) = (size, self.settings.restore_size) {
            let fr = self.wm.frame_rect(win);
            let (x, y) = if let Some((px, _py)) = pointer {
                let relx = ((px - fr.x as f64) / fr.w.max(1) as f64).clamp(0.0, 1.0);
                ((px - w as f64 * relx) as i32, fr.y)
            } else {
                (
                    (fr.cx() - w as f64 / 2.0) as i32,
                    (fr.cy() - h as f64 / 2.0) as i32,
                )
            };
            self.wm.move_resize(win, Rect::new(x, y, w, h));
        }
    }

    pub fn resnap_windows(
        &mut self,
        devices: Option<&HashSet<(String, usize)>>,
        remap_layout: bool,
    ) {
        let windows = self.wm.snapped_windows();
        for win in windows {
            let Some(info) = self.wm.get_zone_info(&win).cloned() else {
                continue;
            };
            if !win.is_alive() {
                self.wm.set_zone_info(&win, None, 0, "", None);
                continue;
            }
            if let Some(devs) = devices
                && !devs.contains(&(info.monitor.clone(), info.desktop))
            {
                continue;
            }
            let Some(mon) = self.zone_monitor_by_id(&info.monitor) else {
                continue;
            };
            let (applied, _res, rects) = self.zones_for(&mon, info.desktop);
            if rects.is_empty() {
                continue;
            }
            if config::layout_id(&applied) != info.layout && !remap_layout {
                continue;
            }
            let mut zones: Vec<usize> = info
                .zones
                .iter()
                .copied()
                .filter(|&z| z < rects.len())
                .collect();
            if zones.is_empty() {
                zones.push(rects.len() - 1);
            }
            self.snap(&win, &mon, info.desktop, &zones, false);
        }
    }

    // ================================================================== dragging
    fn activation_key(&self) -> &str {
        match self.settings.activation_key.as_str() {
            "shift" | "ctrl" | "alt" | "cmd" => &self.settings.activation_key,
            _ => "shift",
        }
    }

    fn spanning_key(&self) -> &'static str {
        if self.activation_key() == "ctrl" {
            "alt"
        } else {
            "ctrl"
        }
    }

    fn zones_active(&self) -> bool {
        let held = modifier_keys_for(self.activation_key())
            .iter()
            .any(|k| self.keys.contains(k));
        let mut active = if self.settings.shift_drag { held } else { true };
        if let Some(ref d) = self.drag
            && d.toggled
        {
            active = !active;
        }
        active
    }

    fn multi_zone(&self) -> bool {
        let held = modifier_keys_for(self.spanning_key())
            .iter()
            .any(|k| self.keys.contains(k));
        held || self.drag.as_ref().map(|d| d.span_toggled).unwrap_or(false)
    }

    fn on_button(&mut self, button: i32, pressed: bool, x: f64, y: f64) {
        self.last_pointer = (x, y);
        if pressed {
            self.buttons.insert(button);
        } else {
            self.buttons.remove(&button);
        }
        if !self.settings.enabled {
            return;
        }
        if button == 1 {
            if pressed {
                let allow_children = self.settings.allow_child_windows_snapping;
                let excluded = self.settings.excluded_apps_list();
                if let Some(win) = self.wm.window_at(x, y)
                    && self.wm.is_snappable(&win, allow_children)
                    && !self.wm.is_excluded(&win, &excluded)
                    && let Some(geom) = win.geometry()
                {
                    let maximized = self.wm.is_maximized(&win);
                    self.drag = Some(DragState {
                        win,
                        geom,
                        started: false,
                        maximized,
                        toggled: false,
                        span_toggled: false,
                        anchor: None,
                        monitor: None,
                        desktop: 0,
                        highlight: Vec::new(),
                        logged_active: None,
                    });
                    return;
                }
                self.drag = None;
            } else {
                if self.drag.as_ref().map(|d| d.started).unwrap_or(false) {
                    self.finish_drag(x, y);
                }
                self.drag = None;
            }
        } else if pressed && self.drag.as_ref().map(|d| d.started).unwrap_or(false) {
            if button == 2 && self.settings.mouse_middle_click_spanning {
                if let Some(ref mut d) = self.drag {
                    d.span_toggled = !d.span_toggled;
                    if !d.span_toggled {
                        d.anchor = None;
                    }
                }
            } else if self.settings.mouse_switch
                && let Some(ref mut d) = self.drag
            {
                d.toggled = !d.toggled;
            }
            self.update_drag(x, y);
        }
    }

    fn on_motion(&mut self, x: f64, y: f64) {
        self.last_pointer = (x, y);
        if self.drag.is_none() || !self.settings.enabled || !self.buttons.contains(&1) {
            return;
        }
        let started = self.drag.as_ref().unwrap().started;
        if !started {
            let (win, orig_geom, maximized) = {
                let d = self.drag.as_ref().unwrap();
                (d.win.clone(), d.geom, d.maximized)
            };
            let Some(g) = win.geometry() else {
                self.drag = None;
                return;
            };
            let moved = (g.0, g.1) != (orig_geom.0, orig_geom.1);
            let same_size = (g.2, g.3) == (orig_geom.2, orig_geom.3);
            if moved && (same_size || maximized) {
                if let Some(ref mut d) = self.drag {
                    d.started = true;
                }
                if maximized {
                    self.wm.restore_frames.remove(&win);
                }
                dlog!("drag started '{}'", win.get_name());
            } else if !same_size {
                self.drag = None; // a resize, not a move
                return;
            } else {
                return;
            }
        }
        self.update_drag(x, y);
    }

    fn on_key(&mut self, name: &'static str, pressed: bool) {
        if pressed {
            self.keys.insert(name);
        } else {
            self.keys.remove(name);
        }
        if is_any_modifier_name(name) {
            let state = match &self.drag {
                Some(d) if d.started => "started",
                Some(_) => "pending",
                None => "none",
            };
            dlog!(
                "key {} {} | drag {} | buttons {:?}",
                name,
                if pressed { "down" } else { "up" },
                state,
                self.buttons
            );
        }
        if !self.drag.as_ref().map(|d| d.started).unwrap_or(false) || !self.settings.enabled {
            return;
        }
        if pressed && name == "Escape" {
            self.cancel_drag();
            return;
        }
        let digit = parse_digit_key(name);
        if pressed
            && let Some(dig) = digit
            && self.settings.quick_layout_switch
        {
            let mons = self.zone_monitors();
            let (px, py) = self.last_pointer;
            if let Some(mon) = monitor_at(&mons, px, py).cloned() {
                self.apply_layout_hotkey(dig, Some(mon));
            }
        }
        if is_any_modifier_name(name) || digit.is_some() {
            let span_key = self.spanning_key();
            if modifier_keys_for(span_key).contains(&name)
                && !pressed
                && let Some(ref mut d) = self.drag
                && !d.span_toggled
            {
                d.anchor = None;
            }
            let (px, py) = self.last_pointer;
            self.update_drag(px, py);
        }
    }

    fn update_drag(&mut self, x: f64, y: f64) {
        if self.drag.is_none() {
            return;
        }
        let active = self.zones_active();
        if let Some(ref mut d) = self.drag
            && d.logged_active != Some(active)
        {
            d.logged_active = Some(active);
            dlog!(
                "zones {} keys {:?}",
                if active { "SHOWN" } else { "hidden" },
                self.keys
            );
        }
        if !active {
            for o in self.overlays.values() {
                o.hide_zones();
            }
            if let Some(ref mut d) = self.drag {
                d.highlight.clear();
                d.anchor = None;
            }
            return;
        }
        let desktop = self.wm.current_desktop();
        let mons = self.zone_monitors();
        let Some(mon) = monitor_at(&mons, x, y).cloned() else {
            return;
        };
        let show_all = self.settings.show_on_all_monitors;
        for m in &mons {
            let Some(ov) = self.overlays.get(&m.id) else {
                continue;
            };
            if m.id == mon.id || show_all {
                let (_a, _r, rects) = self.zones_for(m, desktop);
                let hl = if m.id == mon.id {
                    ov.highlighted()
                } else {
                    HashSet::new()
                };
                ov.set_zones(rects, hl);
                ov.show_zones();
            } else {
                ov.hide_zones();
            }
        }
        let (_applied, resolved, rects) = self.zones_for(&mon, desktop);
        let sens = resolved.as_ref().map(|r| r.sensitivity).unwrap_or(20);
        let algo = self.settings.overlapping_zones_algorithm;
        let mut hl = layouts::zones_at_point(&rects, x, y, sens, algo);
        let multi = self.multi_zone();
        if let Some(ref mut d) = self.drag {
            if multi && !hl.is_empty() {
                let need_anchor = match &d.anchor {
                    Some((mid, _)) => mid != &mon.id,
                    None => true,
                };
                if need_anchor {
                    d.anchor = Some((mon.id.clone(), hl.clone()));
                }
                if let Some((_, ref anchor_zones)) = d.anchor {
                    let mut combined = anchor_zones.clone();
                    combined.extend_from_slice(&hl);
                    hl = layouts::expand_selection(&rects, &combined);
                }
            } else if !multi {
                d.anchor = None;
            }
            d.highlight = hl.clone();
            d.monitor = Some(mon.clone());
            d.desktop = desktop;
        }
        for (mid, ov) in &self.overlays {
            if mid == &mon.id {
                ov.set_highlight(hl.iter().copied());
            } else {
                ov.set_highlight(std::iter::empty());
            }
        }
    }

    fn cancel_drag(&mut self) {
        for o in self.overlays.values() {
            o.hide_zones();
        }
        self.drag = None;
    }

    fn finish_drag(&mut self, x: f64, y: f64) {
        let active = self.zones_active();
        let Some(d) = self.drag.as_ref() else {
            return;
        };
        for o in self.overlays.values() {
            o.hide_zones();
        }
        let win = d.win.clone();
        let highlight = d.highlight.clone();
        let monitor = d.monitor.clone();
        let desktop = d.desktop;
        dlog!(
            "drop at ({x}, {y}) active {active} keys {:?} zones {:?}",
            self.keys,
            highlight
        );
        if active
            && !highlight.is_empty()
            && let Some(mon) = monitor
        {
            mainloop::timeout_add(60, move || {
                with_daemon(|daemon| {
                    daemon.snap(&win, &mon, desktop, &highlight, true);
                });
                false
            });
            return;
        }
        if self.wm.get_zone_info(&win).is_some() {
            mainloop::timeout_add(60, move || {
                with_daemon(|daemon| {
                    daemon.unsnap(&win, Some((x, y)));
                });
                false
            });
        }
    }

    fn flash(&self, monitor: &Monitor, desktop: usize) {
        let Some(ov) = self.overlays.get(&monitor.id) else {
            return;
        };
        if self.drag.as_ref().map(|d| d.started).unwrap_or(false) {
            return;
        }
        let (_a, _r, rects) = self.zones_for(monitor, desktop);
        ov.set_zones(rects, std::iter::empty());
        ov.flash(1000);
    }

    // ================================================================== hotkeys
    pub fn register_hotkeys(&self) {
        let Some(ref inp) = self.input else {
            return;
        };
        inp.clear_hotkeys();
        let s = &self.settings;
        let mut failures: Vec<String> = Vec::new();

        let mut add = |accel: &str, action: HotkeyAction| {
            if !accel.is_empty() && !inp.add_hotkey(accel, action) {
                failures.push(accel.to_string());
            }
        };

        add(&s.editor_hotkey, HotkeyAction::LaunchEditor);
        if s.enabled {
            if s.quick_layout_switch {
                for i in 0..10 {
                    add(&format!("{LAYOUT_MODS}{i}"), HotkeyAction::ApplyLayout(i));
                }
            }
            if s.override_snap_hotkeys {
                for (dir, key) in [
                    (Direction::Left, "Left"),
                    (Direction::Right, "Right"),
                    (Direction::Up, "Up"),
                    (Direction::Down, "Down"),
                ] {
                    add(&format!("{MOVE_MODS}{key}"), HotkeyAction::Move(dir));
                    add(&format!("{EXTEND_MODS}{key}"), HotkeyAction::Extend(dir));
                }
            }
            if s.window_switching {
                add(&s.next_tab_hotkey, HotkeyAction::SwitchZoneWindow(1));
                add(&s.prev_tab_hotkey, HotkeyAction::SwitchZoneWindow(-1));
            }
        }

        let mut state = config::load_state();
        let new_val = Value::Array(failures.iter().cloned().map(Value::String).collect());
        if state.get("hotkey-failures") != Some(&new_val) {
            state.insert("hotkey-failures".to_string(), new_val);
            config::save_state(&state);
        }
        if !failures.is_empty() {
            dlog!("could not register hotkeys: {:?}", failures);
        }
    }

    fn on_hotkey(&mut self, action: HotkeyAction) {
        match action {
            HotkeyAction::LaunchEditor => self.launch_editor(),
            HotkeyAction::ApplyLayout(k) => self.apply_layout_hotkey(k, None),
            HotkeyAction::Move(dir) => self.keyboard_move(dir),
            HotkeyAction::Extend(dir) => self.keyboard_extend(dir),
            HotkeyAction::SwitchZoneWindow(step) => self.switch_zone_window(step),
        }
    }

    fn cursor_monitor(&self) -> Option<Monitor> {
        let mons = self.zone_monitors();
        let (x, y) = pointer_position(self.mtm);
        monitor_at(&mons, x, y).cloned()
    }

    pub fn launch_editor(&self) {
        let mut mon = if self.settings.use_cursor_monitor_for_editor {
            self.cursor_monitor()
        } else {
            None
        };
        if mon.is_none()
            && let Some(win) = self.wm.active_window()
        {
            let mons = self.zone_monitors();
            mon = monitor_for_rect(&mons, self.wm.frame_rect(&win)).cloned();
        }
        launcher::launch_editor(mon.as_ref().map(|m| m.id.as_str()));
    }

    fn apply_layout_hotkey(&mut self, key: i32, monitor: Option<Monitor>) {
        let Some(uuid) = self.store.layout_for_hotkey(key).map(|s| s.to_string()) else {
            return;
        };
        let Some(custom) = self.store.custom(&uuid).cloned() else {
            return;
        };
        let monitor = monitor.or_else(|| {
            if let Some(win) = self.wm.active_window()
                && self.wm.is_snappable(&win, true)
            {
                let mons = self.zone_monitors();
                return monitor_for_rect(&mons, self.wm.frame_rect(&win)).cloned();
            }
            self.cursor_monitor()
        });
        let Some(monitor) = monitor else {
            return;
        };
        let desktop = self.wm.current_desktop();
        let applied = self.store.applied_from_custom(&custom);
        self.store.set_applied(&monitor.id, desktop, applied);
        self.store.save_applied();
        // Update immediately rather than waiting for the config poll.
        self.applied_snapshot = self.snapshot_applied();
        self.cfg_mtimes = self.config_mtimes();
        let mut devs = HashSet::new();
        devs.insert((monitor.id.clone(), desktop));
        self.on_layouts_changed(&devs, false);
        if self.drag.as_ref().map(|d| d.started).unwrap_or(false) {
            let (px, py) = self.last_pointer;
            self.update_drag(px, py);
        }
    }

    fn active_snappable(&self) -> Option<Window> {
        let win = self.wm.active_window()?;
        if !self
            .wm
            .is_snappable(&win, self.settings.allow_child_windows_snapping)
        {
            return None;
        }
        if self
            .wm
            .is_excluded(&win, &self.settings.excluded_apps_list())
        {
            return None;
        }
        Some(win)
    }

    fn window_context(
        &self,
        win: &Window,
    ) -> (Option<Monitor>, usize, Option<crate::wm::ZoneInfo>) {
        let desktop = self.wm.window_desktop(win);
        let mut info = self.wm.get_zone_info(win).cloned();
        let mut mon = None;
        if let Some(ref inf) = info
            && inf.desktop == desktop
        {
            mon = self.zone_monitor_by_id(&inf.monitor);
        }
        if mon.is_none() {
            let mons = self.zone_monitors();
            mon = monitor_for_rect(&mons, self.wm.frame_rect(win)).cloned();
            info = None;
        }
        (mon, desktop, info)
    }

    fn keyboard_move(&mut self, direction: Direction) {
        let Some(win) = self.active_snappable() else {
            return;
        };
        let (mon, desktop, info) = self.window_context(&win);
        let Some(mon) = mon else {
            return;
        };
        self.extend_state.remove(&win);
        if self.settings.move_windows_based_on_position {
            self.move_by_position(&win, &mon, desktop, info.as_ref(), direction);
            return;
        }
        if matches!(direction, Direction::Up | Direction::Down) {
            if direction == Direction::Up {
                self.wm.set_zone_info(&win, None, 0, "", None);
                self.wm.maximize(&win, mon.workarea);
            } else if info.is_some() {
                self.unsnap(&win, None);
            } else if self.wm.is_maximized(&win) {
                self.wm.unmaximize(&win);
            } else {
                self.wm.minimize(&win);
            }
            return;
        }
        let (_a, _r, rects) = self.zones_for(&mon, desktop);
        let n = rects.len() as isize;
        let current = info.as_ref().map(|i| &i.zones);
        let mons = self.zone_monitors();
        let across = self.settings.move_windows_across_monitors && mons.len() > 1;
        let mut target: isize = match current {
            None => {
                if direction == Direction::Right {
                    0
                } else {
                    n - 1
                }
            }
            Some(zs) => {
                if direction == Direction::Right {
                    zs.iter().copied().max().unwrap_or(0) as isize + 1
                } else {
                    zs.iter().copied().min().unwrap_or(0) as isize - 1
                }
            }
        };
        if n == 0 || target < 0 || target >= n {
            if across && let Some(i) = mons.iter().position(|m| m.id == mon.id) {
                let step: isize = if direction == Direction::Right { 1 } else { -1 };
                let len = mons.len() as isize;
                for k in 1..=len {
                    let idx = (i as isize + step * k).rem_euclid(len) as usize;
                    let m2 = &mons[idx];
                    let (_a2, _r2, rects2) = self.zones_for(m2, desktop);
                    if !rects2.is_empty() {
                        let z = if direction == Direction::Right {
                            0
                        } else {
                            rects2.len() - 1
                        };
                        self.snap(&win, m2, desktop, &[z], true);
                        return;
                    }
                }
                return;
            }
            if n == 0 {
                return;
            }
            target = target.rem_euclid(n);
        }
        self.snap(&win, &mon, desktop, &[target as usize], true);
    }

    fn all_zone_targets(
        &self,
        desktop: usize,
        only: Option<&Monitor>,
    ) -> Vec<(Monitor, usize, Rect)> {
        let mut targets = Vec::new();
        for m in self.zone_monitors() {
            if let Some(o) = only
                && m.id != o.id
            {
                continue;
            }
            let (_a, _r, rects) = self.zones_for(&m, desktop);
            for (i, r) in rects.into_iter().enumerate() {
                targets.push((m.clone(), i, r));
            }
        }
        targets
    }

    fn move_by_position(
        &mut self,
        win: &Window,
        mon: &Monitor,
        desktop: usize,
        info: Option<&crate::wm::ZoneInfo>,
        direction: Direction,
    ) {
        let across = self.settings.move_windows_across_monitors;
        let mut targets = self.all_zone_targets(desktop, if across { None } else { Some(mon) });
        let cur_rect = if let Some(inf) = info {
            let (_a, _r, rects) = self.zones_for(mon, desktop);
            let cur = layouts::union_all(
                inf.zones
                    .iter()
                    .copied()
                    .filter(|&z| z < rects.len())
                    .map(|z| rects[z]),
            )
            .unwrap_or_else(|| self.wm.frame_rect(win));
            targets.retain(|t| !(t.0.id == mon.id && inf.zones.contains(&t.1)));
            cur
        } else {
            self.wm.frame_rect(win)
        };
        let target_rects: Vec<Rect> = targets.iter().map(|t| t.2).collect();
        let mut idx = layouts::next_zone_in_direction(&target_rects, cur_rect, direction);
        if idx.is_none() {
            if !across && info.is_none() && !targets.is_empty() {
                // unsnapped window with nothing in that direction: snap to the closest zone
                idx = (0..targets.len()).min_by(|&a, &b| {
                    let da = (targets[a].2.cx() - cur_rect.cx()).powi(2)
                        + (targets[a].2.cy() - cur_rect.cy()).powi(2);
                    let db = (targets[b].2.cx() - cur_rect.cx()).powi(2)
                        + (targets[b].2.cy() - cur_rect.cy()).powi(2);
                    da.total_cmp(&db)
                });
            } else {
                return;
            }
        }
        if let Some(i) = idx {
            let (m, z, _) = &targets[i];
            self.snap(win, m, desktop, &[*z], true);
        }
    }

    fn keyboard_extend(&mut self, direction: Direction) {
        let Some(win) = self.active_snappable() else {
            return;
        };
        let (mon, desktop, info) = self.window_context(&win);
        let Some(mon) = mon else {
            return;
        };
        let (_a, _r, rects) = self.zones_for(&mon, desktop);
        if rects.is_empty() {
            return;
        }
        let Some(info) = info else {
            self.extend_state.remove(&win);
            self.move_by_position(&win, &mon, desktop, None, direction);
            return;
        };
        let mut st = match self.extend_state.remove(&win) {
            Some(s) if s.zones == info.zones && s.monitor == mon.id => s,
            _ => {
                let origin = info.zones.iter().copied().min().unwrap_or(0);
                let cursor = if info.zones.len() == 1 {
                    origin
                } else {
                    info.zones.iter().copied().max().unwrap_or(origin)
                };
                ExtendState {
                    origin,
                    cursor,
                    monitor: mon.id.clone(),
                    zones: info.zones.clone(),
                }
            }
        };
        let cur = if st.cursor < rects.len() {
            rects[st.cursor]
        } else {
            *rects.last().unwrap()
        };
        let Some(nxt) = layouts::next_zone_in_direction(&rects, cur, direction) else {
            self.extend_state.insert(win, st);
            return;
        };
        st.cursor = nxt;
        let zones = layouts::expand_selection(&rects, &[st.origin, nxt]);
        self.snap(&win, &mon, desktop, &zones, true);
        st.zones = zones;
        self.extend_state.insert(win, st);
    }

    fn switch_zone_window(&self, step: i32) {
        let Some(win) = self.wm.active_window() else {
            return;
        };
        let Some(info) = self.wm.get_zone_info(&win) else {
            return;
        };
        let mut same: Vec<Window> = self
            .wm
            .windows_stacked(true)
            .into_iter()
            .filter(|w| {
                if w.is_minimized() {
                    return false;
                }
                self.wm.get_zone_info(w).is_some_and(|i2| {
                    i2.monitor == info.monitor
                        && i2.zones == info.zones
                        && i2.desktop == info.desktop
                })
            })
            .collect();
        if same.len() < 2 || !same.contains(&win) {
            return;
        }
        same.sort_by_key(|w| w.cf_hash());
        if let Some(i) = same.iter().position(|w| w == &win) {
            let next_i = (i as isize + step as isize).rem_euclid(same.len() as isize) as usize;
            self.wm.activate(&same[next_i]);
        }
    }

    // ================================================================== new windows
    fn poll_new_windows(&mut self) {
        let wanted = self.settings.enabled
            && (self.settings.app_last_zone_move_windows
                || self.settings.open_window_on_active_monitor);
        if !wanted {
            self.known_windows = None;
            return;
        }
        let current: HashMap<u32, CgWindowEntry> = onscreen_layer0_windows()
            .into_iter()
            .map(|e| (e.window_number, e))
            .collect();
        let Some(ref known) = self.known_windows else {
            self.known_windows = Some(current.keys().copied().collect());
            return;
        };
        let new_entries: Vec<CgWindowEntry> = current
            .iter()
            .filter(|(n, _)| !known.contains(n))
            .map(|(_, e)| *e)
            .collect();
        self.known_windows = Some(current.keys().copied().collect());
        for entry in new_entries {
            mainloop::timeout_add(250, move || {
                with_daemon(|d| d.on_window_opened(entry));
                false
            });
        }
    }

    fn on_window_opened(&mut self, entry: CgWindowEntry) {
        for win in self.wm.app_windows(entry.pid) {
            if win.geometry() == Some(entry.bounds) {
                self.place_new_window(&win);
                return;
            }
        }
    }

    fn place_new_window(&mut self, win: &Window) {
        if !self
            .wm
            .is_snappable(win, self.settings.allow_child_windows_snapping)
        {
            return;
        }
        if self
            .wm
            .is_excluded(win, &self.settings.excluded_apps_list())
            || self.wm.get_zone_info(win).is_some()
        {
            return;
        }
        let desktop = self.wm.window_desktop(win);
        let mons = self.zone_monitors();
        let target_mon = if self.settings.open_window_on_active_monitor {
            self.cursor_monitor()
        } else {
            monitor_for_rect(&mons, self.wm.frame_rect(win)).cloned()
        };
        let Some(target_mon) = target_mon else {
            return;
        };
        if self.settings.app_last_zone_move_windows {
            let app = self.wm.app_id(win);
            let hist = self.history.get(&app).to_vec();
            for h in hist {
                if h.device.monitor != target_mon.id || h.device.virtual_desktop != desktop {
                    continue;
                }
                let (applied, _r, rects) = self.zones_for(&target_mon, desktop);
                if h.layout_id != config::layout_id(&applied) {
                    continue;
                }
                let zones: Vec<usize> = h
                    .zone_index_set
                    .into_iter()
                    .filter(|&z| z < rects.len())
                    .collect();
                if !zones.is_empty() {
                    self.snap(win, &target_mon, desktop, &zones, true);
                    return;
                }
            }
        }
        if self.settings.open_window_on_active_monitor {
            let fr = self.wm.frame_rect(win);
            let cur_mon_id = monitor_for_rect(&mons, fr).map(|m| m.id.as_str());
            if cur_mon_id != Some(target_mon.id.as_str()) {
                let wa = target_mon.workarea;
                let w = fr.w.min(wa.w);
                let h = fr.h.min(wa.h);
                self.wm.move_resize(
                    win,
                    Rect::from_f64(
                        wa.cx() - w as f64 / 2.0,
                        wa.cy() - h as f64 / 2.0,
                        w as f64,
                        h as f64,
                    ),
                );
            }
        }
    }
}

// ====================================================================== Cocoa glue

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct ScreenObserver;

    impl ScreenObserver {
        #[unsafe(method(fire:))]
        fn fire(&self, _note: &NSNotification) {
            with_daemon(|d| d.schedule_monitor_refresh());
        }
    }
);

impl ScreenObserver {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(editor:))]
        fn editor(&self, _sender: &AnyObject) {
            with_daemon(|d| d.launch_editor());
        }

        #[unsafe(method(settings:))]
        fn settings(&self, _sender: &AnyObject) {
            launcher::launch_settings();
        }

        #[unsafe(method(toggle:))]
        fn toggle(&self, _sender: &AnyObject) {
            with_daemon(|d| {
                let next = !d.settings.enabled;
                d.set_enabled(next);
            });
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: &AnyObject) {
            with_daemon(|d| d.quit());
        }
    }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct DaemonAppDelegate;

    unsafe impl NSObjectProtocol for DaemonAppDelegate {}

    unsafe impl NSApplicationDelegate for DaemonAppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _note: &NSNotification) {
            if is_trusted(false) {
                with_daemon(|d| d.startup());
                return;
            }
            eprintln!(
                "{APP_NAME} needs Accessibility access: System Settings > Privacy & Security > Accessibility."
            );
            is_trusted(true);
            if !show_accessibility_alert(self.mtm()) {
                return;
            }
            mainloop::timeout_add(1500, || {
                if !is_trusted(false) {
                    return true;
                }
                with_daemon(|d| {
                    if !d.started {
                        d.startup();
                    }
                });
                false
            });
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            let started = DAEMON_INSTANCE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|rc| rc.try_borrow().ok().map(|d| d.started))
                    .unwrap_or(false)
            });
            if started {
                launcher::launch_settings();
            } else if is_trusted(false) {
                with_daemon(|d| d.startup());
            } else {
                show_accessibility_alert(self.mtm());
            }
            true
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _note: &NSNotification) {
            with_daemon(|d| d.shutdown());
        }
    }
);

fn show_accessibility_alert(mtm: MainThreadMarker) -> bool {
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    let a = NSAlert::new(mtm);
    a.setMessageText(&NSString::from_str(&format!(
        "{APP_NAME} needs Accessibility access"
    )));
    a.setInformativeText(&NSString::from_str(&format!(
        "Turn on {APP_NAME} in System Settings > Privacy & Security > Accessibility. \
         If it is already listed from an older version, remove it with − and add it again with +. \
         It starts automatically once access is granted, and its icon appears in the menu bar."
    )));
    a.addButtonWithTitle(&NSString::from_str("Open Privacy Settings"));
    a.addButtonWithTitle(&NSString::from_str("Wait"));
    a.addButtonWithTitle(&NSString::from_str("Quit"));
    let resp = a.runModal();
    if resp == NSAlertFirstButtonReturn {
        let _ = Command::new("open").arg(PRIVACY_URL).spawn();
    } else if resp == NSAlertThirdButtonReturn {
        NSApplication::sharedApplication(mtm).terminate(None);
        return false;
    }
    true
}

impl DaemonAppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// Template menu-bar icon: a window split into three zones.
#[allow(deprecated)]
fn status_image() -> Retained<NSImage> {
    let img = NSImage::initWithSize(NSImage::alloc(), NSSize::new(18.0, 18.0));
    img.lockFocus();
    NSColor::blackColor().set();
    let outer = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
        NSRect::new(NSPoint::new(2.0, 3.0), NSSize::new(14.0, 12.0)),
        2.5,
        2.5,
    );
    outer.setLineWidth(1.5);
    outer.stroke();
    NSBezierPath::fillRect(NSRect::new(NSPoint::new(4.0, 5.0), NSSize::new(5.0, 8.0)));
    NSBezierPath::fillRect(NSRect::new(NSPoint::new(10.0, 9.5), NSSize::new(4.0, 3.5)));
    NSBezierPath::fillRect(NSRect::new(NSPoint::new(10.0, 5.0), NSSize::new(4.0, 3.5)));
    img.unlockFocus();
    img.setTemplate(true);
    img
}

fn single_instance_lock() -> Option<File> {
    let lock_path = config::config_dir().join(".daemon.lock");
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .ok()?;
    let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        return None;
    }
    let _ = f.set_len(0);
    let _ = write!(f, "{}", std::process::id());
    let _ = f.flush();
    Some(f)
}

extern "C" fn terminate_on_signal(_ctx: *mut std::ffi::c_void) {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).terminate(None);
    }
}

fn install_signal_sources() -> Vec<DispatchRetained<DispatchSource>> {
    let mut sources = Vec::new();
    for sig in [libc::SIGINT, libc::SIGTERM] {
        unsafe {
            libc::signal(sig, libc::SIG_IGN);
            let src = DispatchSource::new(
                &_dispatch_source_type_signal as *const _ as *mut _,
                sig as usize,
                0,
                Some(DispatchQueue::main()),
            );
            src.set_event_handler_f(terminate_on_signal);
            src.resume();
            sources.push(src);
        }
    }
    sources
}

pub fn run_daemon() -> i32 {
    let Some(_lock) = single_instance_lock() else {
        // A second launch of the daemon opens the settings window.
        launcher::launch_settings();
        return 0;
    };

    let mtm = MainThreadMarker::new().expect("foenixZones must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let daemon = Rc::new(RefCell::new(Daemon::new(mtm)));
    DAEMON_INSTANCE.with(|cell| {
        *cell.borrow_mut() = Some(Rc::clone(&daemon));
    });

    let delegate = DaemonAppDelegate::new(mtm);
    let proto: &ProtocolObject<dyn NSApplicationDelegate> = ProtocolObject::from_ref(&*delegate);
    app.setDelegate(Some(proto));

    let _sig_sources = install_signal_sources();
    app.run();

    DAEMON_INSTANCE.with(|cell| {
        *cell.borrow_mut() = None;
    });
    0
}
