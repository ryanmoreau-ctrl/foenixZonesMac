//! Full-screen zone editors: grid (split/merge/resize) and canvas (free-form).

use std::cell::RefCell;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DeclaredClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSCursor, NSEvent, NSEventModifierFlags,
    NSEventType, NSFloatingWindowLevel, NSMenu, NSPanel, NSTrackingArea, NSTrackingAreaOptions,
    NSView, NSWindow, NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSEdgeInsets, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};

use crate::config::{CanvasInfo, GridInfo};
use crate::draw::{Ctx, Rgb, accent, draw_label, rounded};
use crate::keys;
use crate::layouts::{self, Axis, Rect};
use crate::monitors::{Monitor, global_to_cocoa, main_height};
use crate::ui;

const SPLITTER_GRAB: f64 = 8.0;
const CANVAS_EDGE: f64 = 10.0;
const CANVAS_SNAP: f64 = 12.0;
const MIN_ZONE: f64 = 50.0;

#[derive(Debug, Clone)]
pub enum EditorResult {
    Grid(GridInfo),
    Canvas(CanvasInfo),
}

struct Ev {
    shift: bool,
    cmd: bool,
    ctrl: bool, // ⌘ plays the role of Ctrl (⌃+arrows switches Spaces on macOS)
    x: f64,
    y: f64,
    key: Option<String>,
}

impl Ev {
    fn from_nsevent(view: &NSView, e: &NSEvent, with_point: bool) -> Self {
        let flags = e.modifierFlags();
        let shift = flags.contains(NSEventModifierFlags::Shift);
        let cmd = flags.contains(NSEventModifierFlags::Command);
        let (x, y) = if with_point {
            let p = view.convertPoint_fromView(e.locationInWindow(), None);
            (p.x, p.y)
        } else {
            (0.0, 0.0)
        };
        let mut key = None;
        if matches!(e.r#type(), NSEventType::KeyDown | NSEventType::KeyUp) {
            key = keys::keycode_name(e.keyCode()).map(|s| s.to_string());
            if let Some(chars) = e.charactersIgnoringModifiers()
                && chars.to_string() == "+"
            {
                key = Some("plus".to_string());
            }
        }
        Self {
            shift,
            cmd,
            ctrl: cmd,
            x,
            y,
            key,
        }
    }
}

#[allow(deprecated)]
fn set_cursor(name: Option<&str>) {
    let c = match name {
        Some("row" | "n" | "s") => NSCursor::resizeUpDownCursor(),
        Some("col" | "e" | "w") => NSCursor::resizeLeftRightCursor(),
        Some("move") => NSCursor::openHandCursor(),
        Some("close") => NSCursor::pointingHandCursor(),
        Some("ne" | "nw" | "se" | "sw") => NSCursor::crosshairCursor(),
        _ => NSCursor::arrowCursor(),
    };
    c.set();
}

fn draw_zone_box(cr: &mut Ctx, r: Rect, number: usize, col: Rgb, selected: bool, hovered: bool) {
    let fill_a = if selected {
        0.45
    } else if hovered {
        0.32
    } else {
        0.22
    };
    cr.set_source_rgba(col.0, col.1, col.2, fill_a);
    rounded(cr, r.x as f64, r.y as f64, r.w as f64, r.h as f64, 4.0);
    cr.fill_preserve();
    let sc = if selected { col } else { (1.0, 1.0, 1.0) };
    cr.set_source_rgba(sc.0, sc.1, sc.2, if selected { 0.95 } else { 0.55 });
    cr.set_line_width(if selected { 3.0 } else { 1.5 });
    cr.stroke();
    if r.w > 60 && r.h > 60 {
        let size = (r.w.min(r.h) / 6).clamp(14, 64) as f64;
        draw_label(
            cr,
            &number.to_string(),
            r.cx(),
            r.cy() - size * 0.4,
            size,
            (1.0, 1.0, 1.0),
            0.95,
            true,
        );
        draw_label(
            cr,
            &format!("{} × {}", r.w, r.h),
            r.cx(),
            r.cy() + size * 0.9,
            ((size as i32) / 3).max(10) as f64,
            (1.0, 1.0, 1.0),
            0.75,
            false,
        );
    }
}

// ===================================================================== Grid state

struct DragSplitter {
    axis: Axis,
    index: usize,
    start_pos: (f64, f64),
    start_info: GridInfo,
}

struct GridState {
    work: Rect,
    info: GridInfo,
    spacing: i32,
    hover_zone: Option<usize>,
    pointer: Option<(f64, f64)>,
    shift: bool,
    drag_splitter: Option<DragSplitter>,
    select_start: Option<(f64, f64)>,
    selection: Vec<usize>,
    pressed_zone: Option<usize>,
}

enum GridReleaseAction {
    None,
    ShowMerge(f64, f64),
}

type EdgeList = Vec<(i32, i32)>;

impl GridState {
    fn new(work: Rect, info: GridInfo, spacing: i32) -> Self {
        Self {
            work,
            info,
            spacing,
            hover_zone: None,
            pointer: None,
            shift: false,
            drag_splitter: None,
            select_start: None,
            selection: Vec::new(),
            pressed_zone: None,
        }
    }

    fn rects(&self) -> Vec<Rect> {
        layouts::grid_rects(&self.info, self.work, self.spacing)
    }

    fn edges(&self) -> (EdgeList, EdgeList) {
        let rows = layouts::edges(0, self.work.h, &self.info.rows_percentage, self.spacing);
        let cols = layouts::edges(0, self.work.w, &self.info.columns_percentage, self.spacing);
        (rows, cols)
    }

    fn splitter_at(&self, x: f64, y: f64) -> Option<(Axis, usize)> {
        let (rows, cols) = self.edges();
        let sp = self.spacing as f64;
        for (axis, index, segs) in layouts::grid_splitters(&self.info) {
            match axis {
                Axis::Row => {
                    let pos = (rows[index].1 + rows[index + 1].0) as f64 / 2.0;
                    if (y - pos).abs() <= SPLITTER_GRAB + sp / 2.0 {
                        for c in segs {
                            if (cols[c].0 as f64 - sp) <= x && x <= (cols[c].1 as f64 + sp) {
                                return Some((axis, index));
                            }
                        }
                    }
                }
                Axis::Col => {
                    let pos = (cols[index].1 + cols[index + 1].0) as f64 / 2.0;
                    if (x - pos).abs() <= SPLITTER_GRAB + sp / 2.0 {
                        for r in segs {
                            if (rows[r].0 as f64 - sp) <= y && y <= (rows[r].1 as f64 + sp) {
                                return Some((axis, index));
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn zone_at(&self, x: f64, y: f64) -> Option<usize> {
        self.rects().iter().position(|r| r.contains(x, y))
    }

    fn abs_to_pct(pos: f64, edges: &[(i32, i32)], pcts: &[i32]) -> f64 {
        let mut acc = 0.0;
        for (i, &(a, b)) in edges.iter().enumerate() {
            if pos <= b as f64 || i + 1 == edges.len() {
                let frac = ((pos - a as f64) / (b - a).max(1) as f64).clamp(0.0, 1.0);
                return acc + frac * pcts[i] as f64;
            }
            acc += pcts[i] as f64;
        }
        layouts::TOTAL as f64
    }

    fn split_line(&self, zone: usize, x: f64, y: f64) -> (bool, f64, (f64, f64, f64, f64)) {
        let r = self.rects()[zone];
        let horizontal = self.shift;
        let (rows, cols) = self.edges();
        if horizontal {
            let pct = Self::abs_to_pct(y, &rows, &self.info.rows_percentage);
            (true, pct, (r.x as f64, y, r.w as f64, 0.0))
        } else {
            let pct = Self::abs_to_pct(x, &cols, &self.info.columns_percentage);
            (false, pct, (x, r.y as f64, 0.0, r.h as f64))
        }
    }

    fn press(&mut self, e: &Ev) {
        self.shift = e.shift;
        if let Some((axis, index)) = self.splitter_at(e.x, e.y) {
            self.drag_splitter = Some(DragSplitter {
                axis,
                index,
                start_pos: (e.x, e.y),
                start_info: self.info.clone(),
            });
            return;
        }
        self.pressed_zone = self.zone_at(e.x, e.y);
        self.select_start = Some((e.x, e.y));
        self.selection.clear();
    }

    fn motion(&mut self, e: &Ev) {
        let (x, y) = (e.x, e.y);
        self.pointer = Some((x, y));
        self.shift = e.shift;
        if let Some(ref ds) = self.drag_splitter {
            let total_px = match ds.axis {
                Axis::Row => self.work.h as f64,
                Axis::Col => self.work.w as f64,
            };
            let delta_px = match ds.axis {
                Axis::Row => y - ds.start_pos.1,
                Axis::Col => x - ds.start_pos.0,
            };
            self.info = layouts::move_splitter(
                &ds.start_info,
                ds.axis,
                ds.index,
                delta_px * layouts::TOTAL as f64 / total_px.max(1.0),
                300,
            );
        } else if self.select_start.is_some()
            && let Some(pz) = self.pressed_zone
            && let Some(z) = self.zone_at(x, y)
            && (z != pz || !self.selection.is_empty())
        {
            let rects = self.rects();
            self.selection = layouts::expand_selection(&rects, &[pz, z]);
        }
        self.hover_zone = self.zone_at(x, y);
        let axis = self
            .drag_splitter
            .as_ref()
            .map(|d| d.axis)
            .or_else(|| self.splitter_at(x, y).map(|s| s.0));
        set_cursor(match axis {
            Some(Axis::Row) => Some("row"),
            Some(Axis::Col) => Some("col"),
            None => None,
        });
    }

    fn release(&mut self, e: &Ev) -> GridReleaseAction {
        let (x, y) = (e.x, e.y);
        let mut action = GridReleaseAction::None;
        if self.drag_splitter.is_some() {
            self.drag_splitter = None;
        } else if self.selection.len() > 1 {
            self.select_start = None;
            self.pressed_zone = None;
            action = GridReleaseAction::ShowMerge(x, y);
        } else if let Some(pz) = self.pressed_zone
            && self.zone_at(x, y) == Some(pz)
        {
            let (horizontal, pct, _) = self.split_line(pz, x, y);
            if let Some(new_info) = layouts::split_zone(&self.info, pz, pct, horizontal, 100) {
                self.info = new_info;
            }
            self.selection.clear();
        }
        self.select_start = None;
        self.pressed_zone = None;
        action
    }

    fn merge(&mut self) {
        if let Some(new_info) = layouts::merge_zones(&self.info, &self.selection) {
            self.info = new_info;
        }
        self.selection.clear();
    }

    fn key_press(&mut self, e: &Ev) -> bool {
        if e.key.as_deref() == Some("m") && self.selection.len() > 1 {
            self.merge();
            return true;
        }
        false
    }

    fn flags_changed(&mut self, e: &Ev) -> bool {
        if e.shift != self.shift {
            self.shift = e.shift;
            true
        } else {
            false
        }
    }

    fn draw(&self, cr: &mut Ctx, col: Rgb) {
        let rects = self.rects();
        for (i, &r) in rects.iter().enumerate() {
            draw_zone_box(
                cr,
                r,
                i + 1,
                col,
                self.selection.contains(&i),
                self.hover_zone == Some(i),
            );
        }
        if let (Some((px, py)), Some(hz)) = (self.pointer, self.hover_zone)
            && self.drag_splitter.is_none()
            && self.selection.is_empty()
            && self.splitter_at(px, py).is_none()
            && hz < rects.len()
        {
            let (_h, _p, (x, y, w, h)) = self.split_line(hz, px, py);
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
            cr.set_line_width(2.0);
            cr.set_dash(&[8.0, 6.0], 0.0);
            cr.move_to(x, y);
            cr.line_to(x + w, y + h);
            cr.stroke();
            cr.set_dash(&[], 0.0);
        }
        // splitter handles
        let (rows, cols) = self.edges();
        cr.set_source_rgba(col.0, col.1, col.2, 0.9);
        for (axis, index, segs) in layouts::grid_splitters(&self.info) {
            match axis {
                Axis::Row => {
                    let pos = (rows[index].1 + rows[index + 1].0) as f64 / 2.0;
                    for c in segs {
                        let mid = (cols[c].0 + cols[c].1) as f64 / 2.0;
                        rounded(cr, mid - 24.0, pos - 4.0, 48.0, 8.0, 4.0);
                        cr.fill();
                    }
                }
                Axis::Col => {
                    let pos = (cols[index].1 + cols[index + 1].0) as f64 / 2.0;
                    for r in segs {
                        let mid = (rows[r].0 + rows[r].1) as f64 / 2.0;
                        rounded(cr, pos - 4.0, mid - 24.0, 8.0, 48.0, 4.0);
                        cr.fill();
                    }
                }
            }
        }
    }
}

// ===================================================================== Canvas state

struct CanvasAction {
    kind: String,
    index: usize,
    start_pointer: (f64, f64),
    start_rect: Rect,
    xs: Vec<f64>,
    ys: Vec<f64>,
}

struct CanvasState {
    work: Rect,
    zones: Vec<Rect>,
    selected: Option<usize>,
    hover: Option<usize>,
    action: Option<CanvasAction>,
}

impl CanvasState {
    fn new(work: Rect, info: &CanvasInfo) -> Self {
        let zones = if info.zones.is_empty() {
            Vec::new()
        } else {
            layouts::canvas_rects(info, work)
        };
        let selected = if zones.is_empty() { None } else { Some(0) };
        let mut s = Self {
            work,
            zones,
            selected,
            hover: None,
            action: None,
        };
        if s.zones.is_empty() {
            s.add_zone();
        }
        s
    }

    fn add_zone(&mut self) {
        let n = self.zones.len() as i32;
        let w = self.work.w / 3;
        let h = self.work.h / 3;
        let off = (n % 8) * (self.work.w / 60).max(20);
        self.zones.push(Rect::new(
            self.work.w / 8 + off,
            self.work.h / 8 + off,
            w,
            h,
        ));
        self.selected = Some(self.zones.len() - 1);
    }

    fn close_rect(r: Rect) -> Rect {
        Rect::new(r.right() - 34, r.y + 8, 26, 26)
    }

    fn hit(&self, x: f64, y: f64) -> Option<(usize, String)> {
        let mut order: Vec<usize> = (0..self.zones.len()).collect();
        if let Some(sel) = self.selected
            && let Some(pos) = order.iter().position(|&i| i == sel)
        {
            order.remove(pos);
            order.push(sel);
        }
        for i in order.into_iter().rev() {
            let r = self.zones[i];
            if !r.inflate(4).contains(x, y) {
                continue;
            }
            if Self::close_rect(r).contains(x, y) {
                return Some((i, "close".to_string()));
            }
            let mut edge = String::new();
            if y < r.y as f64 + CANVAS_EDGE {
                edge.push('n');
            } else if y > r.bottom() as f64 - CANVAS_EDGE {
                edge.push('s');
            }
            if x < r.x as f64 + CANVAS_EDGE {
                edge.push('w');
            } else if x > r.right() as f64 - CANVAS_EDGE {
                edge.push('e');
            }
            return Some((
                i,
                if edge.is_empty() {
                    "move".to_string()
                } else {
                    edge
                },
            ));
        }
        None
    }

    fn snap_value(v: f64, candidates: &[f64]) -> f64 {
        let mut best = v;
        let mut dist = CANVAS_SNAP + 1.0;
        for &c in candidates {
            let d = (c - v).abs();
            if d < dist {
                best = c;
                dist = d;
            }
        }
        best
    }

    fn press(&mut self, e: &Ev) {
        let (x, y) = (e.x, e.y);
        match self.hit(x, y) {
            None => self.selected = None,
            Some((i, kind)) if kind == "close" => {
                self.zones.remove(i);
                self.selected = if self.zones.is_empty() {
                    None
                } else {
                    Some(i.min(self.zones.len() - 1))
                };
            }
            Some((i, kind)) => {
                self.selected = Some(i);
                let mut xs = vec![0.0, self.work.w as f64];
                let mut ys = vec![0.0, self.work.h as f64];
                for (j, z) in self.zones.iter().enumerate() {
                    if j != i {
                        xs.push(z.x as f64);
                        xs.push(z.right() as f64);
                        ys.push(z.y as f64);
                        ys.push(z.bottom() as f64);
                    }
                }
                if kind == "move" {
                    NSCursor::closedHandCursor().set();
                }
                self.action = Some(CanvasAction {
                    kind,
                    index: i,
                    start_pointer: (x, y),
                    start_rect: self.zones[i],
                    xs,
                    ys,
                });
            }
        }
    }

    fn motion(&mut self, e: &Ev) {
        let (x, y) = (e.x, e.y);
        if let Some(ref act) = self.action {
            let dx = x - act.start_pointer.0;
            let dy = y - act.start_pointer.1;
            let r0 = act.start_rect;
            let w_max = self.work.w as f64;
            let h_max = self.work.h as f64;
            if act.kind == "move" {
                let nx = (r0.x as f64 + dx).clamp(0.0, (w_max - r0.w as f64).max(0.0));
                let ny = (r0.y as f64 + dy).clamp(0.0, (h_max - r0.h as f64).max(0.0));
                let mut sx = Self::snap_value(nx, &act.xs);
                if (sx - nx).abs() < f64::EPSILON {
                    sx = Self::snap_value(nx + r0.w as f64, &act.xs) - r0.w as f64;
                }
                let mut sy = Self::snap_value(ny, &act.ys);
                if (sy - ny).abs() < f64::EPSILON {
                    sy = Self::snap_value(ny + r0.h as f64, &act.ys) - r0.h as f64;
                }
                self.zones[act.index] = Rect::from_f64(sx, sy, r0.w as f64, r0.h as f64);
            } else {
                let mut left = r0.x as f64;
                let mut top = r0.y as f64;
                let mut right = r0.right() as f64;
                let mut bottom = r0.bottom() as f64;
                if act.kind.contains('w') {
                    left = Self::snap_value(
                        (r0.x as f64 + dx).clamp(0.0, (right - MIN_ZONE).max(0.0)),
                        &act.xs,
                    );
                }
                if act.kind.contains('e') {
                    right = Self::snap_value(
                        (r0.right() as f64 + dx).clamp(left + MIN_ZONE, w_max),
                        &act.xs,
                    );
                }
                if act.kind.contains('n') {
                    top = Self::snap_value(
                        (r0.y as f64 + dy).clamp(0.0, (bottom - MIN_ZONE).max(0.0)),
                        &act.ys,
                    );
                }
                if act.kind.contains('s') {
                    bottom = Self::snap_value(
                        (r0.bottom() as f64 + dy).clamp(top + MIN_ZONE, h_max),
                        &act.ys,
                    );
                }
                self.zones[act.index] = Rect::from_f64(left, top, right - left, bottom - top);
            }
        } else if let Some((i, kind)) = self.hit(x, y) {
            self.hover = Some(i);
            set_cursor(Some(&kind));
        } else {
            self.hover = None;
            set_cursor(None);
        }
    }

    fn release(&mut self) {
        self.action = None;
    }

    fn key_press(&mut self, e: &Ev) -> bool {
        if self.zones.is_empty() {
            return false;
        }
        let step = if e.shift { 1 } else { 10 };
        match e.key.as_deref() {
            Some("Tab") => {
                let n = self.zones.len() as isize;
                self.selected = Some(match self.selected {
                    None => 0,
                    Some(sel) => {
                        (sel as isize + if e.shift { -1 } else { 1 }).rem_euclid(n) as usize
                    }
                });
                true
            }
            Some("Delete" | "BackSpace") if self.selected.is_some() => {
                let sel = self.selected.unwrap();
                self.zones.remove(sel);
                self.selected = if self.zones.is_empty() {
                    None
                } else {
                    Some(sel.min(self.zones.len() - 1))
                };
                true
            }
            Some(k @ ("Left" | "Right" | "Up" | "Down")) if self.selected.is_some() => {
                let sel = self.selected.unwrap();
                let r = self.zones[sel];
                let dx = match k {
                    "Left" => -step,
                    "Right" => step,
                    _ => 0,
                };
                let dy = match k {
                    "Up" => -step,
                    "Down" => step,
                    _ => 0,
                };
                if e.ctrl {
                    let w =
                        (r.w + dx).clamp(MIN_ZONE as i32, (self.work.w - r.x).max(MIN_ZONE as i32));
                    let h =
                        (r.h + dy).clamp(MIN_ZONE as i32, (self.work.h - r.y).max(MIN_ZONE as i32));
                    self.zones[sel] = Rect::new(r.x, r.y, w, h);
                } else {
                    let nx = (r.x + dx).clamp(0, (self.work.w - r.w).max(0));
                    let ny = (r.y + dy).clamp(0, (self.work.h - r.h).max(0));
                    self.zones[sel] = Rect::new(nx, ny, r.w, r.h);
                }
                true
            }
            Some("plus" | "KP_Add" | "equal") if e.ctrl => {
                self.add_zone();
                true
            }
            _ => false,
        }
    }

    fn draw(&self, cr: &mut Ctx, col: Rgb) {
        let mut order: Vec<usize> = (0..self.zones.len()).collect();
        if let Some(sel) = self.selected
            && sel < self.zones.len()
            && let Some(pos) = order.iter().position(|&i| i == sel)
        {
            order.remove(pos);
            order.push(sel);
        }
        for i in order {
            let r = self.zones[i];
            // opaque-ish base so overlapping zones are readable
            cr.set_source_rgba(0.12, 0.12, 0.14, 0.85);
            rounded(cr, r.x as f64, r.y as f64, r.w as f64, r.h as f64, 4.0);
            cr.fill();
            draw_zone_box(
                cr,
                r,
                i + 1,
                col,
                self.selected == Some(i),
                self.hover == Some(i),
            );
            let c = Self::close_rect(r);
            cr.set_source_rgba(
                1.0,
                1.0,
                1.0,
                if self.hover == Some(i) { 0.35 } else { 0.18 },
            );
            rounded(cr, c.x as f64, c.y as f64, c.w as f64, c.h as f64, 13.0);
            cr.fill();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
            cr.set_line_width(2.0);
            cr.move_to(c.x as f64 + 8.0, c.y as f64 + 8.0);
            cr.line_to(c.right() as f64 - 8.0, c.bottom() as f64 - 8.0);
            cr.move_to(c.right() as f64 - 8.0, c.y as f64 + 8.0);
            cr.line_to(c.x as f64 + 8.0, c.bottom() as f64 - 8.0);
            cr.stroke();
            if self.selected == Some(i) {
                cr.set_source_rgba(col.0, col.1, col.2, 1.0);
                for (hx, hy) in [
                    (r.x as f64, r.y as f64),
                    (r.cx(), r.y as f64),
                    (r.right() as f64, r.y as f64),
                    (r.x as f64, r.cy()),
                    (r.right() as f64, r.cy()),
                    (r.x as f64, r.bottom() as f64),
                    (r.cx(), r.bottom() as f64),
                    (r.right() as f64, r.bottom() as f64),
                ] {
                    cr.rectangle(hx - 5.0, hy - 5.0, 10.0, 10.0);
                    cr.fill();
                }
            }
        }
    }
}

// ===================================================================== Shared window/view

enum ModeState {
    Grid(GridState),
    Canvas(CanvasState),
}

struct EditorController {
    mtm: MainThreadMarker,
    monitor: Monitor,
    mode: ModeState,
    finished: bool,
    on_done: Option<Box<dyn FnOnce(Option<EditorResult>)>>,
    window: Option<Retained<KeyWindow>>,
    area: Option<Retained<EditorView>>,
    toolbar: Option<Retained<NSPanel>>,
    tb_delegate: Option<Retained<CloseDelegate>>,
}

impl EditorController {
    fn queue_draw(&self) {
        if let Some(ref area) = self.area {
            area.setNeedsDisplay(true);
        }
    }

    fn result(&self) -> EditorResult {
        match &self.mode {
            ModeState::Grid(g) => EditorResult::Grid(g.info.clone()),
            ModeState::Canvas(c) => {
                EditorResult::Canvas(layouts::canvas_from_rects(&c.zones, c.work))
            }
        }
    }
}

fn finish_editor(ctrl: &Rc<RefCell<EditorController>>, save: bool) {
    let (result, on_done, toolbar, window) = {
        let mut c = ctrl.borrow_mut();
        if c.finished {
            return;
        }
        c.finished = true;
        let res = if save { Some(c.result()) } else { None };
        let cb = c.on_done.take();
        let tb = c.toolbar.take();
        let win = c.window.take();
        c.tb_delegate = None;
        (res, cb, tb, win)
    };
    if let Some(tb) = toolbar {
        tb.setDelegate(None);
        tb.orderOut(None);
    }
    if let Some(w) = window {
        w.orderOut(None);
    }
    NSCursor::arrowCursor().set();
    if let Some(cb) = on_done {
        cb(result);
    }
}

define_class!(
    /// Borderless windows cannot become key unless told so.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    struct KeyWindow;

    impl KeyWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            true
        }
    }
);

struct CloseDelegateIvars {
    ctrl: Rc<RefCell<EditorController>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = CloseDelegateIvars]
    struct CloseDelegate;

    unsafe impl NSObjectProtocol for CloseDelegate {}

    unsafe impl NSWindowDelegate for CloseDelegate {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _sender: &NSWindow) -> bool {
            finish_editor(&self.ivars().ctrl, false);
            false
        }
    }
);

impl CloseDelegate {
    fn new(mtm: MainThreadMarker, ctrl: Rc<RefCell<EditorController>>) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(CloseDelegateIvars { ctrl });
        unsafe { msg_send![super(this), init] }
    }
}

struct EditorViewIvars {
    ctrl: Rc<RefCell<EditorController>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = EditorViewIvars]
    struct EditorView;

    impl EditorView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            let areas = self.trackingAreas();
            for i in 0..areas.len() {
                let t = areas.objectAtIndex(i);
                self.removeTrackingArea(&t);
            }
            let ta = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    NSTrackingAreaOptions::MouseMoved
                        | NSTrackingAreaOptions::ActiveAlways
                        | NSTrackingAreaOptions::InVisibleRect,
                    Some(self),
                    None,
                )
            };
            self.addTrackingArea(&ta);
            unsafe {
                let _: () = msg_send![super(self), updateTrackingAreas];
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let Some(mut cr) = Ctx::current() else {
                return;
            };
            cr.set_source_rgba(0.08, 0.08, 0.1, 0.55);
            cr.paint();
            let col = accent();
            let c = self.ivars().ctrl.borrow();
            match &c.mode {
                ModeState::Grid(g) => g.draw(&mut cr, col),
                ModeState::Canvas(cv) => cv.draw(&mut cr, col),
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let ev = Ev::from_nsevent(self, e, true);
            {
                let mut c = self.ivars().ctrl.borrow_mut();
                match &mut c.mode {
                    ModeState::Grid(g) => g.press(&ev),
                    ModeState::Canvas(cv) => cv.press(&ev),
                }
            }
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            let ev = Ev::from_nsevent(self, e, true);
            {
                let mut c = self.ivars().ctrl.borrow_mut();
                match &mut c.mode {
                    ModeState::Grid(g) => g.motion(&ev),
                    ModeState::Canvas(cv) => cv.motion(&ev),
                }
            }
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            let ev = Ev::from_nsevent(self, e, true);
            {
                let mut c = self.ivars().ctrl.borrow_mut();
                match &mut c.mode {
                    ModeState::Grid(g) => g.motion(&ev),
                    ModeState::Canvas(cv) => cv.motion(&ev),
                }
            }
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            let ev = Ev::from_nsevent(self, e, true);
            let merge_loc = {
                let mut c = self.ivars().ctrl.borrow_mut();
                match &mut c.mode {
                    ModeState::Grid(g) => match g.release(&ev) {
                        GridReleaseAction::None => None,
                        GridReleaseAction::ShowMerge(x, y) => Some((x, y)),
                    },
                    ModeState::Canvas(cv) => {
                        cv.release();
                        None
                    }
                }
            };
            self.setNeedsDisplay(true);
            if let Some((x, y)) = merge_loc {
                self.displayIfNeeded();
                let mtm = self.mtm();
                let menu = NSMenu::new(mtm);
                menu.setAutoenablesItems(false);
                unsafe {
                    menu.addItemWithTitle_action_keyEquivalent(
                        &NSString::from_str("Merge zones"),
                        None,
                        &NSString::from_str(""),
                    );
                }
                let item = menu.itemAtIndex(0);
                let chosen = menu.popUpMenuPositioningItem_atLocation_inView(
                    item.as_deref(),
                    NSPoint::new(x, y),
                    Some(self),
                );
                {
                    let mut c = self.ivars().ctrl.borrow_mut();
                    if let ModeState::Grid(ref mut g) = c.mode {
                        if chosen {
                            g.merge();
                        } else {
                            g.selection.clear();
                        }
                    }
                }
                self.setNeedsDisplay(true);
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let ev = Ev::from_nsevent(self, e, false);
            if ev.key.as_deref() == Some("Escape") {
                finish_editor(&self.ivars().ctrl, false);
                return;
            }
            if matches!(ev.key.as_deref(), Some("Return" | "KP_Enter"))
                || (ev.key.as_deref() == Some("s") && ev.cmd)
            {
                finish_editor(&self.ivars().ctrl, true);
                return;
            }
            let handled = {
                let mut c = self.ivars().ctrl.borrow_mut();
                match &mut c.mode {
                    ModeState::Grid(g) => g.key_press(&ev),
                    ModeState::Canvas(cv) => cv.key_press(&ev),
                }
            };
            if handled {
                self.setNeedsDisplay(true);
            } else {
                unsafe {
                    let _: () = msg_send![super(self), keyDown: e];
                }
            }
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, e: &NSEvent) {
            let ev = Ev::from_nsevent(self, e, false);
            let redraw = {
                let mut c = self.ivars().ctrl.borrow_mut();
                match &mut c.mode {
                    ModeState::Grid(g) => g.flags_changed(&ev),
                    ModeState::Canvas(_) => false,
                }
            };
            if redraw {
                self.setNeedsDisplay(true);
            }
        }
    }
);

impl EditorView {
    fn new(mtm: MainThreadMarker, ctrl: Rc<RefCell<EditorController>>) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(EditorViewIvars { ctrl });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

pub struct ZoneEditor {
    ctrl: Rc<RefCell<EditorController>>,
}

impl ZoneEditor {
    pub fn new_grid<F>(
        mtm: MainThreadMarker,
        monitor: Monitor,
        name: &str,
        info: GridInfo,
        spacing: i32,
        on_done: F,
    ) -> Self
    where
        F: FnOnce(Option<EditorResult>) + 'static,
    {
        let work = Rect::new(0, 0, monitor.workarea.w, monitor.workarea.h);
        Self::build(
            mtm,
            monitor,
            name,
            ModeState::Grid(GridState::new(work, info, spacing)),
            Box::new(on_done),
        )
    }

    pub fn new_canvas<F>(
        mtm: MainThreadMarker,
        monitor: Monitor,
        name: &str,
        info: &CanvasInfo,
        on_done: F,
    ) -> Self
    where
        F: FnOnce(Option<EditorResult>) + 'static,
    {
        let work = Rect::new(0, 0, monitor.workarea.w, monitor.workarea.h);
        Self::build(
            mtm,
            monitor,
            name,
            ModeState::Canvas(CanvasState::new(work, info)),
            Box::new(on_done),
        )
    }

    fn build(
        mtm: MainThreadMarker,
        monitor: Monitor,
        name: &str,
        mode: ModeState,
        on_done: Box<dyn FnOnce(Option<EditorResult>)>,
    ) -> Self {
        let is_canvas = matches!(mode, ModeState::Canvas(_));
        let hint = if is_canvas {
            "Drag zones to move them, drag edges or corners to resize. Tab selects the next zone, \
             arrow keys move it, ⌘+arrows resize it, Delete removes it."
        } else {
            "Click inside a zone to split it; hold Shift to split in the other direction. \
             Drag a divider to resize. Drag across zones to select them, then merge (or press M)."
        };

        let frame = global_to_cocoa(monitor.workarea, main_height(mtm));
        let ctrl = Rc::new(RefCell::new(EditorController {
            mtm,
            monitor,
            mode,
            finished: false,
            on_done: Some(on_done),
            window: None,
            area: None,
            toolbar: None,
            tb_delegate: None,
        }));

        let this = mtm.alloc::<KeyWindow>().set_ivars(());
        let w: Retained<KeyWindow> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: frame,
                styleMask: NSWindowStyleMask::Borderless,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        };
        w.setOpaque(false);
        w.setBackgroundColor(Some(&NSColor::clearColor()));
        w.setLevel(NSFloatingWindowLevel);
        unsafe {
            w.setReleasedWhenClosed(false);
        }
        w.setAcceptsMouseMovedEvents(true);
        w.setCollectionBehavior(NSWindowCollectionBehavior::MoveToActiveSpace);
        w.setTitle(&NSString::from_str(&format!("{name} - zone editor")));

        let area = EditorView::new(mtm, Rc::clone(&ctrl));
        w.setContentView(Some(&area));

        // Floating HUD toolbar panel
        let tb = NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc::<NSPanel>(),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(380.0, 160.0)),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::UtilityWindow
                | NSWindowStyleMask::HUDWindow
                | NSWindowStyleMask::Closable,
            NSBackingStoreType::Buffered,
            false,
        );
        tb.setTitle(&NSString::from_str(name));
        tb.setLevel(NSFloatingWindowLevel + 1);
        unsafe {
            tb.setReleasedWhenClosed(false);
        }
        tb.setHidesOnDeactivate(false);
        tb.setBecomesKeyOnlyIfNeeded(true);
        let tb_del = CloseDelegate::new(mtm, Rc::clone(&ctrl));
        let proto: &ProtocolObject<dyn NSWindowDelegate> = ProtocolObject::from_ref(&*tb_del);
        tb.setDelegate(Some(proto));

        let hint_lbl = ui::label(mtm, hint, Some(11.0), false, true, Some(340.0), None);
        let mut views: Vec<Retained<NSView>> =
            vec![Retained::into_super(Retained::into_super(hint_lbl))];

        if is_canvas {
            let ctrl_add = Rc::clone(&ctrl);
            let add_btn = ui::button(
                mtm,
                "+  Add zone",
                Some(Box::new(move || {
                    let (win, area) = {
                        let mut c = ctrl_add.borrow_mut();
                        if let ModeState::Canvas(ref mut cv) = c.mode {
                            cv.add_zone();
                        }
                        c.queue_draw();
                        (c.window.clone(), c.area.clone())
                    };
                    if let (Some(w), Some(a)) = (win, area) {
                        w.makeKeyWindow();
                        w.makeFirstResponder(Some(&a));
                    }
                })),
                false,
                false,
            );
            views.push(Retained::into_super(Retained::into_super(add_btn)));
        }

        let ctrl_cancel = Rc::clone(&ctrl);
        let cancel_btn = ui::button(
            mtm,
            "Cancel",
            Some(Box::new(move || finish_editor(&ctrl_cancel, false))),
            false,
            false,
        );
        let ctrl_save = Rc::clone(&ctrl);
        let save_btn = ui::button(
            mtm,
            "Save & apply",
            Some(Box::new(move || finish_editor(&ctrl_save, true))),
            true,
            false,
        );
        let btn_row = ui::hstack(mtm, &[cancel_btn.as_ref(), save_btn.as_ref()], 8.0, None);
        views.push(Retained::into_super(btn_row));

        let refs: Vec<&NSView> = views.iter().map(|v| &**v).collect();
        let box_stack = ui::vstack(mtm, &refs, 10.0, None);
        box_stack.setEdgeInsets(NSEdgeInsets {
            top: 12.0,
            left: 14.0,
            bottom: 14.0,
            right: 14.0,
        });
        tb.setContentView(Some(&box_stack));
        box_stack.layoutSubtreeIfNeeded();
        tb.setContentSize(box_stack.fittingSize());

        {
            let mut c = ctrl.borrow_mut();
            c.window = Some(w);
            c.area = Some(area);
            c.toolbar = Some(tb);
            c.tb_delegate = Some(tb_del);
        }

        Self { ctrl }
    }

    pub fn present(&self) {
        let (mtm, wa, win, area, tb) = {
            let c = self.ctrl.borrow();
            (
                c.mtm,
                c.monitor.workarea,
                c.window.clone(),
                c.area.clone(),
                c.toolbar.clone(),
            )
        };
        if let Some(ref w) = win {
            w.makeKeyAndOrderFront(None);
        }
        if let Some(ref tb) = tb {
            let size = tb.frame().size;
            let top_left = global_to_cocoa(
                Rect::from_f64(
                    wa.cx() - size.width / 2.0,
                    wa.y as f64 + 40.0,
                    size.width,
                    size.height,
                ),
                main_height(mtm),
            );
            tb.setFrame_display(NSRect::new(top_left.origin, size), true);
            tb.orderFront(None);
        }
        if let (Some(ref w), Some(ref a)) = (win, area) {
            w.makeFirstResponder(Some(a));
        }
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    }
}
