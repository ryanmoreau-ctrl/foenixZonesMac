//! Click-through translucent window that draws the zones of one monitor.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::{DeclaredClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSStatusWindowLevel, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::config::Settings;
use crate::draw::{Ctx, Rgb, accent, draw_label, is_dark, parse_color};
use crate::layouts::Rect;
use crate::mainloop;
use crate::monitors::{Monitor, global_to_cocoa, main_height};

/// `(highlight, inactive, border, number)` RGB tuples.
pub fn theme_colors(settings: &Settings, mtm: MainThreadMarker) -> (Rgb, Rgb, Rgb, Rgb) {
    if settings.use_system_theme {
        let highlight = accent();
        if is_dark(mtm) {
            return (
                highlight,
                (0.13, 0.13, 0.13),
                (0.35, 0.35, 0.35),
                (1.0, 1.0, 1.0),
            );
        }
        return (
            highlight,
            (0.96, 0.99, 1.0),
            (1.0, 1.0, 1.0),
            (0.0, 0.0, 0.0),
        );
    }
    (
        parse_color(&settings.zone_highlight_color, (0.0, 0.55, 1.0)),
        parse_color(&settings.zone_color, (0.96, 0.99, 1.0)),
        parse_color(&settings.zone_border_color, (1.0, 1.0, 1.0)),
        parse_color(&settings.zone_number_color, (0.0, 0.0, 0.0)),
    )
}

/// Draw zone rectangles (global coordinates) on a drawing context.
#[allow(clippy::too_many_arguments)]
pub fn draw_zones(
    cr: &mut Ctx,
    rects: &[Rect],
    highlighted: &HashSet<usize>,
    settings: &Settings,
    mtm: MainThreadMarker,
    origin: (i32, i32),
    scale: f64,
    numbers: bool,
    opacity: Option<i32>,
) {
    let (hl, inactive, border, number) = theme_colors(settings, mtm);
    let alpha = opacity.unwrap_or(settings.highlight_opacity) as f64 / 100.0;
    let (ox, oy) = origin;
    for (i, r) in rects.iter().enumerate() {
        let x = (r.x - ox) as f64 / scale;
        let y = (r.y - oy) as f64 / scale;
        let w = r.w as f64 / scale;
        let h = r.h as f64 / scale;
        let is_hl = highlighted.contains(&i);
        let fill_col = if is_hl { hl } else { inactive };
        cr.set_source_rgba(fill_col.0, fill_col.1, fill_col.2, alpha);
        cr.rectangle(x, y, w, h);
        cr.fill();
        let stroke_col = if is_hl { hl } else { border };
        cr.set_source_rgba(
            stroke_col.0,
            stroke_col.1,
            stroke_col.2,
            (alpha + 0.4).min(1.0),
        );
        cr.set_line_width(if is_hl { 2.0 } else { 1.0 });
        cr.rectangle(x + 0.5, y + 0.5, w - 1.0, h - 1.0);
        cr.stroke();
        if numbers && settings.show_zone_number && w > 20.0 && h > 20.0 {
            let size = ((w.min(h) / 6.0) as i32).clamp(10, 48) as f64;
            draw_label(
                cr,
                &(i + 1).to_string(),
                x + w / 2.0,
                y + h / 2.0,
                size,
                number,
                (alpha + 0.5).min(1.0),
                true,
            );
        }
    }
}

struct OverlayState {
    monitor: Monitor,
    settings: Settings,
    rects: Vec<Rect>,
    highlighted: HashSet<usize>,
    fade_id: Option<u64>,
}

struct ZoneViewIvars {
    state: Rc<RefCell<OverlayState>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ZoneViewIvars]
    struct ZoneView;

    impl ZoneView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let Some(mut cr) = Ctx::current() else {
                return;
            };
            let mtm = self.mtm();
            let st = self.ivars().state.borrow();
            let g = st.monitor.geometry;
            draw_zones(
                &mut cr,
                &st.rects,
                &st.highlighted,
                &st.settings,
                mtm,
                (g.x, g.y),
                1.0,
                true,
                None,
            );
        }
    }
);

impl ZoneView {
    fn new(mtm: MainThreadMarker, state: Rc<RefCell<OverlayState>>) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(ZoneViewIvars { state });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

pub struct ZoneOverlay {
    state: Rc<RefCell<OverlayState>>,
    window: Retained<NSWindow>,
    view: Retained<ZoneView>,
    mtm: MainThreadMarker,
}

impl ZoneOverlay {
    pub fn new(monitor: Monitor, settings: Settings, mtm: MainThreadMarker) -> Self {
        let frame = global_to_cocoa(monitor.geometry, main_height(mtm));
        let state = Rc::new(RefCell::new(OverlayState {
            monitor,
            settings,
            rects: Vec::new(),
            highlighted: HashSet::new(),
            fade_id: None,
        }));

        let w = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc::<NSWindow>(),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        w.setOpaque(false);
        w.setBackgroundColor(Some(&NSColor::clearColor()));
        w.setIgnoresMouseEvents(true);
        w.setHasShadow(false);
        w.setLevel(NSStatusWindowLevel);
        unsafe {
            w.setReleasedWhenClosed(false);
        }
        w.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );

        let view = ZoneView::new(mtm, Rc::clone(&state));
        w.setContentView(Some(&view));

        Self {
            state,
            window: w,
            view,
            mtm,
        }
    }

    pub fn update_settings(&self, settings: Settings) {
        self.state.borrow_mut().settings = settings;
        self.queue_draw();
    }

    pub fn place(&self) {
        let geo = self.state.borrow().monitor.geometry;
        let frame = global_to_cocoa(geo, main_height(self.mtm));
        self.window.setFrame_display(frame, false);
    }

    pub fn queue_draw(&self) {
        self.view.setNeedsDisplay(true);
    }

    pub fn highlighted(&self) -> HashSet<usize> {
        self.state.borrow().highlighted.clone()
    }

    pub fn set_zones(&self, rects: Vec<Rect>, highlighted: impl IntoIterator<Item = usize>) {
        {
            let mut st = self.state.borrow_mut();
            st.rects = rects;
            st.highlighted = highlighted.into_iter().collect();
        }
        self.queue_draw();
    }

    pub fn set_highlight(&self, highlighted: impl IntoIterator<Item = usize>) {
        let new_set: HashSet<usize> = highlighted.into_iter().collect();
        let changed = {
            let mut st = self.state.borrow_mut();
            if st.highlighted != new_set {
                st.highlighted = new_set;
                true
            } else {
                false
            }
        };
        if changed {
            self.queue_draw();
        }
    }

    pub fn show_zones(&self) {
        self.cancel_fade();
        self.window.setAlphaValue(1.0);
        if !self.window.isVisible() {
            self.window.orderFrontRegardless();
        }
    }

    pub fn hide_zones(&self) {
        self.cancel_fade();
        self.window.orderOut(None);
    }

    pub fn flash(&self, duration_ms: u64) {
        self.state.borrow_mut().highlighted.clear();
        self.show_zones();
        let steps: i32 = 10;
        let mut n: i32 = 0;
        let win = self.window.clone();
        let state = Rc::clone(&self.state);
        let tick_ms = (duration_ms / (steps as u64 + 4)).max(10);
        let sid = mainloop::timeout_add(tick_ms, move || {
            n += 1;
            if n <= 4 {
                return true; // hold
            }
            let left = steps - (n - 4);
            if left <= 0 {
                state.borrow_mut().fade_id = None;
                win.orderOut(None);
                win.setAlphaValue(1.0);
                return false;
            }
            win.setAlphaValue(left as f64 / steps as f64);
            true
        });
        self.state.borrow_mut().fade_id = Some(sid);
    }

    fn cancel_fade(&self) {
        let sid = self.state.borrow_mut().fade_id.take();
        if let Some(id) = sid {
            mainloop::source_remove(id);
        }
    }

    pub fn destroy(&self) {
        self.cancel_fade();
        self.window.orderOut(None);
        self.window.close();
    }
}
