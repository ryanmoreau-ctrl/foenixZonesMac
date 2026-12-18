use std::sync::Mutex;

use foenixzones::config::{
    self, OVERLAP_CLOSEST_CENTER, OVERLAP_LARGEST, OVERLAP_POSITIONAL, OVERLAP_SMALLEST,
    ResolvedKind, Store,
};
use foenixzones::keys;
use foenixzones::layouts::{self as L, Axis, Direction, Rect};
use tempfile::TempDir;

const WORK: Rect = Rect {
    x: 0,
    y: 0,
    w: 1000,
    h: 800,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn with_temp_config_dir<F: FnOnce(&std::path::Path)>(f: F) {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = TempDir::new().unwrap();
    let prev = std::env::var_os("FOENIXZONES_CONFIG_DIR");
    unsafe {
        std::env::set_var("FOENIXZONES_CONFIG_DIR", dir.path());
    }
    f(dir.path());
    unsafe {
        match prev {
            Some(v) => std::env::set_var("FOENIXZONES_CONFIG_DIR", v),
            None => std::env::remove_var("FOENIXZONES_CONFIG_DIR"),
        }
    }
}

#[test]
fn test_template_counts() {
    for t in ["columns", "rows", "grid", "priority-grid"] {
        for n in 1..15 {
            let info = L::template_grid(t, n).unwrap();
            assert_eq!(L::zone_count(&info), n as usize, "({t}, {n})");
            assert_eq!(info.rows_percentage.iter().sum::<i32>(), L::TOTAL);
            assert_eq!(info.columns_percentage.iter().sum::<i32>(), L::TOTAL);
            assert_eq!(L::grid_rects(&info, WORK, 16).len(), n as usize);
        }
    }
}

#[test]
fn test_columns_spacing() {
    let info = L::template_grid("columns", 2).unwrap();
    let rects = L::grid_rects(&info, WORK, 10);
    assert_eq!(rects[0].x, 10);
    assert_eq!(rects[1].right(), 990);
    assert_eq!(rects[1].x - rects[0].right(), 10);
    assert_eq!(rects[0].y, 10);
    assert_eq!(rects[0].bottom(), 790);
}

#[test]
fn test_priority_grid_center() {
    let info = L::template_grid("priority-grid", 5).unwrap();
    let rects = L::grid_rects(&info, WORK, 0);
    let big = rects.iter().max_by_key(|r| r.area()).unwrap();
    assert_eq!((big.x, big.w, big.h), (250, 500, 800));
}

#[test]
fn test_focus() {
    assert_eq!(L::focus_rects(3, WORK).len(), 3);
}

#[test]
fn test_hit_test_inside() {
    let rects = L::grid_rects(&L::template_grid("columns", 2).unwrap(), WORK, 0);
    assert_eq!(
        L::zones_at_point(&rects, 100.0, 100.0, 20, OVERLAP_SMALLEST),
        vec![0]
    );
    assert_eq!(
        L::zones_at_point(&rects, 900.0, 100.0, 20, OVERLAP_SMALLEST),
        vec![1]
    );
}

#[test]
fn test_hit_test_boundary_spans() {
    let rects = L::grid_rects(&L::template_grid("columns", 2).unwrap(), WORK, 0);
    assert_eq!(
        L::zones_at_point(&rects, 495.0, 100.0, 20, OVERLAP_SMALLEST),
        vec![0, 1]
    );
}

#[test]
fn test_overlap_algorithms() {
    let rects = vec![Rect::new(0, 0, 500, 500), Rect::new(100, 100, 200, 200)];
    assert_eq!(
        L::zones_at_point(&rects, 150.0, 150.0, 0, OVERLAP_SMALLEST),
        vec![1]
    );
    assert_eq!(
        L::zones_at_point(&rects, 150.0, 150.0, 0, OVERLAP_LARGEST),
        vec![0]
    );
    assert_eq!(
        L::zones_at_point(&rects, 200.0, 200.0, 0, OVERLAP_CLOSEST_CENTER),
        vec![1]
    );
    assert_eq!(
        L::zones_at_point(&rects, 200.0, 200.0, 0, OVERLAP_POSITIONAL),
        vec![1]
    );
}

#[test]
fn test_expand() {
    let rects = L::grid_rects(&L::template_grid("grid", 4).unwrap(), WORK, 0);
    assert_eq!(L::expand_selection(&rects, &[0, 3]), vec![0, 1, 2, 3]);
    assert_eq!(L::expand_selection(&rects, &[0, 1]), vec![0, 1]);
}

#[test]
fn test_direction() {
    let rects = L::grid_rects(&L::template_grid("grid", 4).unwrap(), WORK, 0);
    assert_eq!(
        L::next_zone_in_direction(&rects, rects[0], Direction::Right),
        Some(1)
    );
    assert_eq!(
        L::next_zone_in_direction(&rects, rects[0], Direction::Down),
        Some(2)
    );
    assert_eq!(
        L::next_zone_in_direction(&rects, rects[0], Direction::Left),
        None
    );
}

#[test]
fn test_split_and_merge() {
    let info = L::template_grid("columns", 1).unwrap();
    let info = L::split_zone(&info, 0, 5000.0, false, 100).unwrap();
    assert_eq!(L::zone_count(&info), 2);
    let info = L::split_zone(&info, 1, 2500.0, true, 100).unwrap();
    assert_eq!(L::zone_count(&info), 3);
    assert_eq!(info.rows, 2);
    let rects = L::grid_rects(&info, WORK, 0);
    assert_eq!(rects[0].h, 800); // left zone spans both rows
    let merged = L::merge_zones(&info, &[1, 2]).unwrap();
    assert_eq!(L::zone_count(&merged), 2);
    assert_eq!(merged.rows, 1);
}

#[test]
fn test_merge_grows_to_rectangle() {
    let info = L::template_grid("grid", 9).unwrap();
    let merged = L::merge_zones(&info, &[0, 4]).unwrap();
    assert_eq!(L::zone_count(&merged), 6);
}

#[test]
fn test_move_splitter() {
    let info = L::template_grid("columns", 2).unwrap();
    let info = L::move_splitter(&info, Axis::Col, 0, 1000.0, 300);
    assert_eq!(info.columns_percentage, vec![6000, 4000]);
}

#[test]
fn test_split_too_small() {
    let info = L::template_grid("columns", 1).unwrap();
    assert!(L::split_zone(&info, 0, 10.0, false, 100).is_none());
}

#[test]
fn test_store_resolve_defaults() {
    with_temp_config_dir(|_| {
        let mut s = Store::new();
        let a = s.default_applied(false);
        let r = s.resolve(&a).unwrap();
        assert!(matches!(r.kind, ResolvedKind::Grid(_)));
        assert_eq!(r.name, "16 grid");
        assert_eq!(L::zone_rects(Some(&r), WORK).len(), 16);
        s.set_applied("HDMI-0", 0, a);
        s.save_applied();
        assert!(Store::new().applied_for("HDMI-0", 0).is_some());
    });
}

#[test]
fn test_default_falls_back_when_custom_deleted() {
    with_temp_config_dir(|_| {
        let mut s = Store::new();
        s.custom_layouts.clear();
        let a = s.default_applied(false);
        let r = s.resolve(&a).unwrap();
        assert_eq!(L::zone_rects(Some(&r), WORK).len(), 3); // priority grid
    });
}

#[test]
fn test_keys_accel_roundtrip() {
    let (code, mods) = keys::parse_accel("<Control><Alt><Super>grave").unwrap();
    assert_eq!(code, 50);
    assert_eq!(mods, keys::MOD_CONTROL | keys::MOD_ALT | keys::MOD_SUPER);
    assert_eq!(keys::accel_name(code, mods), "<Control><Alt><Super>grave");
    assert_eq!(keys::accel_label("<Control><Alt><Super>grave"), "⌃⌥⌘`");
    assert_eq!(keys::accel_label("<Control><Alt>Page_Down"), "⌃⌥Page Down");
    assert_eq!(keys::accel_label(""), "Disabled");
}

#[test]
fn test_settings_and_history_roundtrip() {
    with_temp_config_dir(|_| {
        let mut s = config::load_settings();
        assert!(s.enabled);
        s.highlight_opacity = 72;
        s.excluded_apps = "com.apple.finder\n  Firefox \n".to_string();
        config::save_settings(&s);
        let s2 = config::load_settings();
        assert_eq!(s2.highlight_opacity, 72);
        assert_eq!(s2.excluded_apps_list(), vec!["com.apple.finder", "firefox"]);

        let mut h = config::History::new();
        h.set("com.example.app", "Display 1", 0, "columns:3", &[1, 2]);
        let h2 = config::History::new();
        assert_eq!(h2.get("com.example.app").len(), 1);
        assert_eq!(h2.get("com.example.app")[0].zone_index_set, vec![1, 2]);
    });
}
