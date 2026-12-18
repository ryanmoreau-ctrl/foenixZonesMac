//! Monitor enumeration in global display coordinates (points, origin at the top-left of the main display).
//!
//! These are the coordinates the Accessibility API and Quartz events use.

use std::collections::HashMap;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSEvent, NSScreen};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::layouts::{Rect, union_all};

pub const ALL_MONITORS_ID: &str = "all-monitors";

#[derive(Debug, Clone)]
pub struct Monitor {
    pub index: usize,
    pub id: String,
    pub name: String,
    pub geometry: Rect,
    pub workarea: Rect,
    pub scale: i32,
    pub primary: bool,
}

impl Monitor {
    pub fn vertical(&self) -> bool {
        self.geometry.h > self.geometry.w
    }
}

pub fn main_height(mtm: MainThreadMarker) -> f64 {
    let screens = NSScreen::screens(mtm);
    if screens.is_empty() {
        0.0
    } else {
        screens.objectAtIndex(0).frame().size.height
    }
}

/// `NSRect` (bottom-left origin) -> `Rect` in global top-left coordinates.
pub fn cocoa_to_global(frame: NSRect, h0: f64) -> Rect {
    Rect::from_f64(
        frame.origin.x,
        h0 - (frame.origin.y + frame.size.height),
        frame.size.width,
        frame.size.height,
    )
}

pub fn global_to_cocoa(rect: Rect, h0: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(rect.x as f64, h0 - rect.bottom() as f64),
        NSSize::new(rect.w as f64, rect.h as f64),
    )
}

pub fn list_monitors(mtm: MainThreadMarker) -> Vec<Monitor> {
    let screens = NSScreen::screens(mtm);
    let count = screens.len();
    if count == 0 {
        return Vec::new();
    }
    let h0 = screens.objectAtIndex(0).frame().size.height;
    let mut out = Vec::with_capacity(count);
    let mut seen: HashMap<String, usize> = HashMap::new();

    for i in 0..count {
        let sc = screens.objectAtIndex(i);
        let model = sc.localizedName().to_string();
        let model = if model.is_empty() {
            format!("Display {}", i + 1)
        } else {
            model
        };
        let mid = match seen.get_mut(&model) {
            Some(c) => {
                *c += 1;
                format!("{model}#{}", *c)
            }
            None => {
                seen.insert(model.clone(), 0);
                model.clone()
            }
        };
        let primary = i == 0;
        let name = format!(
            "{}: {}{}",
            i + 1,
            model,
            if primary { " (main)" } else { "" }
        );
        out.push(Monitor {
            index: i,
            id: mid,
            name,
            geometry: cocoa_to_global(sc.frame(), h0),
            workarea: cocoa_to_global(sc.visibleFrame(), h0),
            scale: 1,
            primary,
        });
    }
    out.sort_by_key(|mo| (mo.geometry.x, mo.geometry.y));
    for (i, mo) in out.iter_mut().enumerate() {
        mo.index = i;
    }
    out
}

/// Virtual monitor covering all monitors (span zones across monitors).
pub fn spanning_monitor(monitors: &[Monitor]) -> Monitor {
    let geo = union_all(monitors.iter().map(|m| m.geometry)).unwrap_or(Rect::new(0, 0, 0, 0));
    let work = union_all(monitors.iter().map(|m| m.workarea)).unwrap_or(Rect::new(0, 0, 0, 0));
    Monitor {
        index: 0,
        id: ALL_MONITORS_ID.to_string(),
        name: "All monitors".to_string(),
        geometry: geo,
        workarea: work,
        scale: 1,
        primary: true,
    }
}

pub fn monitor_at(monitors: &[Monitor], x: f64, y: f64) -> Option<&Monitor> {
    if let Some(m) = monitors.iter().find(|m| m.geometry.contains(x, y)) {
        return Some(m);
    }
    monitors.iter().min_by(|a, b| {
        let da = (a.geometry.cx() - x).powi(2) + (a.geometry.cy() - y).powi(2);
        let db = (b.geometry.cx() - x).powi(2) + (b.geometry.cy() - y).powi(2);
        da.total_cmp(&db)
    })
}

pub fn monitor_for_rect(monitors: &[Monitor], rect: Rect) -> Option<&Monitor> {
    let mut best: Option<&Monitor> = None;
    let mut area: i64 = -1;
    for m in monitors {
        let a = m.geometry.intersection(rect).map(|r| r.area()).unwrap_or(0);
        if a > area {
            best = Some(m);
            area = a;
        }
    }
    if area <= 0 {
        monitor_at(monitors, rect.cx(), rect.cy())
    } else {
        best
    }
}

pub fn pointer_position(mtm: MainThreadMarker) -> (f64, f64) {
    let p = NSEvent::mouseLocation();
    (p.x, main_height(mtm) - p.y)
}
