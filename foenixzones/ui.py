"""Small helpers for building AppKit interfaces from Python."""

import AppKit
import objc

_targets = []  # keep action targets alive (controls only hold weak references)


class _Action(AppKit.NSObject):
    def initWithCallback_(self, cb):
        self = objc.super(_Action, self).init()
        self.cb = cb
        return self

    def fire_(self, sender):
        try:
            self.cb(sender)
        except Exception:  # pragma: no cover
            import traceback
            traceback.print_exc()


def connect(control, cb):
    """``cb(sender)`` on the control's action."""
    t = _Action.alloc().initWithCallback_(cb)
    _targets.append(t)
    control.setTarget_(t)
    control.setAction_("fire:")
    return control


def no_autoresize(*views):
    for v in views:
        v.setTranslatesAutoresizingMaskIntoConstraints_(False)


def activate(*constraints):
    AppKit.NSLayoutConstraint.activateConstraints_(list(constraints))


def label(text, size=None, bold=False, secondary=False, wrap_width=None, color=None):
    if wrap_width:
        f = AppKit.NSTextField.wrappingLabelWithString_(text)
        f.setPreferredMaxLayoutWidth_(wrap_width)
    else:
        f = AppKit.NSTextField.labelWithString_(text)
    size = size or AppKit.NSFont.systemFontSize()
    f.setFont_(AppKit.NSFont.boldSystemFontOfSize_(size) if bold else AppKit.NSFont.systemFontOfSize_(size))
    if secondary:
        f.setTextColor_(AppKit.NSColor.secondaryLabelColor())
    if color is not None:
        f.setTextColor_(color)
    f.setSelectable_(False)
    return f


def button(title, cb=None, primary=False, destructive=False):
    b = AppKit.NSButton.buttonWithTitle_target_action_(title, None, None)
    if cb is not None:
        connect(b, lambda _s: cb())
    if primary:
        b.setKeyEquivalent_("\r")
    if destructive:
        try:
            b.setHasDestructiveAction_(True)
        except AttributeError:
            pass
    return b


def icon_button(symbol, tooltip, cb):
    img = AppKit.NSImage.imageWithSystemSymbolName_accessibilityDescription_(symbol, tooltip)
    b = AppKit.NSButton.buttonWithImage_target_action_(img, None, None)
    b.setBordered_(False)
    b.setToolTip_(tooltip)
    connect(b, lambda _s: cb())
    return b


def checkbox(title, on, cb=None):
    b = AppKit.NSButton.checkboxWithTitle_target_action_(title, None, None)
    b.setState_(AppKit.NSControlStateValueOn if on else AppKit.NSControlStateValueOff)
    if cb is not None:
        connect(b, lambda s: cb(s.state() == AppKit.NSControlStateValueOn))
    return b


def radio(title, on, cb=None):
    b = AppKit.NSButton.radioButtonWithTitle_target_action_(title, None, None)
    b.setState_(AppKit.NSControlStateValueOn if on else AppKit.NSControlStateValueOff)
    connect(b, lambda s: cb and cb(s.state() == AppKit.NSControlStateValueOn))
    return b


def is_on(control):
    return control.state() == AppKit.NSControlStateValueOn


def switch(on, cb=None):
    s = AppKit.NSSwitch.alloc().init()
    s.setState_(AppKit.NSControlStateValueOn if on else AppKit.NSControlStateValueOff)
    if cb is not None:
        connect(s, lambda w: cb(w.state() == AppKit.NSControlStateValueOn))
    return s


def popup(items, selected=None, cb=None):
    """``items`` = [(id, label)]. ``cb(id)``. Read the value back with ``popup_value``."""
    p = AppKit.NSPopUpButton.alloc().initWithFrame_pullsDown_(((0, 0), (200, 26)), False)
    for _id, text in items:
        p.addItemWithTitle_(text)
        p.lastItem().setRepresentedObject_(_id)
    ids = [i for i, _t in items]
    if selected in ids:
        p.selectItemAtIndex_(ids.index(selected))
    if cb is not None:
        connect(p, lambda s: cb(s.selectedItem().representedObject()))
    return p


def popup_value(p):
    item = p.selectedItem()
    return item.representedObject() if item is not None else None


class Number:
    """An integer text field with a stepper."""

    def __init__(self, value, lo, hi):
        self.field = AppKit.NSTextField.alloc().initWithFrame_(((0, 0), (60, 22)))
        fmt = AppKit.NSNumberFormatter.alloc().init()
        fmt.setMinimum_(lo)
        fmt.setMaximum_(hi)
        fmt.setAllowsFloats_(False)
        self.field.setFormatter_(fmt)
        self.field.setIntegerValue_(int(value))
        self.field.setAlignment_(AppKit.NSTextAlignmentRight)
        self.stepper = AppKit.NSStepper.alloc().init()
        self.stepper.setMinValue_(lo)
        self.stepper.setMaxValue_(hi)
        self.stepper.setIntegerValue_(int(value))
        self.stepper.setValueWraps_(False)
        connect(self.stepper, lambda s: self.field.setIntegerValue_(s.integerValue()))
        connect(self.field, lambda f: self.stepper.setIntegerValue_(f.integerValue()))
        self.view = hstack([self.field, self.stepper], spacing=2)
        no_autoresize(self.field)
        activate(self.field.widthAnchor().constraintEqualToConstant_(60))

    def get(self):
        return int(self.field.integerValue())


def text_field(text, width=220):
    f = AppKit.NSTextField.textFieldWithString_(text)
    no_autoresize(f)
    activate(f.widthAnchor().constraintEqualToConstant_(width))
    return f


def stack(views, vertical=True, spacing=8, align=None):
    s = AppKit.NSStackView.stackViewWithViews_(list(views))
    s.setOrientation_(AppKit.NSUserInterfaceLayoutOrientationVertical if vertical else
                      AppKit.NSUserInterfaceLayoutOrientationHorizontal)
    s.setSpacing_(spacing)
    if align is None:
        align = AppKit.NSLayoutAttributeLeading if vertical else AppKit.NSLayoutAttributeCenterY
    s.setAlignment_(align)
    return s


def vstack(views, spacing=8, align=None):
    return stack(views, True, spacing, align)


def hstack(views, spacing=8, align=None):
    return stack(views, False, spacing, align)


def form(rows, width=380):
    """Grid of (label, control) rows; a row may also be a single full-width view."""
    grid = AppKit.NSGridView.gridViewWithNumberOfColumns_rows_(2, 0)
    grid.setRowSpacing_(10)
    grid.setColumnSpacing_(16)
    for row in rows:
        if isinstance(row, tuple):
            text, control = row
            grid.addRowWithViews_([label(text), control])
        else:
            r = grid.addRowWithViews_([row, AppKit.NSGridCell.emptyContentView()])
            r.mergeCellsInRange_((0, 2))
    grid.columnAtIndex_(0).setXPlacement_(AppKit.NSGridCellPlacementLeading)
    grid.columnAtIndex_(1).setXPlacement_(AppKit.NSGridCellPlacementTrailing)
    grid.layoutSubtreeIfNeeded()
    size = grid.fittingSize()
    grid.setFrame_(((0, 0), (max(width, size.width), size.height)))
    return grid


def alert(message, info="", buttons=("OK",), style=None, accessory=None, window=None):
    """Run a modal alert; returns the index of the chosen button."""
    a = AppKit.NSAlert.alloc().init()
    a.setMessageText_(message)
    if info:
        a.setInformativeText_(info)
    if style is not None:
        a.setAlertStyle_(style)
    for b in buttons:
        btn = a.addButtonWithTitle_(b)
        if b in ("Delete",):
            try:
                btn.setHasDestructiveAction_(True)
            except AttributeError:
                pass
    if accessory is not None:
        a.setAccessoryView_(accessory)
        a.layout()
        try:
            a.window().setInitialFirstResponder_(accessory)
        except Exception:
            pass
    AppKit.NSApp().activateIgnoringOtherApps_(True)
    return int(a.runModal()) - AppKit.NSAlertFirstButtonReturn


def separator():
    b = AppKit.NSBox.alloc().init()
    b.setBoxType_(AppKit.NSBoxSeparator)
    return b


def card(content, padding=14):
    """Rounded group box (like a System Settings section) around ``content``."""
    box = AppKit.NSBox.alloc().init()
    box.setBoxType_(AppKit.NSBoxCustom)
    box.setCornerRadius_(8)
    box.setBorderWidth_(1)
    box.setBorderColor_(AppKit.NSColor.separatorColor())
    box.setFillColor_(AppKit.NSColor.controlBackgroundColor())
    box.setTitlePosition_(AppKit.NSNoTitle)
    box.setContentViewMargins_((0, 0))
    inner = box.contentView()
    no_autoresize(content)
    inner.addSubview_(content)
    activate(content.leadingAnchor().constraintEqualToAnchor_constant_(inner.leadingAnchor(), padding),
             content.trailingAnchor().constraintEqualToAnchor_constant_(inner.trailingAnchor(), -padding),
             content.topAnchor().constraintEqualToAnchor_constant_(inner.topAnchor(), padding * 0.7),
             content.bottomAnchor().constraintEqualToAnchor_constant_(inner.bottomAnchor(), -padding * 0.7))
    return box


class FlippedView(AppKit.NSView):
    def isFlipped(self):
        return True


def scrolling(document):
    """Vertical scroll view whose document view tracks the scroll view's width."""
    sv = AppKit.NSScrollView.alloc().initWithFrame_(((0, 0), (100, 100)))
    sv.setHasVerticalScroller_(True)
    sv.setDrawsBackground_(False)
    sv.setAutohidesScrollers_(True)
    clip = FlippedClip.alloc().initWithFrame_(((0, 0), (100, 100)))
    clip.setDrawsBackground_(False)
    sv.setContentView_(clip)
    sv.setDocumentView_(document)
    no_autoresize(document)
    activate(document.leadingAnchor().constraintEqualToAnchor_(clip.leadingAnchor()),
             document.trailingAnchor().constraintEqualToAnchor_(clip.trailingAnchor()),
             document.topAnchor().constraintEqualToAnchor_(clip.topAnchor()))
    return sv


class FlippedClip(AppKit.NSClipView):
    def isFlipped(self):
        return True


def make_app(regular=True):
    app = AppKit.NSApplication.sharedApplication()
    app.setActivationPolicy_(AppKit.NSApplicationActivationPolicyRegular if regular else
                             AppKit.NSApplicationActivationPolicyAccessory)
    _install_menu(app)
    return app


def _install_menu(app):
    """Minimal main menu so ⌘Q / ⌘W / ⌘C / ⌘V work."""
    from . import APP_NAME
    bar = AppKit.NSMenu.alloc().init()
    app_item = bar.addItemWithTitle_action_keyEquivalent_("", None, "")
    m = AppKit.NSMenu.alloc().init()
    m.addItemWithTitle_action_keyEquivalent_("Quit %s" % APP_NAME, "terminate:", "q")
    app_item.setSubmenu_(m)
    edit_item = bar.addItemWithTitle_action_keyEquivalent_("", None, "")
    e = AppKit.NSMenu.alloc().initWithTitle_("Edit")
    for title, sel, key in (("Undo", "undo:", "z"), ("Cut", "cut:", "x"), ("Copy", "copy:", "c"),
                            ("Paste", "paste:", "v"), ("Select All", "selectAll:", "a")):
        e.addItemWithTitle_action_keyEquivalent_(title, sel, key)
    edit_item.setSubmenu_(e)
    win_item = bar.addItemWithTitle_action_keyEquivalent_("", None, "")
    w = AppKit.NSMenu.alloc().initWithTitle_("Window")
    w.addItemWithTitle_action_keyEquivalent_("Close", "performClose:", "w")
    w.addItemWithTitle_action_keyEquivalent_("Minimize", "performMiniaturize:", "m")
    win_item.setSubmenu_(w)
    app.setMainMenu_(bar)
    app.setWindowsMenu_(w)


class _QuitOnClose(AppKit.NSObject):
    def applicationShouldTerminateAfterLastWindowClosed_(self, _app):
        return True

    def applicationShouldHandleReopen_hasVisibleWindows_(self, _app, _visible):
        return True


def quit_on_last_window(app):
    d = _QuitOnClose.alloc().init()
    _targets.append(d)
    app.setDelegate_(d)
