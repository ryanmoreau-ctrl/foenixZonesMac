//! Mission Control Spaces (the macOS virtual desktops).
//!
//! There is no public API for this; the private CoreGraphics/SkyLight calls below are the
//! ones window managers such as yabai and Amethyst use. Every failure falls back to 0.

use std::ffi::{CString, c_int, c_void};
use std::ptr::NonNull;
use std::sync::OnceLock;

use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};

type CGSMainConnectionIDFn = unsafe extern "C" fn() -> c_int;
type CGSGetActiveSpaceFn = unsafe extern "C" fn(c_int) -> u64;
type CGSCopyManagedDisplaySpacesFn = unsafe extern "C" fn(c_int) -> *const CFArray;

struct CgsFns {
    main_connection_id: CGSMainConnectionIDFn,
    get_active_space: CGSGetActiveSpaceFn,
    copy_managed_display_spaces: CGSCopyManagedDisplaySpacesFn,
}

// Function pointers loaded from the system framework live for the process lifetime.
unsafe impl Send for CgsFns {}
unsafe impl Sync for CgsFns {}

static CGS: OnceLock<Option<CgsFns>> = OnceLock::new();

fn cgs() -> Option<&'static CgsFns> {
    CGS.get_or_init(|| unsafe {
        let path =
            CString::new("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics").ok()?;
        let handle = libc::dlopen(path.as_ptr(), libc::RTLD_LAZY);
        if handle.is_null() {
            return None;
        }
        let s1 = CString::new("CGSMainConnectionID").ok()?;
        let s2 = CString::new("CGSGetActiveSpace").ok()?;
        let s3 = CString::new("CGSCopyManagedDisplaySpaces").ok()?;
        let p1 = libc::dlsym(handle, s1.as_ptr());
        let p2 = libc::dlsym(handle, s2.as_ptr());
        let p3 = libc::dlsym(handle, s3.as_ptr());
        if p1.is_null() || p2.is_null() || p3.is_null() {
            return None;
        }
        Some(CgsFns {
            main_connection_id: std::mem::transmute::<*mut c_void, CGSMainConnectionIDFn>(p1),
            get_active_space: std::mem::transmute::<*mut c_void, CGSGetActiveSpaceFn>(p2),
            copy_managed_display_spaces: std::mem::transmute::<
                *mut c_void,
                CGSCopyManagedDisplaySpacesFn,
            >(p3),
        })
    })
    .as_ref()
}

pub fn active_space_id() -> u64 {
    let Some(fns) = cgs() else {
        return 0;
    };
    unsafe { (fns.get_active_space)((fns.main_connection_id)()) }
}

unsafe fn dict_get_cf(dict: &CFDictionary, key: &str) -> Option<CFRetained<CFType>> {
    let k = CFString::from_str(key);
    let raw = unsafe { dict.value((&*k as *const CFString).cast()) };
    let ptr = NonNull::new(raw as *mut CFType)?;
    // CFDictionaryGetValue follows the Get rule (not owned): retain it via CFRetained::retain.
    Some(unsafe { CFRetained::retain(ptr) })
}

fn cf_to_u64(val: &CFType) -> Option<u64> {
    let num = val.downcast_ref::<CFNumber>()?;
    num.as_i64().map(|v| v as u64)
}

/// Index of the active Space in Mission Control order (0-based), like a workspace number.
pub fn current_desktop() -> usize {
    let Some(fns) = cgs() else {
        return 0;
    };
    unsafe {
        let cid = (fns.main_connection_id)();
        let active = (fns.get_active_space)(cid);
        let raw_arr = (fns.copy_managed_display_spaces)(cid);
        let Some(ptr) = NonNull::new(raw_arr as *mut CFArray) else {
            return 0;
        };
        // CGSCopyManagedDisplaySpaces follows the Copy rule (owned).
        let displays: CFRetained<CFArray> = CFRetained::from_raw(ptr);
        let n_displays = displays.count();
        for i in 0..n_displays {
            let disp_raw = displays.value_at_index(i);
            let Some(disp_ptr) = NonNull::new(disp_raw as *mut CFType) else {
                continue;
            };
            let disp_obj = CFRetained::retain(disp_ptr);
            let Some(disp_dict) = disp_obj.downcast_ref::<CFDictionary>() else {
                continue;
            };
            let Some(spaces_val) = dict_get_cf(disp_dict, "Spaces") else {
                continue;
            };
            let Some(spaces_arr) = spaces_val.downcast_ref::<CFArray>() else {
                continue;
            };
            let mut ids = Vec::new();
            let n_spaces = spaces_arr.count();
            for j in 0..n_spaces {
                let s_raw = spaces_arr.value_at_index(j);
                let Some(s_ptr) = NonNull::new(s_raw as *mut CFType) else {
                    ids.push(0);
                    continue;
                };
                let s_obj = CFRetained::retain(s_ptr);
                let sid = s_obj
                    .downcast_ref::<CFDictionary>()
                    .and_then(|sd| {
                        dict_get_cf(sd, "ManagedSpaceID")
                            .and_then(|v| cf_to_u64(&v))
                            .filter(|&id| id != 0)
                            .or_else(|| dict_get_cf(sd, "id64").and_then(|v| cf_to_u64(&v)))
                    })
                    .unwrap_or(0);
                ids.push(sid);
            }
            if let Some(pos) = ids.iter().position(|&id| id == active) {
                return pos;
            }
        }
    }
    0
}
