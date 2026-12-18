//! A small cairo-like drawing context over CoreGraphics, for flipped (top-left origin) NSViews.

use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSAttributedStringNSStringDrawing, NSColor, NSColorSpace, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSGraphicsContext,
};
use objc2_core_foundation::{CFRetained, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGContext, CGMutablePath, CGPath};
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringKey, NSDictionary, NSString,
};

pub type Rgb = (f64, f64, f64);

pub struct Ctx {
    pub cg: CFRetained<CGContext>,
    pub rgba: (f64, f64, f64, f64),
    pub path: CFRetained<CGMutablePath>,
}

impl Ctx {
    pub fn current() -> Option<Self> {
        let gc = NSGraphicsContext::currentContext()?;
        let cg = gc.CGContext();
        Some(Self::new(cg.into()))
    }

    pub fn new(cg: CFRetained<CGContext>) -> Self {
        Self {
            cg,
            rgba: (0.0, 0.0, 0.0, 1.0),
            path: CGMutablePath::new(),
        }
    }

    // ---- state
    pub fn set_source_rgba(&mut self, r: f64, g: f64, b: f64, a: f64) {
        self.rgba = (r, g, b, a);
        CGContext::set_rgb_fill_color(Some(&self.cg), r, g, b, a);
        CGContext::set_rgb_stroke_color(Some(&self.cg), r, g, b, a);
    }

    pub fn set_source_rgb(&mut self, r: f64, g: f64, b: f64) {
        self.set_source_rgba(r, g, b, 1.0);
    }

    pub fn set_line_width(&self, w: f64) {
        CGContext::set_line_width(Some(&self.cg), w);
    }

    pub fn set_dash(&self, dashes: &[CGFloat], offset: CGFloat) {
        unsafe {
            if dashes.is_empty() {
                CGContext::set_line_dash(Some(&self.cg), offset, ptr::null(), 0);
            } else {
                CGContext::set_line_dash(Some(&self.cg), offset, dashes.as_ptr(), dashes.len());
            }
        }
    }

    pub fn scale(&self, sx: f64, sy: f64) {
        CGContext::scale_ctm(Some(&self.cg), sx, sy);
    }

    // ---- paths
    pub fn new_path(&mut self) {
        self.path = CGMutablePath::new();
    }

    pub fn rectangle(&self, x: f64, y: f64, w: f64, h: f64) {
        let rect = CGRect::new(CGPoint::new(x, y), CGSize::new(w, h));
        unsafe {
            CGMutablePath::add_rect(Some(&self.path), ptr::null(), rect);
        }
    }

    pub fn rounded_rectangle(&self, x: f64, y: f64, w: f64, h: f64, r: f64) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let rect = CGRect::new(CGPoint::new(x, y), CGSize::new(w, h));
        unsafe {
            CGMutablePath::add_rounded_rect(Some(&self.path), ptr::null(), rect, r, r);
        }
    }

    pub fn move_to(&self, x: f64, y: f64) {
        unsafe {
            CGMutablePath::move_to_point(Some(&self.path), ptr::null(), x, y);
        }
    }

    pub fn line_to(&self, x: f64, y: f64) {
        unsafe {
            CGMutablePath::add_line_to_point(Some(&self.path), ptr::null(), x, y);
        }
    }

    pub fn arc(&self, cx: f64, cy: f64, r: f64, a1: f64, a2: f64) {
        unsafe {
            CGMutablePath::add_arc(Some(&self.path), ptr::null(), cx, cy, r, a1, a2, false);
        }
    }

    pub fn close_path(&self) {
        CGMutablePath::close_subpath(Some(&self.path));
    }

    // ---- painting
    pub fn fill(&mut self) {
        self.fill_preserve();
        self.new_path();
    }

    pub fn fill_preserve(&self) {
        let p: &CGPath = self.path.as_ref();
        CGContext::add_path(Some(&self.cg), Some(p));
        CGContext::fill_path(Some(&self.cg));
    }

    pub fn stroke(&mut self) {
        let p: &CGPath = self.path.as_ref();
        CGContext::add_path(Some(&self.cg), Some(p));
        CGContext::stroke_path(Some(&self.cg));
        self.new_path();
    }

    pub fn clear(&self) {
        let b = CGContext::clip_bounding_box(Some(&self.cg));
        CGContext::clear_rect(Some(&self.cg), b);
    }

    pub fn paint(&self) {
        let b = CGContext::clip_bounding_box(Some(&self.cg));
        CGContext::fill_rect(Some(&self.cg), b);
    }
}

pub fn rounded(cr: &Ctx, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.rounded_rectangle(x, y, w, h, r);
}

pub fn nscolor(rgb: Rgb, alpha: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(rgb.0, rgb.1, rgb.2, alpha)
}

/// Centered text; must be called while drawing in a flipped `NSGraphicsContext`.
#[allow(clippy::too_many_arguments)]
pub fn draw_label(
    _cr: &Ctx,
    text: &str,
    cx: f64,
    cy: f64,
    size: f64,
    rgb: Rgb,
    alpha: f64,
    bold: bool,
) -> (f64, f64) {
    let font = if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    };
    let color = nscolor(rgb, alpha);
    let ns_text = NSString::from_str(text);
    let attrs: Retained<NSDictionary<NSAttributedStringKey, AnyObject>> = unsafe {
        let keys: &[&NSAttributedStringKey] =
            &[NSFontAttributeName, NSForegroundColorAttributeName];
        let vals: &[&AnyObject] = &[font.as_ref(), color.as_ref()];
        NSDictionary::from_slices(keys, vals)
    };
    let attr_str = unsafe {
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &ns_text,
            Some(&attrs),
        )
    };
    let sz = attr_str.size();
    attr_str.drawAtPoint(CGPoint::new(cx - sz.width / 2.0, cy - sz.height / 2.0));
    (sz.width, sz.height)
}

pub fn accent() -> Rgb {
    let c = NSColor::controlAccentColor();
    let srgb = NSColorSpace::sRGBColorSpace();
    if let Some(conv) = c.colorUsingColorSpace(&srgb) {
        (
            conv.redComponent(),
            conv.greenComponent(),
            conv.blueComponent(),
        )
    } else {
        (0.0, 0.55, 1.0)
    }
}

pub fn is_dark(mtm: MainThreadMarker) -> bool {
    let app = NSApplication::sharedApplication(mtm);
    let eff = app.effectiveAppearance();
    let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
    if let Some(best) = eff.bestMatchFromAppearancesWithNames(&names) {
        unsafe { best.isEqualToString(NSAppearanceNameDarkAqua) }
    } else {
        false
    }
}

pub fn parse_color(hexstr: &str, fallback: Rgb) -> Rgb {
    let h = hexstr.trim().trim_start_matches('#');
    let expanded: String = if h.len() == 3 {
        h.chars().flat_map(|c| [c, c]).collect()
    } else if h.len() == 6 {
        h.to_string()
    } else {
        return fallback;
    };
    let r = u8::from_str_radix(&expanded[0..2], 16);
    let g = u8::from_str_radix(&expanded[2..4], 16);
    let b = u8::from_str_radix(&expanded[4..6], 16);
    match (r, g, b) {
        (Ok(r), Ok(g), Ok(b)) => (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0),
        _ => fallback,
    }
}
