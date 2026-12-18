//! Small helpers for building AppKit interfaces from Rust.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DeclaredClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSApplicationActivationPolicy,
    NSApplicationDelegate, NSBox, NSBoxType, NSButton, NSClipView, NSColor, NSControl,
    NSControlStateValueOff, NSControlStateValueOn, NSFont, NSGridCell, NSGridCellPlacement,
    NSGridView, NSImage, NSLayoutAttribute, NSLayoutConstraint, NSMenu, NSPopUpButton,
    NSScrollView, NSStackView, NSStepper, NSSwitch, NSTextAlignment, NSTextField, NSTitlePosition,
    NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::{
    NSArray, NSNumber, NSNumberFormatter, NSObject, NSObjectProtocol, NSPoint, NSRange, NSRect,
    NSSize, NSString,
};

use crate::APP_NAME;

thread_local! {
    /// Keep action targets and delegates alive (controls only hold weak references).
    static TARGETS: RefCell<Vec<Retained<NSObject>>> = const { RefCell::new(Vec::new()) };
}

pub fn keep_alive(obj: Retained<NSObject>) {
    TARGETS.with(|t| t.borrow_mut().push(obj));
}

type ActionCallback = Box<dyn FnMut(&AnyObject)>;

struct ActionIvars {
    cb: RefCell<ActionCallback>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ActionIvars]
    struct ActionTarget;

    impl ActionTarget {
        #[unsafe(method(fire:))]
        fn fire(&self, sender: &AnyObject) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Ok(mut cb) = self.ivars().cb.try_borrow_mut() {
                    cb(sender);
                }
            }));
        }
    }
);

impl ActionTarget {
    fn new<F: FnMut(&AnyObject) + 'static>(mtm: MainThreadMarker, cb: F) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(ActionIvars {
            cb: RefCell::new(Box::new(cb)),
        });
        unsafe { msg_send![super(this), init] }
    }
}

/// Connect `cb(sender)` to a control's action.
pub fn connect<C, F>(control: &C, mtm: MainThreadMarker, cb: F)
where
    C: AsRef<NSControl>,
    F: FnMut(&AnyObject) + 'static,
{
    let target = ActionTarget::new(mtm, cb);
    unsafe {
        control.as_ref().setTarget(Some(&target));
        control.as_ref().setAction(Some(sel!(fire:)));
    }
    let as_obj: Retained<NSObject> = Retained::into_super(target);
    keep_alive(as_obj);
}

pub fn no_autoresize(view: &NSView) {
    view.setTranslatesAutoresizingMaskIntoConstraints(false);
}

pub fn activate(constraints: &[Retained<NSLayoutConstraint>]) {
    let refs: Vec<&NSLayoutConstraint> = constraints.iter().map(|c| &**c).collect();
    let arr = NSArray::from_slice(&refs);
    NSLayoutConstraint::activateConstraints(&arr);
}

pub fn label(
    mtm: MainThreadMarker,
    text: &str,
    size: Option<f64>,
    bold: bool,
    secondary: bool,
    wrap_width: Option<f64>,
    color: Option<&NSColor>,
) -> Retained<NSTextField> {
    let ns = NSString::from_str(text);
    let f = if let Some(w) = wrap_width {
        let f = NSTextField::wrappingLabelWithString(&ns, mtm);
        f.setPreferredMaxLayoutWidth(w);
        f
    } else {
        NSTextField::labelWithString(&ns, mtm)
    };
    let sz = size.unwrap_or_else(NSFont::systemFontSize);
    let font = if bold {
        NSFont::boldSystemFontOfSize(sz)
    } else {
        NSFont::systemFontOfSize(sz)
    };
    f.setFont(Some(&font));
    if secondary {
        f.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    if let Some(c) = color {
        f.setTextColor(Some(c));
    }
    f.setSelectable(false);
    f
}

pub fn button(
    mtm: MainThreadMarker,
    title: &str,
    cb: Option<Box<dyn FnMut()>>,
    primary: bool,
    destructive: bool,
) -> Retained<NSButton> {
    let ns = NSString::from_str(title);
    let b = unsafe { NSButton::buttonWithTitle_target_action(&ns, None, None, mtm) };
    if let Some(mut cb) = cb {
        connect(&*b, mtm, move |_| cb());
    }
    if primary {
        b.setKeyEquivalent(&NSString::from_str("\r"));
    }
    if destructive {
        b.setHasDestructiveAction(true);
    }
    b
}

pub fn icon_button<F>(
    mtm: MainThreadMarker,
    symbol: &str,
    tooltip: &str,
    mut cb: F,
) -> Retained<NSButton>
where
    F: FnMut() + 'static,
{
    let sym = NSString::from_str(symbol);
    let desc = NSString::from_str(tooltip);
    let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&sym, Some(&desc));
    let b = if let Some(img) = img {
        unsafe { NSButton::buttonWithImage_target_action(&img, None, None, mtm) }
    } else {
        unsafe { NSButton::buttonWithTitle_target_action(&desc, None, None, mtm) }
    };
    b.setBordered(false);
    b.setToolTip(Some(&desc));
    connect(&*b, mtm, move |_| cb());
    b
}

pub fn checkbox(
    mtm: MainThreadMarker,
    title: &str,
    on: bool,
    cb: Option<Box<dyn FnMut(bool)>>,
) -> Retained<NSButton> {
    let ns = NSString::from_str(title);
    let b = unsafe { NSButton::checkboxWithTitle_target_action(&ns, None, None, mtm) };
    b.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    if let Some(mut cb) = cb {
        let btn = b.clone();
        connect(&*b, mtm, move |_| {
            cb(btn.state() == NSControlStateValueOn);
        });
    }
    b
}

pub fn radio(
    mtm: MainThreadMarker,
    title: &str,
    on: bool,
    cb: Option<Box<dyn FnMut(bool)>>,
) -> Retained<NSButton> {
    let ns = NSString::from_str(title);
    let b = unsafe { NSButton::radioButtonWithTitle_target_action(&ns, None, None, mtm) };
    b.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    let btn = b.clone();
    let mut cb = cb;
    // Always connect with `fire:` so sibling radio buttons share the same action and auto-group.
    connect(&*b, mtm, move |_| {
        if let Some(ref mut f) = cb {
            f(btn.state() == NSControlStateValueOn);
        }
    });
    b
}

pub fn is_on_button(control: &NSButton) -> bool {
    control.state() == NSControlStateValueOn
}

pub fn is_on_switch(control: &NSSwitch) -> bool {
    control.state() == NSControlStateValueOn
}

pub fn switch(
    mtm: MainThreadMarker,
    on: bool,
    cb: Option<Box<dyn FnMut(bool)>>,
) -> Retained<NSSwitch> {
    let s = NSSwitch::new(mtm);
    s.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    if let Some(mut cb) = cb {
        let sw = s.clone();
        connect(&*s, mtm, move |_| {
            cb(sw.state() == NSControlStateValueOn);
        });
    }
    s
}

/// `items` = `[(id, label)]`. Read back with [`popup_value`].
pub fn popup(
    mtm: MainThreadMarker,
    items: &[(String, String)],
    selected: Option<&str>,
    cb: Option<Box<dyn FnMut(String)>>,
) -> Retained<NSPopUpButton> {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, 26.0));
    let p = NSPopUpButton::initWithFrame_pullsDown(mtm.alloc::<NSPopUpButton>(), frame, false);
    for (id, text) in items {
        p.addItemWithTitle(&NSString::from_str(text));
        if let Some(item) = p.lastItem() {
            let id_ns = NSString::from_str(id);
            unsafe {
                item.setRepresentedObject(Some(id_ns.as_ref()));
            }
        }
    }
    if let Some(sel_id) = selected
        && let Some(idx) = items.iter().position(|(id, _)| id == sel_id)
    {
        p.selectItemAtIndex(idx as isize);
    }
    if let Some(mut cb) = cb {
        let pop = p.clone();
        connect(&*p, mtm, move |_| {
            if let Some(val) = popup_value(&pop) {
                cb(val);
            }
        });
    }
    p
}

pub fn popup_value(p: &NSPopUpButton) -> Option<String> {
    let item = p.selectedItem()?;
    let obj = item.representedObject()?;
    let s = obj.downcast::<NSString>().ok()?;
    Some(s.to_string())
}

/// An integer text field with a stepper.
pub struct NumberControl {
    pub field: Retained<NSTextField>,
    pub stepper: Retained<NSStepper>,
    pub view: Retained<NSStackView>,
}

impl NumberControl {
    pub fn new(mtm: MainThreadMarker, value: i32, lo: i32, hi: i32) -> Self {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(60.0, 22.0));
        let field = NSTextField::initWithFrame(mtm.alloc::<NSTextField>(), frame);
        let fmt = NSNumberFormatter::new();
        fmt.setMinimum(Some(&NSNumber::new_i32(lo)));
        fmt.setMaximum(Some(&NSNumber::new_i32(hi)));
        fmt.setAllowsFloats(false);
        field.setFormatter(Some(&fmt));
        field.setIntegerValue(value as isize);
        field.setAlignment(NSTextAlignment::Right);

        let stepper = NSStepper::new(mtm);
        stepper.setMinValue(lo as f64);
        stepper.setMaxValue(hi as f64);
        stepper.setIntegerValue(value as isize);
        stepper.setValueWraps(false);

        let f_clone = field.clone();
        let s_clone = stepper.clone();
        connect(&*stepper, mtm, move |_| {
            f_clone.setIntegerValue(s_clone.integerValue());
        });
        let f_clone2 = field.clone();
        let s_clone2 = stepper.clone();
        connect(&*field, mtm, move |_| {
            s_clone2.setIntegerValue(f_clone2.integerValue());
        });

        let view = hstack(mtm, &[field.as_ref(), stepper.as_ref()], 2.0, None);
        no_autoresize(&field);
        activate(&[field.widthAnchor().constraintEqualToConstant(60.0)]);

        Self {
            field,
            stepper,
            view,
        }
    }

    pub fn get(&self) -> i32 {
        self.field.integerValue() as i32
    }
}

pub fn text_field(mtm: MainThreadMarker, text: &str, width: f64) -> Retained<NSTextField> {
    let f = NSTextField::textFieldWithString(&NSString::from_str(text), mtm);
    no_autoresize(&f);
    activate(&[f.widthAnchor().constraintEqualToConstant(width)]);
    f
}

pub fn stack(
    mtm: MainThreadMarker,
    views: &[&NSView],
    vertical: bool,
    spacing: f64,
    align: Option<NSLayoutAttribute>,
) -> Retained<NSStackView> {
    let arr = NSArray::from_slice(views);
    let s = NSStackView::stackViewWithViews(&arr, mtm);
    s.setOrientation(if vertical {
        NSUserInterfaceLayoutOrientation::Vertical
    } else {
        NSUserInterfaceLayoutOrientation::Horizontal
    });
    s.setSpacing(spacing);
    let align = align.unwrap_or(if vertical {
        NSLayoutAttribute::Leading
    } else {
        NSLayoutAttribute::CenterY
    });
    s.setAlignment(align);
    s
}

pub fn vstack(
    mtm: MainThreadMarker,
    views: &[&NSView],
    spacing: f64,
    align: Option<NSLayoutAttribute>,
) -> Retained<NSStackView> {
    stack(mtm, views, true, spacing, align)
}

pub fn hstack(
    mtm: MainThreadMarker,
    views: &[&NSView],
    spacing: f64,
    align: Option<NSLayoutAttribute>,
) -> Retained<NSStackView> {
    stack(mtm, views, false, spacing, align)
}

pub enum FormRow {
    Labeled(String, Retained<NSView>),
    Full(Retained<NSView>),
}

/// Grid of `(label, control)` rows; a row may also be a single full-width view.
pub fn form(mtm: MainThreadMarker, rows: &[FormRow], width: f64) -> Retained<NSGridView> {
    let grid = NSGridView::gridViewWithNumberOfColumns_rows(2, 0, mtm);
    grid.setRowSpacing(10.0);
    grid.setColumnSpacing(16.0);
    for row in rows {
        match row {
            FormRow::Labeled(text, control) => {
                let lbl = label(mtm, text, None, false, false, None, None);
                let views: [&NSView; 2] = [lbl.as_ref(), control.as_ref()];
                let arr = NSArray::from_slice(&views);
                let _ = grid.addRowWithViews(&arr);
            }
            FormRow::Full(view) => {
                let empty = NSGridCell::emptyContentView(mtm);
                let views: [&NSView; 2] = [view.as_ref(), empty.as_ref()];
                let arr = NSArray::from_slice(&views);
                let r = grid.addRowWithViews(&arr);
                r.mergeCellsInRange(NSRange::new(0, 2));
            }
        }
    }
    grid.columnAtIndex(0)
        .setXPlacement(NSGridCellPlacement::Leading);
    grid.columnAtIndex(1)
        .setXPlacement(NSGridCellPlacement::Trailing);
    grid.layoutSubtreeIfNeeded();
    let size = grid.fittingSize();
    grid.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(width.max(size.width), size.height),
    ));
    grid
}

/// Run a modal alert; returns the 0-based index of the chosen button.
pub fn alert(
    mtm: MainThreadMarker,
    message: &str,
    info: &str,
    buttons: &[&str],
    style: Option<NSAlertStyle>,
    accessory: Option<&NSView>,
) -> isize {
    let a = NSAlert::new(mtm);
    a.setMessageText(&NSString::from_str(message));
    if !info.is_empty() {
        a.setInformativeText(&NSString::from_str(info));
    }
    if let Some(st) = style {
        a.setAlertStyle(st);
    }
    for &b in buttons {
        let btn = a.addButtonWithTitle(&NSString::from_str(b));
        if b == "Delete" {
            btn.setHasDestructiveAction(true);
        }
    }
    if let Some(acc) = accessory {
        a.setAccessoryView(Some(acc));
        a.layout();
        a.window().setInitialFirstResponder(Some(acc));
    }
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    a.runModal() - NSAlertFirstButtonReturn
}

pub fn separator(mtm: MainThreadMarker) -> Retained<NSBox> {
    let b = NSBox::new(mtm);
    b.setBoxType(NSBoxType::Separator);
    b
}

/// Rounded group box (like a System Settings section) around `content`.
pub fn card(mtm: MainThreadMarker, content: &NSView, padding: f64) -> Retained<NSBox> {
    let box_view = NSBox::new(mtm);
    box_view.setBoxType(NSBoxType::Custom);
    box_view.setCornerRadius(8.0);
    box_view.setBorderWidth(1.0);
    box_view.setBorderColor(&NSColor::separatorColor());
    box_view.setFillColor(&NSColor::controlBackgroundColor());
    box_view.setTitlePosition(NSTitlePosition::NoTitle);
    box_view.setContentViewMargins(NSSize::new(0.0, 0.0));
    if let Some(inner) = box_view.contentView() {
        no_autoresize(content);
        inner.addSubview(content);
        activate(&[
            content
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&inner.leadingAnchor(), padding),
            content
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&inner.trailingAnchor(), -padding),
            content
                .topAnchor()
                .constraintEqualToAnchor_constant(&inner.topAnchor(), padding * 0.7),
            content
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&inner.bottomAnchor(), -padding * 0.7),
        ]);
    }
    box_view
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    pub struct FlippedView;

    impl FlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl FlippedView {
    pub fn new_with_frame(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

define_class!(
    #[unsafe(super(NSClipView))]
    #[thread_kind = MainThreadOnly]
    pub struct FlippedClip;

    impl FlippedClip {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl FlippedClip {
    pub fn new_with_frame(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

/// Vertical scroll view whose document view tracks the scroll view's width.
pub fn scrolling(mtm: MainThreadMarker, document: &NSView) -> Retained<NSScrollView> {
    let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0));
    let sv = NSScrollView::initWithFrame(mtm.alloc::<NSScrollView>(), rect);
    sv.setHasVerticalScroller(true);
    sv.setDrawsBackground(false);
    sv.setAutohidesScrollers(true);
    let clip = FlippedClip::new_with_frame(mtm, rect);
    clip.setDrawsBackground(false);
    sv.setContentView(&clip);
    sv.setDocumentView(Some(document));
    no_autoresize(document);
    activate(&[
        document
            .leadingAnchor()
            .constraintEqualToAnchor(&clip.leadingAnchor()),
        document
            .trailingAnchor()
            .constraintEqualToAnchor(&clip.trailingAnchor()),
        document
            .topAnchor()
            .constraintEqualToAnchor(&clip.topAnchor()),
    ]);
    sv
}

pub fn make_app(mtm: MainThreadMarker, regular: bool) -> Retained<NSApplication> {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(if regular {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    });
    install_menu(&app, mtm);
    app
}

fn install_menu(app: &NSApplication, mtm: MainThreadMarker) {
    let bar = NSMenu::new(mtm);
    let empty = NSString::from_str("");

    let app_item = unsafe { bar.addItemWithTitle_action_keyEquivalent(&empty, None, &empty) };
    let m = NSMenu::new(mtm);
    unsafe {
        m.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str(&format!("Quit {APP_NAME}")),
            Some(sel!(terminate:)),
            &NSString::from_str("q"),
        );
    }
    app_item.setSubmenu(Some(&m));

    let edit_item = unsafe { bar.addItemWithTitle_action_keyEquivalent(&empty, None, &empty) };
    let e = NSMenu::initWithTitle(mtm.alloc::<NSMenu>(), &NSString::from_str("Edit"));
    for (title, sel_val, key) in [
        ("Undo", sel!(undo:), "z"),
        ("Cut", sel!(cut:), "x"),
        ("Copy", sel!(copy:), "c"),
        ("Paste", sel!(paste:), "v"),
        ("Select All", sel!(selectAll:), "a"),
    ] {
        unsafe {
            e.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(title),
                Some(sel_val),
                &NSString::from_str(key),
            );
        }
    }
    edit_item.setSubmenu(Some(&e));

    let win_item = unsafe { bar.addItemWithTitle_action_keyEquivalent(&empty, None, &empty) };
    let w = NSMenu::initWithTitle(mtm.alloc::<NSMenu>(), &NSString::from_str("Window"));
    unsafe {
        w.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str("Close"),
            Some(sel!(performClose:)),
            &NSString::from_str("w"),
        );
        w.addItemWithTitle_action_keyEquivalent(
            &NSString::from_str("Minimize"),
            Some(sel!(performMiniaturize:)),
            &NSString::from_str("m"),
        );
    }
    win_item.setSubmenu(Some(&w));

    app.setMainMenu(Some(&bar));
    app.setWindowsMenu(Some(&w));
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct QuitOnCloseDelegate;

    unsafe impl NSObjectProtocol for QuitOnCloseDelegate {}

    unsafe impl NSApplicationDelegate for QuitOnCloseDelegate {
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate(&self, _app: &NSApplication) -> bool {
            true
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            true
        }
    }
);

pub fn quit_on_last_window(app: &NSApplication, mtm: MainThreadMarker) {
    let this = mtm.alloc::<QuitOnCloseDelegate>().set_ivars(());
    let d: Retained<QuitOnCloseDelegate> = unsafe { msg_send![super(this), init] };
    let proto: &ProtocolObject<dyn NSApplicationDelegate> = ProtocolObject::from_ref(&*d);
    app.setDelegate(Some(proto));
    keep_alive(Retained::into_super(d));
}
