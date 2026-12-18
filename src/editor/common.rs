//! Shared editor helpers: layout previews and cards.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DeclaredClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSColor, NSColorSpace, NSEvent, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSLineBreakMode, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSTrackingArea, NSTrackingAreaOptions, NSView,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSAttributedString, NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString,
};

use crate::config::{ResolvedKind, ResolvedLayout};
use crate::draw::{Ctx, Rgb, accent, draw_label, rounded};
use crate::layouts::{self, Rect};
use crate::ui;

pub const CARD_W: f64 = 190.0;
pub const PREVIEW_W: f64 = 170.0;

pub fn fg() -> Rgb {
    let c = NSColor::labelColor();
    let srgb = NSColorSpace::sRGBColorSpace();
    if let Some(conv) = c.colorUsingColorSpace(&srgb) {
        (
            conv.redComponent(),
            conv.greenComponent(),
            conv.blueComponent(),
        )
    } else {
        (0.0, 0.0, 0.0)
    }
}

pub fn preview_height(work: Rect, width: f64) -> f64 {
    let aspect = work.h as f64 / work.w.max(1) as f64;
    (width * aspect.clamp(0.35, 1.4)) as i32 as f64
}

/// Thumbnail of a resolved layout for a monitor aspect ratio.
pub fn draw_preview(
    cr: &mut Ctx,
    resolved: Option<&ResolvedLayout>,
    work: Rect,
    x0: f64,
    y0: f64,
    w_box: f64,
    h_box: f64,
) {
    let col = accent();
    let f = fg();
    cr.set_source_rgba(f.0, f.1, f.2, 0.06);
    rounded(cr, x0, y0, w_box, h_box, 6.0);
    cr.fill();
    let is_blank = match resolved {
        None => true,
        Some(r) => matches!(r.kind, ResolvedKind::Blank),
    };
    if is_blank {
        draw_label(
            cr,
            "No zones",
            x0 + w_box / 2.0,
            y0 + h_box / 2.0,
            12.0,
            f,
            0.45,
            false,
        );
        return;
    }
    // Render the layout at real size then scale into the thumbnail
    let rects = layouts::zone_rects(resolved, Rect::new(0, 0, work.w, work.h));
    let sx = (w_box - 8.0) / work.w.max(1) as f64;
    let sy = (h_box - 8.0) / work.h.max(1) as f64;
    for r in rects {
        let x = x0 + 4.0 + r.x as f64 * sx;
        let y = y0 + 4.0 + r.y as f64 * sy;
        let w = (r.w as f64 * sx).max(2.0);
        let h = (r.h as f64 * sy).max(2.0);
        cr.set_source_rgba(col.0, col.1, col.2, 0.35);
        rounded(cr, x + 1.0, y + 1.0, w - 2.0, h - 2.0, 3.0);
        cr.fill_preserve();
        cr.set_source_rgba(col.0, col.1, col.2, 0.9);
        cr.set_line_width(1.0);
        cr.stroke();
    }
}

pub fn draw_text(
    text: &str,
    size: f64,
    bold: bool,
    color: &NSColor,
    origin: (f64, f64),
    width: f64,
) {
    let font = if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    };
    let para = NSMutableParagraphStyle::new();
    para.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let ns_text = NSString::from_str(text);
    let attrs: Retained<NSDictionary<NSAttributedStringKey, AnyObject>> = unsafe {
        let keys: &[&NSAttributedStringKey] = &[
            NSFontAttributeName,
            NSForegroundColorAttributeName,
            NSParagraphStyleAttributeName,
        ];
        let vals: &[&AnyObject] = &[font.as_ref(), color.as_ref(), para.as_ref()];
        NSDictionary::from_slices(keys, vals)
    };
    let attr_str = unsafe {
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &ns_text,
            Some(&attrs),
        )
    };
    attr_str.drawInRect(CGRect::new(
        CGPoint::new(origin.0, origin.1),
        CGSize::new(width, size * 1.5),
    ));
}

pub struct CardIvars {
    ph: f64,
    name: String,
    resolved: Option<ResolvedLayout>,
    work: Rect,
    selected: bool,
    badge: String,
    hover: Cell<bool>,
    on_apply: RefCell<Box<dyn FnMut()>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = CardIvars]
    pub struct CardView;

    impl CardView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _e: &NSEvent) {
            self.ivars().hover.set(true);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            self.ivars().hover.set(false);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _e: &NSEvent) {}

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let b = self.bounds();
            if p.x >= b.origin.x
                && p.x < b.origin.x + b.size.width
                && p.y >= b.origin.y
                && p.y < b.origin.y + b.size.height
            {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if let Ok(mut cb) = self.ivars().on_apply.try_borrow_mut() {
                        cb();
                    }
                }));
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let Some(mut cr) = Ctx::current() else {
                return;
            };
            let iv = self.ivars();
            let sz = self.bounds().size;
            let (w, h) = (sz.width, sz.height);
            let f = fg();
            let col = accent();
            if iv.selected {
                cr.set_source_rgba(col.0, col.1, col.2, 0.14);
            } else {
                cr.set_source_rgba(f.0, f.1, f.2, if iv.hover.get() { 0.07 } else { 0.035 });
            }
            rounded(&cr, 1.0, 1.0, w - 2.0, h - 2.0, 8.0);
            cr.fill_preserve();
            if iv.selected {
                cr.set_source_rgba(col.0, col.1, col.2, 1.0);
                cr.set_line_width(2.0);
            } else {
                cr.set_source_rgba(f.0, f.1, f.2, 0.1);
                cr.set_line_width(1.0);
            }
            cr.stroke();
            draw_preview(&mut cr, iv.resolved.as_ref(), iv.work, 10.0, 10.0, w - 20.0, iv.ph);
            draw_text(
                &iv.name,
                12.0,
                true,
                &NSColor::labelColor(),
                (10.0, 10.0 + iv.ph + 9.0),
                w - 50.0,
            );
            if !iv.badge.is_empty() {
                draw_text(
                    &iv.badge,
                    10.5,
                    false,
                    &NSColor::secondaryLabelColor(),
                    (10.0, 10.0 + iv.ph + 31.0),
                    w - 20.0,
                );
            }
        }
    }
);

impl CardView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        mtm: MainThreadMarker,
        name: String,
        resolved: Option<ResolvedLayout>,
        work: Rect,
        selected: bool,
        on_apply: Box<dyn FnMut()>,
        on_edit: Box<dyn FnMut()>,
        badge: String,
    ) -> Retained<Self> {
        let ph = preview_height(work, PREVIEW_W);
        let h = 10.0 + ph + 8.0 + 22.0 + if badge.is_empty() { 0.0 } else { 18.0 } + 8.0;
        let tip = format!("Click to apply “{name}” to this display");
        let this = mtm.alloc::<Self>().set_ivars(CardIvars {
            ph,
            name,
            resolved,
            work,
            selected,
            badge,
            hover: Cell::new(false),
            on_apply: RefCell::new(on_apply),
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(CARD_W, h));
        let card: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };

        let edit = ui::icon_button(mtm, "pencil", "Edit layout", on_edit);
        edit.setFrame(NSRect::new(
            NSPoint::new(CARD_W - 34.0, 10.0 + ph + 5.0),
            NSSize::new(24.0, 24.0),
        ));
        card.addSubview(&edit);
        card.setToolTip(Some(&NSString::from_str(&tip)));

        let ta = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
                NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveInActiveApp
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&card),
                None,
            )
        };
        card.addTrackingArea(&ta);
        card
    }
}
