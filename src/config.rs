//! Configuration storage.
//!
//! All state lives as JSON in `~/Library/Application Support/foenixZones` (override with
//! `FOENIXZONES_CONFIG_DIR`). File names and the layout JSON schema follow the
//! FancyZones conventions so layouts exported from Windows can be imported.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use tempfile::Builder;
use uuid::Uuid;

use crate::layouts;

pub const SETTINGS_FILE: &str = "settings.json";
pub const CUSTOM_LAYOUTS_FILE: &str = "custom-layouts.json";
pub const APPLIED_LAYOUTS_FILE: &str = "applied-layouts.json";
pub const LAYOUT_HOTKEYS_FILE: &str = "layout-hotkeys.json";
pub const LAYOUT_TEMPLATES_FILE: &str = "layout-templates.json";
pub const DEFAULT_LAYOUTS_FILE: &str = "default-layouts.json";
pub const APP_ZONE_HISTORY_FILE: &str = "app-zone-history.json";
pub const STATE_FILE: &str = "state.json";

// Overlapping zones algorithms
pub const OVERLAP_SMALLEST: i32 = 0;
pub const OVERLAP_LARGEST: i32 = 1;
pub const OVERLAP_POSITIONAL: i32 = 2;
pub const OVERLAP_CLOSEST_CENTER: i32 = 3;

pub const SIXTEEN_GRID_UUID: &str = "{04C1C28F-A9AB-4B56-A09E-77C9EB8329E6}";

fn default_true() -> bool {
    true
}
fn default_activation_key() -> String {
    "shift".to_string()
}
fn default_zone_highlight_color() -> String {
    "#008CFF".to_string()
}
fn default_zone_color() -> String {
    "#F5FCFF".to_string()
}
fn default_zone_border_color() -> String {
    "#FFFFFF".to_string()
}
fn default_zone_number_color() -> String {
    "#000000".to_string()
}
fn default_highlight_opacity() -> i32 {
    50
}
fn default_next_tab_hotkey() -> String {
    "<Control><Alt>Page_Down".to_string()
}
fn default_prev_tab_hotkey() -> String {
    "<Control><Alt>Page_Up".to_string()
}
fn default_editor_hotkey() -> String {
    "<Control><Alt><Super>grave".to_string()
}
fn default_sensitivity() -> i32 {
    20
}
fn default_zone_count() -> i32 {
    3
}

/// Deserialize an integer leniently from either an integer or float JSON number.
fn de_i32_lenient<'de, D>(deserializer: D) -> Result<i32, D::Error>
where
    D: Deserializer<'de>,
{
    let v = f64::deserialize(deserializer)?;
    Ok(v.round_ties_even() as i32)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    // Zone activation
    #[serde(default = "default_true")]
    pub shift_drag: bool,
    /// Key held to show zones while dragging: "shift", "ctrl", "alt" (Option) or "cmd".
    #[serde(default = "default_activation_key")]
    pub activation_key: String,
    #[serde(default)]
    pub mouse_switch: bool,
    #[serde(default)]
    pub mouse_middle_click_spanning: bool,
    #[serde(default)]
    pub show_on_all_monitors: bool,
    #[serde(default)]
    pub span_zones_across_monitors: bool,
    #[serde(default)]
    pub overlapping_zones_algorithm: i32,
    // Zone appearance
    #[serde(default = "default_true")]
    pub use_system_theme: bool,
    #[serde(default = "default_zone_highlight_color")]
    pub zone_highlight_color: String,
    #[serde(default = "default_zone_color")]
    pub zone_color: String,
    #[serde(default = "default_zone_border_color")]
    pub zone_border_color: String,
    #[serde(default = "default_zone_number_color")]
    pub zone_number_color: String,
    #[serde(default = "default_highlight_opacity")]
    pub highlight_opacity: i32,
    #[serde(default = "default_true")]
    pub show_zone_number: bool,
    // Window behaviour
    #[serde(default = "default_true")]
    pub display_or_workarea_change_move_windows: bool,
    #[serde(default)]
    pub zone_set_change_move_windows: bool,
    #[serde(default)]
    pub app_last_zone_move_windows: bool,
    #[serde(default)]
    pub open_window_on_active_monitor: bool,
    #[serde(default)]
    pub restore_size: bool,
    #[serde(default)]
    pub allow_child_windows_snapping: bool,
    /// Turn off macOS's own "drag windows to screen edges to tile" while foenixZones runs.
    #[serde(default = "default_true")]
    pub disable_macos_edge_tiling: bool,
    // Keyboard snapping
    #[serde(default)]
    pub override_snap_hotkeys: bool,
    #[serde(default)]
    pub move_windows_based_on_position: bool,
    #[serde(default)]
    pub move_windows_across_monitors: bool,
    // Window switching
    #[serde(default = "default_true")]
    pub window_switching: bool,
    #[serde(default = "default_next_tab_hotkey")]
    pub next_tab_hotkey: String,
    #[serde(default = "default_prev_tab_hotkey")]
    pub prev_tab_hotkey: String,
    // Layout switching
    #[serde(default = "default_true")]
    pub quick_layout_switch: bool,
    #[serde(default = "default_true")]
    pub flash_zones_on_quick_switch: bool,
    // Editor
    #[serde(default = "default_editor_hotkey")]
    pub editor_hotkey: String,
    #[serde(default = "default_true")]
    pub use_cursor_monitor_for_editor: bool,
    // Excluded apps, one per line (matched against bundle id, app name, executable)
    #[serde(default)]
    pub excluded_apps: String,
    #[serde(default = "default_true")]
    pub show_tray_icon: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            shift_drag: true,
            activation_key: default_activation_key(),
            mouse_switch: false,
            mouse_middle_click_spanning: false,
            show_on_all_monitors: false,
            span_zones_across_monitors: false,
            overlapping_zones_algorithm: OVERLAP_SMALLEST,
            use_system_theme: true,
            zone_highlight_color: default_zone_highlight_color(),
            zone_color: default_zone_color(),
            zone_border_color: default_zone_border_color(),
            zone_number_color: default_zone_number_color(),
            highlight_opacity: default_highlight_opacity(),
            show_zone_number: true,
            display_or_workarea_change_move_windows: true,
            zone_set_change_move_windows: false,
            app_last_zone_move_windows: false,
            open_window_on_active_monitor: false,
            restore_size: false,
            allow_child_windows_snapping: false,
            disable_macos_edge_tiling: true,
            override_snap_hotkeys: false,
            move_windows_based_on_position: false,
            move_windows_across_monitors: false,
            window_switching: true,
            next_tab_hotkey: default_next_tab_hotkey(),
            prev_tab_hotkey: default_prev_tab_hotkey(),
            quick_layout_switch: true,
            flash_zones_on_quick_switch: true,
            editor_hotkey: default_editor_hotkey(),
            use_cursor_monitor_for_editor: true,
            excluded_apps: String::new(),
            show_tray_icon: true,
        }
    }
}

impl Settings {
    pub fn excluded_apps_list(&self) -> Vec<String> {
        self.excluded_apps
            .lines()
            .map(|l| l.trim().to_lowercase())
            .filter(|l| !l.is_empty())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridInfo {
    pub rows: usize,
    pub columns: usize,
    #[serde(rename = "rows-percentage")]
    pub rows_percentage: Vec<i32>,
    #[serde(rename = "columns-percentage")]
    pub columns_percentage: Vec<i32>,
    #[serde(rename = "cell-child-map")]
    pub cell_child_map: Vec<Vec<usize>>,
    #[serde(
        rename = "show-spacing",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub show_spacing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub spacing: Option<i32>,
    #[serde(
        rename = "sensitivity-radius",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub sensitivity_radius: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasZone {
    #[serde(rename = "X", deserialize_with = "de_i32_lenient")]
    pub x: i32,
    #[serde(rename = "Y", deserialize_with = "de_i32_lenient")]
    pub y: i32,
    #[serde(deserialize_with = "de_i32_lenient")]
    pub width: i32,
    #[serde(deserialize_with = "de_i32_lenient")]
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasInfo {
    #[serde(rename = "ref-width", default, deserialize_with = "de_i32_lenient")]
    pub ref_width: i32,
    #[serde(rename = "ref-height", default, deserialize_with = "de_i32_lenient")]
    pub ref_height: i32,
    #[serde(default)]
    pub zones: Vec<CanvasZone>,
    #[serde(
        rename = "sensitivity-radius",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub sensitivity_radius: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "info")]
pub enum CustomLayoutContent {
    #[serde(rename = "grid")]
    Grid(GridInfo),
    #[serde(rename = "canvas")]
    Canvas(CanvasInfo),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomLayout {
    pub uuid: String,
    #[serde(default)]
    pub name: String,
    #[serde(flatten)]
    pub content: CustomLayoutContent,
}

impl CustomLayout {
    pub fn layout_type(&self) -> &'static str {
        match self.content {
            CustomLayoutContent::Grid(_) => "grid",
            CustomLayoutContent::Canvas(_) => "canvas",
        }
    }

    pub fn sensitivity_radius(&self) -> i32 {
        match &self.content {
            CustomLayoutContent::Grid(g) => g.sensitivity_radius.unwrap_or(20),
            CustomLayoutContent::Canvas(c) => c.sensitivity_radius.unwrap_or(20),
        }
    }

    pub fn set_sensitivity_radius(&mut self, val: i32) {
        match &mut self.content {
            CustomLayoutContent::Grid(g) => g.sensitivity_radius = Some(val),
            CustomLayoutContent::Canvas(c) => c.sensitivity_radius = Some(val),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateEntry {
    #[serde(rename = "type")]
    pub layout_type: String,
    #[serde(rename = "zone-count", default = "default_zone_count")]
    pub zone_count: i32,
    #[serde(rename = "show-spacing", default)]
    pub show_spacing: bool,
    #[serde(default)]
    pub spacing: i32,
    #[serde(rename = "sensitivity-radius", default = "default_sensitivity")]
    pub sensitivity_radius: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppliedLayout {
    pub uuid: Option<String>,
    #[serde(rename = "type")]
    pub layout_type: String,
    #[serde(rename = "show-spacing", default)]
    pub show_spacing: bool,
    #[serde(default)]
    pub spacing: i32,
    #[serde(rename = "zone-count", default)]
    pub zone_count: i32,
    #[serde(rename = "sensitivity-radius", default = "default_sensitivity")]
    pub sensitivity_radius: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeviceKey {
    pub monitor: String,
    #[serde(rename = "virtual-desktop", default)]
    pub virtual_desktop: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppliedEntry {
    pub device: DeviceKey,
    #[serde(rename = "applied-layout")]
    pub applied_layout: AppliedLayout,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HotkeyEntry {
    pub key: i32,
    #[serde(rename = "layout-id")]
    pub layout_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DefaultLayoutRef {
    #[serde(rename = "type")]
    pub layout_type: String,
    pub uuid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DefaultLayouts {
    pub horizontal: DefaultLayoutRef,
    pub vertical: DefaultLayoutRef,
}

impl Default for DefaultLayouts {
    fn default() -> Self {
        Self {
            horizontal: DefaultLayoutRef {
                layout_type: "custom".to_string(),
                uuid: Some(SIXTEEN_GRID_UUID.to_string()),
            },
            vertical: DefaultLayoutRef {
                layout_type: "rows".to_string(),
                uuid: None,
            },
        }
    }
}

pub fn default_layout_for_orient(orient: &str) -> DefaultLayoutRef {
    let d = DefaultLayouts::default();
    if orient == "vertical" {
        d.vertical
    } else {
        d.horizontal
    }
}

pub fn fallback_template(orient: &str) -> &'static str {
    if orient == "vertical" {
        "rows"
    } else {
        "priority-grid"
    }
}

pub fn default_templates() -> Vec<TemplateEntry> {
    vec![
        TemplateEntry {
            layout_type: "blank".to_string(),
            zone_count: 0,
            show_spacing: false,
            spacing: 0,
            sensitivity_radius: 20,
        },
        TemplateEntry {
            layout_type: "focus".to_string(),
            zone_count: 3,
            show_spacing: false,
            spacing: 0,
            sensitivity_radius: 20,
        },
        TemplateEntry {
            layout_type: "columns".to_string(),
            zone_count: 3,
            show_spacing: true,
            spacing: 16,
            sensitivity_radius: 20,
        },
        TemplateEntry {
            layout_type: "rows".to_string(),
            zone_count: 3,
            show_spacing: true,
            spacing: 16,
            sensitivity_radius: 20,
        },
        TemplateEntry {
            layout_type: "grid".to_string(),
            zone_count: 4,
            show_spacing: true,
            spacing: 16,
            sensitivity_radius: 20,
        },
        TemplateEntry {
            layout_type: "priority-grid".to_string(),
            zone_count: 3,
            show_spacing: true,
            spacing: 16,
            sensitivity_radius: 20,
        },
    ]
}

pub fn bundled_custom_layouts() -> Vec<CustomLayout> {
    vec![CustomLayout {
        uuid: SIXTEEN_GRID_UUID.to_string(),
        name: "16 grid".to_string(),
        content: CustomLayoutContent::Grid(GridInfo {
            rows: 4,
            columns: 4,
            rows_percentage: vec![2500, 2500, 2500, 2500],
            columns_percentage: vec![2500, 2500, 2500, 2500],
            cell_child_map: vec![
                vec![0, 1, 2, 3],
                vec![4, 5, 6, 7],
                vec![8, 9, 10, 11],
                vec![12, 13, 14, 15],
            ],
            show_spacing: Some(false),
            spacing: Some(16),
            sensitivity_radius: Some(20),
        }),
    }]
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedKind {
    Grid(GridInfo),
    Canvas(CanvasInfo),
    Focus { zone_count: i32 },
    Blank,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedLayout {
    pub kind: ResolvedKind,
    pub spacing: i32,
    pub sensitivity: i32,
    pub uuid: Option<String>,
    pub name: String,
}

// ------------------------------------------------------------------ paths & JSON I/O

pub fn config_dir() -> PathBuf {
    let d = match std::env::var("FOENIXZONES_CONFIG_DIR") {
        Ok(val) if !val.is_empty() => PathBuf::from(val),
        _ => {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("foenixZones")
        }
    };
    let _ = fs::create_dir_all(&d);
    d
}

pub fn path(name: &str) -> PathBuf {
    config_dir().join(name)
}

pub fn new_uuid() -> String {
    format!("{{{}}}", Uuid::new_v4().to_string().to_uppercase())
}

pub fn load_json_value(name: &str) -> Option<Value> {
    let content = fs::read_to_string(path(name)).ok()?;
    serde_json::from_str(&content).ok()
}

pub fn save_json<T: Serialize + ?Sized>(name: &str, data: &T) {
    let dir = config_dir();
    let target = dir.join(name);
    let Ok(json) = serde_json::to_string_pretty(data) else {
        return;
    };
    let prefix = format!(".{name}");
    if let Ok(mut tmp) = Builder::new().prefix(&prefix).tempfile_in(&dir)
        && tmp.write_all(json.as_bytes()).is_ok()
        && tmp.flush().is_ok()
    {
        let _ = tmp.persist(&target);
    }
}

pub fn load_state() -> Map<String, Value> {
    match load_json_value(STATE_FILE) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

pub fn save_state(state: &Map<String, Value>) {
    save_json(STATE_FILE, state);
}

// ------------------------------------------------------------------ settings

pub fn load_settings() -> Settings {
    let Some(Value::Object(map)) = load_json_value(SETTINGS_FILE) else {
        return Settings::default();
    };
    // Merge field-by-field onto default JSON object so a single bad field cannot break all settings.
    let mut merged = match serde_json::to_value(Settings::default()) {
        Ok(Value::Object(m)) => m,
        _ => return Settings::default(),
    };
    for (k, v) in map {
        if merged.contains_key(&k) {
            merged.insert(k, v);
        }
    }
    serde_json::from_value(Value::Object(merged)).unwrap_or_default()
}

pub fn save_settings(settings: &Settings) {
    save_json(SETTINGS_FILE, settings);
}

// ------------------------------------------------------------------ layouts store

#[derive(Serialize, Deserialize)]
struct CustomLayoutsFile {
    #[serde(rename = "custom-layouts", default)]
    custom_layouts: Vec<CustomLayout>,
}

#[derive(Serialize, Deserialize)]
struct AppliedLayoutsFile {
    #[serde(rename = "applied-layouts", default)]
    applied_layouts: Vec<AppliedEntry>,
}

#[derive(Serialize, Deserialize)]
struct HotkeysFile {
    #[serde(rename = "layout-hotkeys", default)]
    layout_hotkeys: Vec<HotkeyEntry>,
}

#[derive(Serialize, Deserialize)]
struct TemplatesFile {
    #[serde(rename = "layout-templates", default)]
    layout_templates: Vec<Value>,
}

#[derive(Serialize, Deserialize)]
struct DefaultLayoutsFile {
    #[serde(rename = "default-layouts")]
    default_layouts: HashMap<String, DefaultLayoutRef>,
}

/// In-memory view of all layout related JSON files.
#[derive(Debug, Clone)]
pub struct Store {
    pub custom_layouts: Vec<CustomLayout>,
    pub applied: Vec<AppliedEntry>,
    pub hotkeys: Vec<HotkeyEntry>,
    pub templates: Vec<TemplateEntry>,
    pub default_layouts: DefaultLayouts,
}

impl Store {
    pub fn new() -> Self {
        let mut s = Self {
            custom_layouts: Vec::new(),
            applied: Vec::new(),
            hotkeys: Vec::new(),
            templates: default_templates(),
            default_layouts: DefaultLayouts::default(),
        };
        s.reload();
        s
    }

    pub fn reload(&mut self) {
        if !path(CUSTOM_LAYOUTS_FILE).exists() {
            save_json(
                CUSTOM_LAYOUTS_FILE,
                &CustomLayoutsFile {
                    custom_layouts: bundled_custom_layouts(),
                },
            );
        }
        self.custom_layouts = load_json_value(CUSTOM_LAYOUTS_FILE)
            .and_then(|v| serde_json::from_value::<CustomLayoutsFile>(v).ok())
            .map(|f| f.custom_layouts)
            .unwrap_or_default();

        self.applied = load_json_value(APPLIED_LAYOUTS_FILE)
            .and_then(|v| serde_json::from_value::<AppliedLayoutsFile>(v).ok())
            .map(|f| f.applied_layouts)
            .unwrap_or_default();

        self.hotkeys = load_json_value(LAYOUT_HOTKEYS_FILE)
            .and_then(|v| serde_json::from_value::<HotkeysFile>(v).ok())
            .map(|f| f.layout_hotkeys)
            .unwrap_or_default();

        self.templates = default_templates();
        if let Some(tf) = load_json_value(LAYOUT_TEMPLATES_FILE)
            .and_then(|v| serde_json::from_value::<TemplatesFile>(v).ok())
        {
            for tval in tf.layout_templates {
                let Some(obj) = tval.as_object() else {
                    continue;
                };
                let Some(ltype) = obj.get("type").and_then(|v| v.as_str()) else {
                    continue;
                };
                if let Some(d) = self.templates.iter_mut().find(|d| d.layout_type == ltype) {
                    if let Some(n) = obj.get("zone-count").and_then(|v| v.as_i64()) {
                        d.zone_count = n as i32;
                    }
                    if let Some(b) = obj.get("show-spacing").and_then(|v| v.as_bool()) {
                        d.show_spacing = b;
                    }
                    if let Some(s) = obj.get("spacing").and_then(|v| v.as_i64()) {
                        d.spacing = s as i32;
                    }
                    if let Some(sr) = obj.get("sensitivity-radius").and_then(|v| v.as_i64()) {
                        d.sensitivity_radius = sr as i32;
                    }
                }
            }
        }

        self.default_layouts = DefaultLayouts::default();
        if let Some(df) = load_json_value(DEFAULT_LAYOUTS_FILE)
            .and_then(|v| serde_json::from_value::<DefaultLayoutsFile>(v).ok())
        {
            if let Some(h) = df.default_layouts.get("horizontal") {
                self.default_layouts.horizontal = h.clone();
            }
            if let Some(v) = df.default_layouts.get("vertical") {
                self.default_layouts.vertical = v.clone();
            }
        }
    }

    // -- persistence
    pub fn save_custom(&self) {
        save_json(
            CUSTOM_LAYOUTS_FILE,
            &CustomLayoutsFile {
                custom_layouts: self.custom_layouts.clone(),
            },
        );
    }

    pub fn save_applied(&self) {
        save_json(
            APPLIED_LAYOUTS_FILE,
            &AppliedLayoutsFile {
                applied_layouts: self.applied.clone(),
            },
        );
    }

    pub fn save_hotkeys(&self) {
        save_json(
            LAYOUT_HOTKEYS_FILE,
            &HotkeysFile {
                layout_hotkeys: self.hotkeys.clone(),
            },
        );
    }

    pub fn save_templates(&self) {
        let vals: Vec<Value> = self
            .templates
            .iter()
            .filter_map(|t| serde_json::to_value(t).ok())
            .collect();
        save_json(
            LAYOUT_TEMPLATES_FILE,
            &TemplatesFile {
                layout_templates: vals,
            },
        );
    }

    pub fn save_default_layouts(&self) {
        let mut map = HashMap::new();
        map.insert(
            "horizontal".to_string(),
            self.default_layouts.horizontal.clone(),
        );
        map.insert(
            "vertical".to_string(),
            self.default_layouts.vertical.clone(),
        );
        save_json(
            DEFAULT_LAYOUTS_FILE,
            &DefaultLayoutsFile {
                default_layouts: map,
            },
        );
    }

    pub fn save_all(&self) {
        self.save_custom();
        self.save_applied();
        self.save_hotkeys();
        self.save_templates();
        self.save_default_layouts();
    }

    // -- lookups
    pub fn template(&self, ltype: &str) -> Option<&TemplateEntry> {
        self.templates.iter().find(|t| t.layout_type == ltype)
    }

    pub fn template_mut(&mut self, ltype: &str) -> Option<&mut TemplateEntry> {
        self.templates.iter_mut().find(|t| t.layout_type == ltype)
    }

    pub fn custom(&self, uuid: &str) -> Option<&CustomLayout> {
        self.custom_layouts.iter().find(|c| c.uuid == uuid)
    }

    pub fn custom_mut(&mut self, uuid: &str) -> Option<&mut CustomLayout> {
        self.custom_layouts.iter_mut().find(|c| c.uuid == uuid)
    }

    pub fn hotkey_for(&self, uuid: &str) -> Option<i32> {
        self.hotkeys
            .iter()
            .find(|h| h.layout_id == uuid)
            .map(|h| h.key)
    }

    pub fn layout_for_hotkey(&self, key: i32) -> Option<&str> {
        self.hotkeys
            .iter()
            .find(|h| h.key == key)
            .map(|h| h.layout_id.as_str())
    }

    pub fn set_hotkey(&mut self, uuid: &str, key: Option<i32>) {
        self.hotkeys
            .retain(|h| h.layout_id != uuid && Some(h.key) != key);
        if let Some(k) = key {
            self.hotkeys.push(HotkeyEntry {
                key: k,
                layout_id: uuid.to_string(),
            });
        }
    }

    pub fn applied_for(&self, monitor_id: &str, desktop: usize) -> Option<&AppliedLayout> {
        self.applied
            .iter()
            .find(|a| a.device.monitor == monitor_id && a.device.virtual_desktop == desktop)
            .map(|a| &a.applied_layout)
    }

    pub fn set_applied(&mut self, monitor_id: &str, desktop: usize, layout: AppliedLayout) {
        self.applied
            .retain(|a| !(a.device.monitor == monitor_id && a.device.virtual_desktop == desktop));
        self.applied.push(AppliedEntry {
            device: DeviceKey {
                monitor: monitor_id.to_string(),
                virtual_desktop: desktop,
            },
            applied_layout: layout,
        });
    }

    pub fn applied_from_template(&self, ltype: &str) -> AppliedLayout {
        let t = self.template(ltype).cloned().unwrap_or(TemplateEntry {
            layout_type: ltype.to_string(),
            zone_count: 3,
            show_spacing: true,
            spacing: 16,
            sensitivity_radius: 20,
        });
        AppliedLayout {
            uuid: None,
            layout_type: ltype.to_string(),
            show_spacing: t.show_spacing,
            spacing: t.spacing,
            zone_count: t.zone_count,
            sensitivity_radius: t.sensitivity_radius,
        }
    }

    pub fn applied_from_custom(&self, custom: &CustomLayout) -> AppliedLayout {
        match &custom.content {
            CustomLayoutContent::Grid(g) => AppliedLayout {
                uuid: Some(custom.uuid.clone()),
                layout_type: "custom".to_string(),
                show_spacing: g.show_spacing.unwrap_or(false),
                spacing: g.spacing.unwrap_or(0),
                zone_count: 0,
                sensitivity_radius: g.sensitivity_radius.unwrap_or(20),
            },
            CustomLayoutContent::Canvas(c) => AppliedLayout {
                uuid: Some(custom.uuid.clone()),
                layout_type: "custom".to_string(),
                show_spacing: false,
                spacing: 0,
                zone_count: 0,
                sensitivity_radius: c.sensitivity_radius.unwrap_or(20),
            },
        }
    }

    pub fn default_applied(&self, vertical: bool) -> AppliedLayout {
        let orient = if vertical { "vertical" } else { "horizontal" };
        let d = if vertical {
            &self.default_layouts.vertical
        } else {
            &self.default_layouts.horizontal
        };
        if let Some(uuid) = d.uuid.as_deref()
            && let Some(c) = self.custom(uuid)
        {
            return self.applied_from_custom(c);
        }
        let known = default_templates();
        let ltype = if known.iter().any(|t| t.layout_type == d.layout_type) {
            d.layout_type.as_str()
        } else {
            fallback_template(orient)
        };
        self.applied_from_template(ltype)
    }

    pub fn resolve(&self, applied: &AppliedLayout) -> Option<ResolvedLayout> {
        let ltype = applied.layout_type.as_str();
        let spacing = if applied.show_spacing {
            applied.spacing
        } else {
            0
        };
        let sens = applied.sensitivity_radius;
        if ltype == "custom" {
            let uuid = applied.uuid.as_deref()?;
            let c = self.custom(uuid)?;
            let name = if c.name.is_empty() {
                "Custom".to_string()
            } else {
                c.name.clone()
            };
            return match &c.content {
                CustomLayoutContent::Canvas(info) => Some(ResolvedLayout {
                    kind: ResolvedKind::Canvas(info.clone()),
                    spacing: 0,
                    sensitivity: info.sensitivity_radius.unwrap_or(sens),
                    uuid: Some(c.uuid.clone()),
                    name,
                }),
                CustomLayoutContent::Grid(info) => {
                    let sp = if info.show_spacing.unwrap_or(false) {
                        info.spacing.unwrap_or(0)
                    } else {
                        0
                    };
                    Some(ResolvedLayout {
                        kind: ResolvedKind::Grid(info.clone()),
                        spacing: sp,
                        sensitivity: info.sensitivity_radius.unwrap_or(sens),
                        uuid: Some(c.uuid.clone()),
                        name,
                    })
                }
            };
        }
        if ltype == "blank" {
            return Some(ResolvedLayout {
                kind: ResolvedKind::Blank,
                spacing: 0,
                sensitivity: sens,
                uuid: None,
                name: "No layout".to_string(),
            });
        }
        if ltype == "focus" {
            return Some(ResolvedLayout {
                kind: ResolvedKind::Focus {
                    zone_count: applied.zone_count,
                },
                spacing: 0,
                sensitivity: sens,
                uuid: None,
                name: layouts::template_name("focus").to_string(),
            });
        }
        let info = layouts::template_grid(ltype, applied.zone_count)?;
        Some(ResolvedLayout {
            kind: ResolvedKind::Grid(info),
            spacing,
            sensitivity: sens,
            uuid: None,
            name: layouts::template_name(ltype).to_string(),
        })
    }
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

/// Stable identifier of an applied layout used in window zone bookkeeping.
pub fn layout_id(applied: &AppliedLayout) -> String {
    if applied.layout_type == "custom" {
        applied.uuid.clone().unwrap_or_default()
    } else {
        format!("{}:{}", applied.layout_type, applied.zone_count)
    }
}

// ------------------------------------------------------------------ app zone history

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryItem {
    pub device: DeviceKey,
    #[serde(rename = "layout-id")]
    pub layout_id: String,
    #[serde(rename = "zone-index-set")]
    pub zone_index_set: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppHistoryEntry {
    #[serde(rename = "app-path")]
    pub app_path: String,
    #[serde(default)]
    pub history: Vec<HistoryItem>,
}

#[derive(Serialize, Deserialize)]
struct AppZoneHistoryFile {
    #[serde(rename = "app-zone-history", default)]
    app_zone_history: Vec<AppHistoryEntry>,
}

/// Remembers the zones each application was last snapped to.
#[derive(Debug, Clone)]
pub struct History {
    pub entries: Vec<AppHistoryEntry>,
}

impl History {
    pub fn new() -> Self {
        let entries = load_json_value(APP_ZONE_HISTORY_FILE)
            .and_then(|v| serde_json::from_value::<AppZoneHistoryFile>(v).ok())
            .map(|f| f.app_zone_history)
            .unwrap_or_default();
        Self { entries }
    }

    pub fn save(&self) {
        save_json(
            APP_ZONE_HISTORY_FILE,
            &AppZoneHistoryFile {
                app_zone_history: self.entries.clone(),
            },
        );
    }

    pub fn set(
        &mut self,
        app: &str,
        monitor_id: &str,
        desktop: usize,
        layout: &str,
        zones: &[usize],
    ) {
        let item = HistoryItem {
            device: DeviceKey {
                monitor: monitor_id.to_string(),
                virtual_desktop: desktop,
            },
            layout_id: layout.to_string(),
            zone_index_set: zones.to_vec(),
        };
        if let Some(e) = self.entries.iter_mut().find(|e| e.app_path == app) {
            e.history.retain(|h| {
                !(h.device.monitor == monitor_id && h.device.virtual_desktop == desktop)
            });
            e.history.insert(0, item);
            e.history.truncate(16);
        } else {
            self.entries.push(AppHistoryEntry {
                app_path: app.to_string(),
                history: vec![item],
            });
        }
        self.save();
    }

    pub fn remove(&mut self, app: &str, monitor_id: &str, desktop: usize) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.app_path == app) {
            e.history.retain(|h| {
                !(h.device.monitor == monitor_id && h.device.virtual_desktop == desktop)
            });
        }
        self.save();
    }

    pub fn get(&self, app: &str) -> &[HistoryItem] {
        self.entries
            .iter()
            .find(|e| e.app_path == app)
            .map(|e| e.history.as_slice())
            .unwrap_or(&[])
    }
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}
