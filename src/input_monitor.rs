//! Global pointer/keyboard monitoring and hotkeys through a Quartz event tap.
//!
//! The tap observes every event; it only swallows key presses that match a registered
//! hotkey. Callbacks are deferred to the main loop so the tap itself stays fast (macOS
//! disables slow taps).

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::{Arc, Mutex};

use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventMask, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};

use crate::keys;
use crate::layouts::Direction;
use crate::mainloop::idle_add;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    LaunchEditor,
    ApplyLayout(i32),
    Move(Direction),
    Extend(Direction),
    SwitchZoneWindow(i32),
}

#[derive(Debug, Clone)]
pub enum InputEvent {
    Button {
        button: i32,
        pressed: bool,
        x: f64,
        y: f64,
    },
    Motion {
        x: f64,
        y: f64,
    },
    Key {
        name: &'static str,
        pressed: bool,
    },
    Hotkey(HotkeyAction),
}

type EventHandler = Arc<dyn Fn(InputEvent) + Send + Sync>;

struct TapInner {
    handler: EventHandler,
    hotkeys: Mutex<HashMap<(u16, u8), HotkeyAction>>,
    motion: Mutex<(bool, f64, f64)>,
    down_keys: Mutex<HashSet<&'static str>>,
    /// Raw pointer to the CFMachPort so the callback can re-enable the tap on timeout.
    tap_ptr: Mutex<usize>,
}

pub struct InputMonitor {
    inner: Arc<TapInner>,
    tap: Option<CFRetained<CFMachPort>>,
    source: Option<CFRetained<CFRunLoopSource>>,
    /// Keeps the raw pointer passed to `CGEventTapCreate` alive until `stop()`.
    user_info_raw: Option<*const TapInner>,
}

fn event_mask(types: &[CGEventType]) -> CGEventMask {
    types.iter().fold(0u64, |acc, t| acc | (1u64 << t.0))
}

fn relevant_flags() -> CGEventFlags {
    CGEventFlags::MaskShift
        | CGEventFlags::MaskControl
        | CGEventFlags::MaskAlternate
        | CGEventFlags::MaskCommand
}

impl InputMonitor {
    pub fn new<F>(handler: F) -> Self
    where
        F: Fn(InputEvent) + Send + Sync + 'static,
    {
        Self {
            inner: Arc::new(TapInner {
                handler: Arc::new(handler),
                hotkeys: Mutex::new(HashMap::new()),
                motion: Mutex::new((false, 0.0, 0.0)),
                down_keys: Mutex::new(HashSet::new()),
                tap_ptr: Mutex::new(0),
            }),
            tap: None,
            source: None,
            user_info_raw: None,
        }
    }

    pub fn clear_hotkeys(&self) {
        self.inner.hotkeys.lock().unwrap().clear();
    }

    pub fn add_hotkey(&self, accel: &str, action: HotkeyAction) -> bool {
        let Some(parsed) = keys::parse_accel(accel) else {
            return false;
        };
        self.inner.hotkeys.lock().unwrap().insert(parsed, action);
        true
    }

    pub fn start(&mut self) -> bool {
        let mask = event_mask(&[
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseUp,
            CGEventType::LeftMouseDragged,
            CGEventType::RightMouseDragged,
            CGEventType::OtherMouseDragged,
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
        ]);

        let raw = Arc::into_raw(Arc::clone(&self.inner));
        let tap = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                mask,
                Some(tap_callback),
                raw as *mut c_void,
            )
        };
        let Some(tap) = tap else {
            unsafe {
                drop(Arc::from_raw(raw));
            }
            return false;
        };

        *self.inner.tap_ptr.lock().unwrap() = (&*tap as *const CFMachPort) as usize;

        let Some(source) = CFMachPort::new_run_loop_source(None, Some(&tap), 0) else {
            tap.invalidate();
            *self.inner.tap_ptr.lock().unwrap() = 0;
            unsafe {
                drop(Arc::from_raw(raw));
            }
            return false;
        };
        if let Some(rl) = CFRunLoop::main() {
            rl.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        }
        CGEvent::tap_enable(&tap, true);

        self.tap = Some(tap);
        self.source = Some(source);
        self.user_info_raw = Some(raw);
        true
    }

    pub fn stop(&mut self) {
        if let Some(tap) = self.tap.take() {
            CGEvent::tap_enable(&tap, false);
            if let (Some(rl), Some(src)) = (CFRunLoop::main(), self.source.take()) {
                rl.remove_source(Some(&src), unsafe { kCFRunLoopCommonModes });
            }
            tap.invalidate();
            *self.inner.tap_ptr.lock().unwrap() = 0;
        }
        if let Some(raw) = self.user_info_raw.take() {
            unsafe {
                drop(Arc::from_raw(raw));
            }
        }
    }
}

impl Drop for InputMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

unsafe extern "C-unwind" fn tap_callback(
    _proxy: CGEventTapProxy,
    etype: CGEventType,
    event: NonNull<CGEvent>,
    user_info: *mut c_void,
) -> *mut CGEvent {
    if user_info.is_null() {
        return event.as_ptr();
    }
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        let inner = &*(user_info as *const TapInner);
        handle_event(inner, etype, event)
    }));
    match res {
        Ok(ptr) => ptr,
        Err(_) => event.as_ptr(),
    }
}

unsafe fn handle_event(
    inner: &TapInner,
    etype: CGEventType,
    event: NonNull<CGEvent>,
) -> *mut CGEvent {
    let ev_ref = unsafe { event.as_ref() };

    if etype == CGEventType::TapDisabledByTimeout || etype == CGEventType::TapDisabledByUserInput {
        let ptr = *inner.tap_ptr.lock().unwrap();
        if ptr != 0 {
            let tap = unsafe { &*(ptr as *const CFMachPort) };
            CGEvent::tap_enable(tap, true);
        }
        return event.as_ptr();
    }

    if etype == CGEventType::LeftMouseDragged
        || etype == CGEventType::RightMouseDragged
        || etype == CGEventType::OtherMouseDragged
    {
        let loc = CGEvent::location(Some(ev_ref));
        let mut m = inner.motion.lock().unwrap();
        m.1 = loc.x;
        m.2 = loc.y;
        if !m.0 {
            m.0 = true;
            let handler = Arc::clone(&inner.handler);
            drop(m);
            unsafe {
                Arc::increment_strong_count(inner as *const TapInner);
                let arc = Arc::from_raw(inner as *const TapInner);
                idle_add(move || {
                    let (x, y) = {
                        let mut st = arc.motion.lock().unwrap();
                        st.0 = false;
                        (st.1, st.2)
                    };
                    handler(InputEvent::Motion { x, y });
                });
            }
        }
        return event.as_ptr();
    }

    if etype == CGEventType::LeftMouseDown
        || etype == CGEventType::LeftMouseUp
        || etype == CGEventType::RightMouseDown
        || etype == CGEventType::RightMouseUp
        || etype == CGEventType::OtherMouseDown
        || etype == CGEventType::OtherMouseUp
    {
        let loc = CGEvent::location(Some(ev_ref));
        let pressed = etype == CGEventType::LeftMouseDown
            || etype == CGEventType::RightMouseDown
            || etype == CGEventType::OtherMouseDown;
        let button = if etype == CGEventType::LeftMouseDown || etype == CGEventType::LeftMouseUp {
            1
        } else if etype == CGEventType::RightMouseDown || etype == CGEventType::RightMouseUp {
            3
        } else {
            let n =
                CGEvent::integer_value_field(Some(ev_ref), CGEventField::MouseEventButtonNumber);
            if n != 2 {
                return event.as_ptr(); // back/forward buttons
            }
            2
        };
        let handler = Arc::clone(&inner.handler);
        idle_add(move || {
            handler(InputEvent::Button {
                button,
                pressed,
                x: loc.x,
                y: loc.y,
            });
        });
        return event.as_ptr();
    }

    let code =
        CGEvent::integer_value_field(Some(ev_ref), CGEventField::KeyboardEventKeycode) as u16;
    let name = keys::keycode_name(code);

    if etype == CGEventType::FlagsChanged {
        let Some(name) = name else {
            return event.as_ptr();
        };
        let Some(flag) = keys::modifier_flag(name) else {
            return event.as_ptr();
        };
        let mut down = inner.down_keys.lock().unwrap();
        // The flags only say whether *a* key of this kind is down; track keys individually.
        let mut pressed = !down.contains(name);
        if !CGEvent::flags(Some(ev_ref)).contains(flag) {
            pressed = false;
        }
        if pressed {
            down.insert(name);
        } else {
            down.remove(name);
        }
        drop(down);
        let handler = Arc::clone(&inner.handler);
        idle_add(move || {
            handler(InputEvent::Key { name, pressed });
        });
        return event.as_ptr();
    }

    let pressed = etype == CGEventType::KeyDown;
    if pressed {
        let autorepeat =
            CGEvent::integer_value_field(Some(ev_ref), CGEventField::KeyboardEventAutorepeat) != 0;
        let mods = keys::flags_to_mods(CGEvent::flags(Some(ev_ref)) & relevant_flags());
        let matched = inner.hotkeys.lock().unwrap().get(&(code, mods)).copied();
        if let Some(action) = matched {
            if !autorepeat {
                let handler = Arc::clone(&inner.handler);
                idle_add(move || {
                    handler(InputEvent::Hotkey(action));
                });
            }
            return ptr::null_mut(); // swallow
        }
    }

    if let Some(name) = name {
        let handler = Arc::clone(&inner.handler);
        idle_add(move || {
            handler(InputEvent::Key { name, pressed });
        });
    }
    event.as_ptr()
}
