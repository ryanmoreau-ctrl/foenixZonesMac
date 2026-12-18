//! macOS integration: the system's own window tiling, and starting at login.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use objc2_core_foundation::{
    CFBoolean, CFNumber, CFPreferencesAppSynchronize, CFPreferencesCopyAppValue,
    CFPreferencesSetAppValue, CFPropertyList, CFString, kCFBooleanFalse, kCFBooleanTrue,
};
use serde_json::Value;

use crate::{APP_ID, config};

const WM_DOMAIN: &str = "com.apple.WindowManager";
const TILING_KEYS: &[&str] = &["EnableTilingByEdgeDrag", "EnableTopTilingByEdgeDrag"];

fn pref(key: &str) -> Option<bool> {
    let cf_key = CFString::from_str(key);
    let cf_domain = CFString::from_str(WM_DOMAIN);
    let val = CFPreferencesCopyAppValue(&cf_key, &cf_domain)?;
    if let Ok(b) = val.clone().downcast::<CFBoolean>() {
        return Some(b.value());
    }
    if let Ok(n) = val.downcast::<CFNumber>() {
        return n.as_i64().map(|v| v != 0);
    }
    None
}

fn set_pref(key: &str, value: Option<bool>) {
    let cf_key = CFString::from_str(key);
    let cf_domain = CFString::from_str(WM_DOMAIN);
    unsafe {
        match value {
            None => CFPreferencesSetAppValue(&cf_key, None, &cf_domain),
            Some(true) => {
                if let Some(b) = kCFBooleanTrue {
                    let pl: &CFPropertyList = b.as_ref();
                    CFPreferencesSetAppValue(&cf_key, Some(pl), &cf_domain);
                }
            }
            Some(false) => {
                if let Some(b) = kCFBooleanFalse {
                    let pl: &CFPropertyList = b.as_ref();
                    CFPreferencesSetAppValue(&cf_key, Some(pl), &cf_domain);
                }
            }
        }
    }
    CFPreferencesAppSynchronize(&cf_domain);
}

/// Temporarily turns off "Drag windows to screen edges to tile" (macOS 15+) so it does not fight zones.
#[derive(Debug, Default, Clone, Copy)]
pub struct EdgeTiling;

impl EdgeTiling {
    pub fn disable(&self) {
        let mut state = config::load_state();
        if !state.contains_key("edge-tiling") {
            // None (JSON null) = key unset (system default, i.e. on)
            let mut saved = serde_json::Map::new();
            for &k in TILING_KEYS {
                let v = match pref(k) {
                    None => Value::Null,
                    Some(b) => Value::Bool(b),
                };
                saved.insert(k.to_string(), v);
            }
            state.insert("edge-tiling".to_string(), Value::Object(saved));
            config::save_state(&state);
        }
        for &k in TILING_KEYS {
            if pref(k).unwrap_or(true) {
                set_pref(k, Some(false));
            }
        }
    }

    pub fn restore(&self) {
        let mut state = config::load_state();
        let Some(saved_val) = state.remove("edge-tiling") else {
            return;
        };
        if let Some(obj) = saved_val.as_object() {
            for (k, v) in obj {
                let val = match v {
                    Value::Null => None,
                    Value::Bool(b) => Some(*b),
                    _ => continue,
                };
                set_pref(k, val);
            }
        }
        config::save_state(&state);
    }
}

// ------------------------------------------------------------------ login item

fn launch_agent_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{APP_ID}.plist"))
}

/// Path of `foenixZones.app` when running from inside an app bundle, else `None`.
pub fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let macos_dir = exe.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let bundle = contents_dir.parent()?;
    if bundle.extension().and_then(|e| e.to_str()) == Some("app") {
        Some(bundle.to_path_buf())
    } else {
        None
    }
}

pub fn launch_command() -> Vec<String> {
    if let Some(app) = app_bundle() {
        // Launch through LaunchServices so the app keeps its Accessibility permission.
        return vec![
            "/usr/bin/open".to_string(),
            "-a".to_string(),
            app.to_string_lossy().into_owned(),
        ];
    }
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .unwrap_or_else(|| PathBuf::from("foenixzones"));
    vec![exe.to_string_lossy().into_owned()]
}

pub fn autostart_enabled() -> bool {
    launch_agent_path().exists()
}

pub fn set_autostart(enabled: bool) {
    let path = launch_agent_path();
    if !enabled {
        let _ = fs::remove_file(path);
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut dict = plist::Dictionary::new();
    dict.insert(
        "Label".to_string(),
        plist::Value::String(APP_ID.to_string()),
    );
    dict.insert(
        "ProgramArguments".to_string(),
        plist::Value::Array(
            launch_command()
                .into_iter()
                .map(plist::Value::String)
                .collect(),
        ),
    );
    dict.insert("RunAtLoad".to_string(), plist::Value::Boolean(true));
    dict.insert(
        "ProcessType".to_string(),
        plist::Value::String("Interactive".to_string()),
    );
    let _ = plist::Value::Dictionary(dict).to_file_xml(&path);
}

#[allow(dead_code)]
fn _keep_hashmap(_: HashMap<String, Option<bool>>) {}
