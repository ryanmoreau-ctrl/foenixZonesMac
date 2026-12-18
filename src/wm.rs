//! Window management on macOS through the Accessibility (AX) API.
//!
//! Zone bookkeeping that the X11 build stored in window properties is kept in memory
//! here, keyed by the window's AX element.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::ptr::{self, NonNull};

use objc2::rc::Retained;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
use objc2_application_services::{
    AXError, AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AXUIElement, AXValue, AXValueType,
    kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFEqual, CFHash, CFNumber, CFRetained, CFString, CFType,
    CGPoint, CGSize, kCFBooleanFalse, kCFBooleanTrue,
};
use objc2_core_graphics::{
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowBounds,
    kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerPID,
};

use crate::layouts::Rect;
use crate::spaces;

const STANDARD_SUBROLES: &[&str] = &["AXStandardWindow"];
const CHILD_SUBROLES: &[&str] = &["AXDialog", "AXSystemDialog", "AXFloatingWindow"];

const AX_TITLE: &str = "AXTitle";
const AX_ROLE: &str = "AXRole";
const AX_SUBROLE: &str = "AXSubrole";
const AX_POSITION: &str = "AXPosition";
const AX_SIZE: &str = "AXSize";
const AX_MINIMIZED: &str = "AXMinimized";
const AX_FULLSCREEN: &str = "AXFullScreen";
const AX_FOCUSED_WINDOW: &str = "AXFocusedWindow";
const AX_MAIN_WINDOW: &str = "AXMainWindow";
const AX_WINDOWS: &str = "AXWindows";
const AX_WINDOW: &str = "AXWindow";
const AX_PARENT: &str = "AXParent";
const AX_WINDOW_ROLE: &str = "AXWindow";
const AX_RAISE_ACTION: &str = "AXRaise";
const AX_ENHANCED_UI: &str = "AXEnhancedUserInterface";

pub fn is_trusted(prompt: bool) -> bool {
    unsafe {
        if prompt {
            let key: &CFString = kAXTrustedCheckOptionPrompt;
            let Some(val) = kCFBooleanTrue else {
                return AXIsProcessTrusted();
            };
            let opts = CFDictionary::from_slices(&[key], &[val]);
            let opts_untyped: &CFDictionary = opts.as_opaque();
            AXIsProcessTrustedWithOptions(Some(opts_untyped))
        } else {
            AXIsProcessTrusted()
        }
    }
}

fn ax_get(elem: &AXUIElement, attr: &str) -> Option<CFRetained<CFType>> {
    let cf_attr = CFString::from_str(attr);
    let mut out: *const CFType = ptr::null();
    let err = unsafe { elem.copy_attribute_value(&cf_attr, NonNull::from(&mut out)) };
    if err != AXError::Success {
        return None;
    }
    let ptr = NonNull::new(out as *mut CFType)?;
    Some(unsafe { CFRetained::from_raw(ptr) })
}

fn ax_set(elem: &AXUIElement, attr: &str, value: &CFType) -> bool {
    let cf_attr = CFString::from_str(attr);
    unsafe { elem.set_attribute_value(&cf_attr, value) == AXError::Success }
}

fn ax_set_bool(elem: &AXUIElement, attr: &str, value: bool) -> bool {
    let b = unsafe {
        if value {
            kCFBooleanTrue
        } else {
            kCFBooleanFalse
        }
    };
    let Some(b) = b else {
        return false;
    };
    ax_set(elem, attr, b.as_ref())
}

fn ax_settable(elem: &AXUIElement, attr: &str) -> bool {
    let cf_attr = CFString::from_str(attr);
    let mut ok: u8 = 0;
    let err = unsafe { elem.is_attribute_settable(&cf_attr, NonNull::from(&mut ok)) };
    err == AXError::Success && ok != 0
}

fn ax_point(val: &CFType) -> Option<(f64, f64)> {
    let axv = val.downcast_ref::<AXValue>()?;
    let mut pt = CGPoint::new(0.0, 0.0);
    let ok = unsafe {
        axv.value(
            AXValueType::CGPoint,
            NonNull::from(&mut pt).cast::<c_void>(),
        )
    };
    ok.then_some((pt.x, pt.y))
}

fn ax_size(val: &CFType) -> Option<(f64, f64)> {
    let axv = val.downcast_ref::<AXValue>()?;
    let mut sz = CGSize::new(0.0, 0.0);
    let ok = unsafe { axv.value(AXValueType::CGSize, NonNull::from(&mut sz).cast::<c_void>()) };
    ok.then_some((sz.width, sz.height))
}

fn cf_bool_truthy(val: &CFType) -> bool {
    if let Ok(b) = val.downcast_ref::<CFBoolean>().ok_or(()) {
        return b.value();
    }
    if let Some(n) = val.downcast_ref::<CFNumber>() {
        return n.as_i64().unwrap_or(0) != 0;
    }
    false
}

/// An application window: the AX element plus the owning process.
#[derive(Debug, Clone)]
pub struct Window {
    pub elem: CFRetained<AXUIElement>,
    pub pid: libc::pid_t,
}

impl PartialEq for Window {
    fn eq(&self, other: &Self) -> bool {
        CFEqual(Some(self.elem.as_ref()), Some(other.elem.as_ref()))
    }
}

impl Eq for Window {}

impl Hash for Window {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.cf_hash().hash(state);
    }
}

impl Window {
    pub fn new(elem: CFRetained<AXUIElement>, pid: libc::pid_t) -> Self {
        Self { elem, pid }
    }

    pub fn cf_hash(&self) -> usize {
        CFHash(Some(self.elem.as_ref()))
    }

    pub fn get_name(&self) -> String {
        ax_get(&self.elem, AX_TITLE)
            .and_then(|v| v.downcast::<CFString>().ok())
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    pub fn role(&self) -> Option<String> {
        ax_get(&self.elem, AX_ROLE)
            .and_then(|v| v.downcast::<CFString>().ok())
            .map(|s| s.to_string())
    }

    pub fn subrole(&self) -> Option<String> {
        ax_get(&self.elem, AX_SUBROLE)
            .and_then(|v| v.downcast::<CFString>().ok())
            .map(|s| s.to_string())
    }

    pub fn geometry(&self) -> Option<(i32, i32, i32, i32)> {
        let pv = ax_get(&self.elem, AX_POSITION)?;
        let sv = ax_get(&self.elem, AX_SIZE)?;
        let p = ax_point(&pv)?;
        let s = ax_size(&sv)?;
        Some((
            p.0.round_ties_even() as i32,
            p.1.round_ties_even() as i32,
            s.0.round_ties_even() as i32,
            s.1.round_ties_even() as i32,
        ))
    }

    pub fn is_minimized(&self) -> bool {
        ax_get(&self.elem, AX_MINIMIZED)
            .map(|v| cf_bool_truthy(&v))
            .unwrap_or(false)
    }

    pub fn is_fullscreen(&self) -> bool {
        ax_get(&self.elem, AX_FULLSCREEN)
            .map(|v| cf_bool_truthy(&v))
            .unwrap_or(false)
    }

    pub fn is_alive(&self) -> bool {
        self.role().is_some()
    }

    pub fn app(&self) -> Option<Retained<NSRunningApplication>> {
        NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneInfo {
    pub monitor: String,
    pub desktop: usize,
    pub layout: String,
    pub zones: Vec<usize>,
}

#[derive(Debug, Clone, Copy)]
pub struct CgWindowEntry {
    pub window_number: u32,
    pub pid: libc::pid_t,
    pub bounds: (i32, i32, i32, i32),
}

unsafe fn dict_get_cf(dict: &CFDictionary, key: &CFString) -> Option<CFRetained<CFType>> {
    let raw = unsafe { dict.value((key as *const CFString).cast()) };
    let ptr = NonNull::new(raw as *mut CFType)?;
    Some(unsafe { CFRetained::retain(ptr) })
}

fn dict_get_i32(dict: &CFDictionary, key: &CFString) -> Option<i32> {
    let val = unsafe { dict_get_cf(dict, key)? };
    let num = val.downcast_ref::<CFNumber>()?;
    num.as_f64()
        .map(|v| v as i32)
        .or_else(|| num.as_i64().map(|v| v as i32))
}

/// On-screen layer-0 windows from CoreGraphics, front to back.
pub fn onscreen_layer0_windows() -> Vec<CgWindowEntry> {
    let Some(arr) = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    ) else {
        return Vec::new();
    };
    let k_x = CFString::from_str("X");
    let k_y = CFString::from_str("Y");
    let k_w = CFString::from_str("Width");
    let k_h = CFString::from_str("Height");

    let mut out = Vec::new();
    let count = arr.count();
    for i in 0..count {
        let raw = unsafe { arr.value_at_index(i) };
        let Some(ptr) = NonNull::new(raw as *mut CFType) else {
            continue;
        };
        let obj = unsafe { CFRetained::retain(ptr) };
        let Some(dict) = obj.downcast_ref::<CFDictionary>() else {
            continue;
        };
        let layer = unsafe { dict_get_i32(dict, kCGWindowLayer).unwrap_or(1) };
        if layer != 0 {
            continue;
        }
        let window_number = unsafe { dict_get_i32(dict, kCGWindowNumber).unwrap_or(0) } as u32;
        let pid = unsafe { dict_get_i32(dict, kCGWindowOwnerPID).unwrap_or(0) };
        let bounds = unsafe { dict_get_cf(dict, kCGWindowBounds) }
            .and_then(|v| {
                let b = v.downcast_ref::<CFDictionary>()?;
                Some((
                    dict_get_i32(b, &k_x).unwrap_or(0),
                    dict_get_i32(b, &k_y).unwrap_or(0),
                    dict_get_i32(b, &k_w).unwrap_or(0),
                    dict_get_i32(b, &k_h).unwrap_or(0),
                ))
            })
            .unwrap_or((0, 0, 0, 0));
        out.push(CgWindowEntry {
            window_number,
            pid,
            bounds,
        });
    }
    out
}

pub struct WindowManager {
    pub own_pid: libc::pid_t,
    system: CFRetained<AXUIElement>,
    pub zone_info: HashMap<Window, ZoneInfo>,
    pub restore_sizes: HashMap<Window, (i32, i32)>,
    pub restore_frames: HashMap<Window, Rect>,
}

impl WindowManager {
    pub fn new() -> Self {
        Self {
            own_pid: std::process::id() as libc::pid_t,
            system: unsafe { AXUIElement::new_system_wide() },
            zone_info: HashMap::new(),
            restore_sizes: HashMap::new(),
            restore_frames: HashMap::new(),
        }
    }

    // ------------------------------------------------------------ queries
    pub fn active_window(&self) -> Option<Window> {
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        let pid = app.processIdentifier();
        let ae = unsafe { AXUIElement::new_application(pid) };
        let w = ax_get(&ae, AX_FOCUSED_WINDOW).or_else(|| ax_get(&ae, AX_MAIN_WINDOW))?;
        let elem = w.downcast::<AXUIElement>().ok()?;
        Some(Window::new(elem, pid))
    }

    pub fn app_windows(&self, pid: libc::pid_t) -> Vec<Window> {
        let ae = unsafe { AXUIElement::new_application(pid) };
        let Some(val) = ax_get(&ae, AX_WINDOWS) else {
            return Vec::new();
        };
        let Some(arr) = val.downcast_ref::<CFArray>() else {
            return Vec::new();
        };
        let count = arr.count();
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let raw = unsafe { arr.value_at_index(i) };
            let Some(ptr) = NonNull::new(raw as *mut CFType) else {
                continue;
            };
            let obj = unsafe { CFRetained::retain(ptr) };
            if let Ok(elem) = obj.downcast::<AXUIElement>() {
                out.push(Window::new(elem, pid));
            }
        }
        out
    }

    /// Windows on the current Space, bottom to top.
    pub fn windows_stacked(&self, visible_only: bool) -> Vec<Window> {
        let info = onscreen_layer0_windows();
        let mut pids: Vec<libc::pid_t> = Vec::new();
        let mut order: HashMap<(libc::pid_t, i32, i32, i32, i32), usize> = HashMap::new();
        for (i, d) in info.iter().enumerate() {
            order
                .entry((d.pid, d.bounds.0, d.bounds.1, d.bounds.2, d.bounds.3))
                .or_insert(i);
            if !pids.contains(&d.pid) {
                pids.push(d.pid);
            }
        }
        let mut out: Vec<(usize, Window)> = Vec::new();
        for pid in pids {
            if pid == self.own_pid {
                continue;
            }
            for w in self.app_windows(pid) {
                let Some(g) = w.geometry() else {
                    continue;
                };
                let idx = match order.get(&(pid, g.0, g.1, g.2, g.3)) {
                    Some(&idx) => idx,
                    None if visible_only => continue,
                    None => info.len(),
                };
                out.push((idx, w));
            }
        }
        // CG lists front to back, so sort descending to return bottom to top.
        out.sort_by_key(|a| std::cmp::Reverse(a.0));
        out.into_iter().map(|(_, w)| w).collect()
    }

    /// The window under a screen point (works for any app, top-most first).
    pub fn window_at(&self, x: f64, y: f64) -> Option<Window> {
        let mut raw_elem: *const AXUIElement = ptr::null();
        let err = unsafe {
            self.system
                .copy_element_at_position(x as f32, y as f32, NonNull::from(&mut raw_elem))
        };
        if err != AXError::Success {
            return None;
        }
        let mut elem = unsafe { CFRetained::from_raw(NonNull::new(raw_elem as *mut AXUIElement)?) };
        let mut found = false;
        for _ in 0..40 {
            let role = ax_get(&elem, AX_ROLE)
                .and_then(|v| v.downcast::<CFString>().ok())
                .map(|s| s.to_string());
            if role.as_deref() == Some(AX_WINDOW_ROLE) {
                found = true;
                break;
            }
            if let Some(win) =
                ax_get(&elem, AX_WINDOW).and_then(|v| v.downcast::<AXUIElement>().ok())
                && !CFEqual(Some(win.as_ref()), Some(elem.as_ref()))
            {
                elem = win;
                continue;
            }
            let parent = ax_get(&elem, AX_PARENT).and_then(|v| v.downcast::<AXUIElement>().ok())?;
            elem = parent;
        }
        if !found {
            return None;
        }
        let mut pid: libc::pid_t = 0;
        let err = unsafe { elem.pid(NonNull::from(&mut pid)) };
        (err == AXError::Success).then(|| Window::new(elem, pid))
    }

    pub fn current_desktop(&self) -> usize {
        spaces::current_desktop()
    }

    pub fn window_desktop(&self, _win: &Window) -> usize {
        self.current_desktop()
    }

    pub fn is_on_current_desktop(&self, _win: &Window) -> bool {
        true
    }

    pub fn frame_rect(&self, win: &Window) -> Rect {
        win.geometry()
            .map(|(x, y, w, h)| Rect::new(x, y, w, h))
            .unwrap_or(Rect::new(0, 0, 0, 0))
    }

    /// Application identifier used for history and exclusions.
    pub fn app_id(&self, win: &Window) -> String {
        let Some(app) = win.app() else {
            return String::new();
        };
        if let Some(bid) = app.bundleIdentifier() {
            return bid.to_string().to_lowercase();
        }
        if let Some(name) = app.localizedName() {
            return name.to_string().to_lowercase();
        }
        String::new()
    }

    pub fn app_names(&self, win: &Window) -> HashSet<String> {
        let mut names = HashSet::new();
        let id = self.app_id(win);
        if !id.is_empty() {
            names.insert(id);
        }
        if let Some(app) = win.app() {
            if let Some(name) = app.localizedName() {
                let s = name.to_string().to_lowercase();
                if !s.is_empty() {
                    names.insert(s);
                }
            }
            if let Some(url) = app.executableURL()
                && let Some(path_ns) = url.path()
            {
                let path_str = path_ns.to_string();
                if let Some(base) = Path::new(&path_str).file_name().and_then(|s| s.to_str()) {
                    let s = base.to_lowercase();
                    if !s.is_empty() {
                        names.insert(s);
                    }
                }
            }
        }
        names
    }

    pub fn is_excluded(&self, win: &Window, excluded: &[String]) -> bool {
        if excluded.is_empty() {
            return false;
        }
        let names = self.app_names(win);
        let title = win.get_name().to_lowercase();
        for ex in excluded {
            for n in &names {
                if ex == n || n.contains(ex.as_str()) {
                    return true;
                }
            }
            if !ex.is_empty() && ex.len() > 3 && title.contains(ex.as_str()) {
                return true;
            }
        }
        false
    }

    pub fn is_snappable(&self, win: &Window, allow_children: bool) -> bool {
        if win.pid == self.own_pid {
            return false;
        }
        if win.role().as_deref() != Some(AX_WINDOW_ROLE) {
            return false;
        }
        if !ax_settable(&win.elem, AX_POSITION) {
            return false;
        }
        let sub = win.subrole();
        let Some(sub) = sub.as_deref() else {
            return false;
        };
        if STANDARD_SUBROLES.contains(&sub) {
            return true;
        }
        allow_children && CHILD_SUBROLES.contains(&sub)
    }

    // ------------------------------------------------------------ actions
    pub fn move_resize(&self, win: &Window, rect: Rect) {
        if win.is_minimized() {
            ax_set_bool(&win.elem, AX_MINIMIZED, false);
        }
        if win.is_fullscreen() {
            ax_set_bool(&win.elem, AX_FULLSCREEN, false);
        }
        let app = unsafe { AXUIElement::new_application(win.pid) };
        // With "enhanced user interface" on (set by e.g. VoiceOver or Magnet) apps animate every change.
        let enhanced = ax_get(&app, AX_ENHANCED_UI)
            .map(|v| cf_bool_truthy(&v))
            .unwrap_or(false);
        if enhanced {
            ax_set_bool(&app, AX_ENHANCED_UI, false);
        }
        let pt = CGPoint::new(rect.x as f64, rect.y as f64);
        let sz = CGSize::new(rect.w as f64, rect.h as f64);
        let pos =
            unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&pt).cast::<c_void>()) };
        let size =
            unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&sz).cast::<c_void>()) };
        // Size, move, size again: a window crossing displays can be clamped by the old one.
        if let Some(ref s) = size {
            ax_set(&win.elem, AX_SIZE, s.as_ref());
        }
        if let Some(ref p) = pos {
            ax_set(&win.elem, AX_POSITION, p.as_ref());
        }
        if let Some(ref s) = size {
            ax_set(&win.elem, AX_SIZE, s.as_ref());
        }
        if enhanced {
            ax_set_bool(&app, AX_ENHANCED_UI, true);
        }
    }

    pub fn move_frame(&self, win: &Window, x: i32, y: i32) {
        let pt = CGPoint::new(x as f64, y as f64);
        if let Some(pos) =
            unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&pt).cast::<c_void>()) }
        {
            ax_set(&win.elem, AX_POSITION, pos.as_ref());
        }
    }

    #[allow(deprecated)]
    pub fn activate(&self, win: &Window) {
        let act = CFString::from_str(AX_RAISE_ACTION);
        unsafe {
            let _ = win.elem.perform_action(&act);
        }
        if let Some(app) = win.app() {
            app.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
        }
    }

    pub fn minimize(&self, win: &Window) {
        ax_set_bool(&win.elem, AX_MINIMIZED, true);
    }

    /// Fill the work area (the macOS green button means full screen, so this is done by hand).
    pub fn maximize(&mut self, win: &Window, workarea: Rect) {
        if !self.restore_frames.contains_key(win) {
            self.restore_frames
                .insert(win.clone(), self.frame_rect(win));
        }
        self.move_resize(win, workarea);
    }

    pub fn is_maximized(&self, win: &Window) -> bool {
        self.restore_frames.contains_key(win)
    }

    pub fn unmaximize(&mut self, win: &Window) {
        if let Some(r) = self.restore_frames.remove(win) {
            self.move_resize(win, r);
        }
    }

    // ------------------------------------------------------------ zone bookkeeping
    pub fn forget_dead(&mut self) {
        self.zone_info.retain(|w, _| w.is_alive());
        self.restore_sizes.retain(|w, _| w.is_alive());
        self.restore_frames.retain(|w, _| w.is_alive());
    }

    pub fn set_zone_info(
        &mut self,
        win: &Window,
        monitor_id: Option<&str>,
        desktop: usize,
        layout_id: &str,
        zones: Option<&[usize]>,
    ) {
        match (monitor_id, zones) {
            (Some(mid), Some(zs)) => {
                self.zone_info.insert(
                    win.clone(),
                    ZoneInfo {
                        monitor: mid.to_string(),
                        desktop,
                        layout: layout_id.to_string(),
                        zones: zs.to_vec(),
                    },
                );
            }
            _ => {
                self.zone_info.remove(win);
            }
        }
        self.restore_frames.remove(win);
    }

    pub fn get_zone_info(&self, win: &Window) -> Option<&ZoneInfo> {
        self.zone_info.get(win)
    }

    pub fn snapped_windows(&self) -> Vec<Window> {
        self.zone_info.keys().cloned().collect()
    }

    pub fn set_restore_size(&mut self, win: &Window, size: Option<(i32, i32)>) {
        match size {
            Some(sz) => {
                self.restore_sizes.insert(win.clone(), sz);
            }
            None => {
                self.restore_sizes.remove(win);
            }
        }
    }

    pub fn get_restore_size(&self, win: &Window) -> Option<(i32, i32)> {
        self.restore_sizes.get(win).copied()
    }
}

impl Default for WindowManager {
    fn default() -> Self {
        Self::new()
    }
}
