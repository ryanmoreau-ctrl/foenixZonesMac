//! Layout geometry: templates, zone rectangles, hit testing and grid editing.
//!
//! Pure Rust, no GUI imports, fully unit-testable.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::config::{
    CanvasInfo, CanvasZone, GridInfo, OVERLAP_CLOSEST_CENTER, OVERLAP_LARGEST, OVERLAP_POSITIONAL,
    ResolvedKind, ResolvedLayout,
};

/// Percentages are stored in 1/100 of a percent.
pub const TOTAL: i32 = 10_000;
pub const MAX_ZONES: i32 = 40;

pub const TEMPLATE_ORDER: &[&str] = &["blank", "focus", "columns", "rows", "grid", "priority-grid"];

pub fn template_name(ltype: &str) -> &str {
    match ltype {
        "blank" => "No layout",
        "focus" => "Focus",
        "columns" => "Columns",
        "rows" => "Rows",
        "grid" => "Grid",
        "priority-grid" => "Priority Grid",
        other => other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Row,
    Col,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn from_f64(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self {
            x: x.round_ties_even() as i32,
            y: y.round_ties_even() as i32,
            w: w.round_ties_even() as i32,
            h: h.round_ties_even() as i32,
        }
    }

    pub fn right(self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub fn cx(self) -> f64 {
        self.x as f64 + self.w as f64 / 2.0
    }

    pub fn cy(self) -> f64 {
        self.y as f64 + self.h as f64 / 2.0
    }

    pub fn area(self) -> i64 {
        (self.w.max(0) as i64) * (self.h.max(0) as i64)
    }

    pub fn contains(self, px: f64, py: f64) -> bool {
        (self.x as f64) <= px
            && px < (self.right() as f64)
            && (self.y as f64) <= py
            && py < (self.bottom() as f64)
    }

    pub fn inflate(self, d: i32) -> Self {
        Self::new(self.x - d, self.y - d, self.w + 2 * d, self.h + 2 * d)
    }

    pub fn intersection(self, o: Self) -> Option<Self> {
        let x1 = self.x.max(o.x);
        let y1 = self.y.max(o.y);
        let x2 = self.right().min(o.right());
        let y2 = self.bottom().min(o.bottom());
        if x2 <= x1 || y2 <= y1 {
            return None;
        }
        Some(Self::new(x1, y1, x2 - x1, y2 - y1))
    }

    pub fn union(self, o: Self) -> Self {
        let x1 = self.x.min(o.x);
        let y1 = self.y.min(o.y);
        let x2 = self.right().max(o.right());
        let y2 = self.bottom().max(o.bottom());
        Self::new(x1, y1, x2 - x1, y2 - y1)
    }
}

pub fn union_all<I: IntoIterator<Item = Rect>>(rects: I) -> Option<Rect> {
    let mut iter = rects.into_iter();
    let mut r = iter.next()?;
    for o in iter {
        r = r.union(o);
    }
    Some(r)
}

// ------------------------------------------------------------------ percentages

pub fn split_evenly(n: usize) -> Vec<i32> {
    let base = TOTAL / (n as i32);
    let mut parts = vec![base; n];
    if let Some(last) = parts.last_mut() {
        *last += TOTAL - base * (n as i32);
    }
    parts
}

pub fn normalize_percents(parts: &[i32]) -> Vec<i32> {
    let s: i32 = parts.iter().sum();
    if s <= 0 {
        return split_evenly(parts.len());
    }
    let mut out: Vec<i32> = parts
        .iter()
        .map(|&p| ((p as f64) * (TOTAL as f64) / (s as f64)).round_ties_even() as i32)
        .collect();
    let sum: i32 = out.iter().sum();
    if let Some(last) = out.last_mut() {
        *last += TOTAL - sum;
    }
    out
}

/// Renumber zone ids in reading order (first appearance row by row).
pub fn renumber<T: Eq + std::hash::Hash + Copy>(cell_map: &[Vec<T>]) -> Vec<Vec<usize>> {
    let mut mapping: HashMap<T, usize> = HashMap::new();
    for row in cell_map {
        for &v in row {
            let next = mapping.len();
            mapping.entry(v).or_insert(next);
        }
    }
    cell_map
        .iter()
        .map(|row| row.iter().map(|v| mapping[v]).collect())
        .collect()
}

pub fn grid_info<T: Eq + std::hash::Hash + Copy>(
    rows_pct: Vec<i32>,
    cols_pct: Vec<i32>,
    cell_map: &[Vec<T>],
) -> GridInfo {
    let cell_map = renumber(cell_map);
    GridInfo {
        rows: rows_pct.len(),
        columns: cols_pct.len(),
        rows_percentage: rows_pct,
        columns_percentage: cols_pct,
        cell_child_map: cell_map,
        show_spacing: None,
        spacing: None,
        sensitivity_radius: None,
    }
}

fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

// ------------------------------------------------------------------ templates

/// Return grid info for a template type, or None for non-grid templates.
pub fn template_grid(ltype: &str, n: i32) -> Option<GridInfo> {
    let n = n.clamp(1, MAX_ZONES) as usize;
    match ltype {
        "columns" => Some(grid_info(vec![TOTAL], split_evenly(n), &[(0..n).collect()])),
        "rows" => Some(grid_info(
            split_evenly(n),
            vec![TOTAL],
            &(0..n).map(|i| vec![i]).collect::<Vec<_>>(),
        )),
        "grid" => {
            let cols = (n as f64).sqrt().ceil() as usize;
            let rows = n.div_ceil(cols);
            let mut cmap = Vec::with_capacity(rows);
            let mut idx = 0usize;
            for _ in 0..rows {
                let mut row = Vec::with_capacity(cols);
                for _ in 0..cols {
                    row.push(idx.min(n - 1));
                    idx += 1;
                }
                cmap.push(row);
            }
            Some(grid_info(split_evenly(rows), split_evenly(cols), &cmap))
        }
        "priority-grid" => {
            if n == 1 {
                return Some(grid_info(vec![TOTAL], vec![TOTAL], &[vec![0]]));
            }
            if n == 2 {
                return Some(grid_info(vec![TOTAL], vec![6667, 3333], &[vec![0, 1]]));
            }
            if n == 3 {
                return Some(grid_info(
                    vec![TOTAL],
                    vec![2500, 5000, 2500],
                    &[vec![0, 1, 2]],
                ));
            }
            let side = n - 1;
            let left = side.div_ceil(2);
            let right = side - left;
            let rows = left * right / gcd(left, right);
            let mut cmap = Vec::with_capacity(rows);
            for r in 0..rows {
                let li = r * left / rows;
                let ri = r * right / rows;
                cmap.push(vec![(0u8, li), (1u8, 0), (2u8, ri)]);
            }
            Some(grid_info(split_evenly(rows), vec![2500, 5000, 2500], &cmap))
        }
        _ => None,
    }
}

pub fn focus_rects(n: i32, work: Rect) -> Vec<Rect> {
    let n = n.clamp(1, MAX_ZONES);
    let mut rects = Vec::with_capacity(n as usize);
    let w = (work.w as f64 * 0.4) as i32;
    let h = (work.h as f64 * 0.4) as i32;
    let step = ((work.w.min(work.h) as f64 * 0.03) as i32).max(10);
    let x0 = work.x + (work.w as f64 * 0.1) as i32;
    let y0 = work.y + (work.h as f64 * 0.1) as i32;
    for i in 0..n {
        let x = (x0 + i * step).min(work.right() - w);
        let y = (y0 + i * step).min(work.bottom() - h);
        rects.push(Rect::new(x, y, w, h));
    }
    rects
}

// ------------------------------------------------------------------ zone rects

pub fn edges(start: i32, length: i32, pcts: &[i32], spacing: i32) -> Vec<(i32, i32)> {
    let usable = length - spacing * (pcts.len() as i32 + 1);
    let mut out = Vec::with_capacity(pcts.len());
    let mut acc = 0i32;
    for &p in pcts {
        let idx = out.len() as i32 + 1;
        let a = start
            + spacing * idx
            + ((usable as f64 * acc as f64) / TOTAL as f64).round_ties_even() as i32;
        acc += p;
        let b = start
            + spacing * idx
            + ((usable as f64 * acc as f64) / TOTAL as f64).round_ties_even() as i32;
        out.push((a, b));
    }
    out
}

pub fn grid_rects(info: &GridInfo, work: Rect, spacing: i32) -> Vec<Rect> {
    let redges = edges(work.y, work.h, &info.rows_percentage, spacing);
    let cedges = edges(work.x, work.w, &info.columns_percentage, spacing);
    let mut bounds: BTreeMap<usize, (usize, usize, usize, usize)> = BTreeMap::new();
    for (r, row) in info.cell_child_map.iter().enumerate() {
        for (c, &z) in row.iter().enumerate() {
            bounds
                .entry(z)
                .and_modify(|b| {
                    b.0 = b.0.min(r);
                    b.1 = b.1.min(c);
                    b.2 = b.2.max(r);
                    b.3 = b.3.max(c);
                })
                .or_insert((r, c, r, c));
        }
    }
    let mut out = Vec::with_capacity(bounds.len());
    for (_z, (r0, c0, r1, c1)) in bounds {
        if r1 >= redges.len() || c1 >= cedges.len() {
            continue;
        }
        let x = cedges[c0].0;
        let y = redges[r0].0;
        out.push(Rect::new(x, y, cedges[c1].1 - x, redges[r1].1 - y));
    }
    out
}

pub fn canvas_rects(info: &CanvasInfo, work: Rect) -> Vec<Rect> {
    let rw = if info.ref_width > 0 {
        info.ref_width
    } else if work.w > 0 {
        work.w
    } else {
        1
    };
    let rh = if info.ref_height > 0 {
        info.ref_height
    } else if work.h > 0 {
        work.h
    } else {
        1
    };
    let sx = work.w as f64 / rw as f64;
    let sy = work.h as f64 / rh as f64;
    info.zones
        .iter()
        .map(|z| {
            Rect::from_f64(
                work.x as f64 + z.x as f64 * sx,
                work.y as f64 + z.y as f64 * sy,
                z.width as f64 * sx,
                z.height as f64 * sy,
            )
        })
        .collect()
}

/// Zone rectangles for a resolved layout.
pub fn zone_rects(resolved: Option<&ResolvedLayout>, work: Rect) -> Vec<Rect> {
    let Some(resolved) = resolved else {
        return Vec::new();
    };
    match &resolved.kind {
        ResolvedKind::Grid(info) => grid_rects(info, work, resolved.spacing),
        ResolvedKind::Canvas(info) => canvas_rects(info, work),
        ResolvedKind::Focus { zone_count } => focus_rects(*zone_count, work),
        ResolvedKind::Blank => Vec::new(),
    }
}

// ------------------------------------------------------------------ hit testing

/// Indices of zones to highlight for the cursor at (px, py).
pub fn zones_at_point(
    rects: &[Rect],
    px: f64,
    py: f64,
    sensitivity: i32,
    algorithm: i32,
) -> Vec<usize> {
    let strict: Vec<usize> = rects
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.contains(px, py).then_some(i))
        .collect();
    if strict.len() > 1 {
        return vec![pick_overlapping(rects, &strict, px, py, algorithm)];
    }
    let near: Vec<usize> = rects
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.inflate(sensitivity).contains(px, py).then_some(i))
        .collect();
    if near.len() <= 1 {
        return if !strict.is_empty() { strict } else { near };
    }
    // Near a boundary between non-overlapping zones: span them, as long as the
    // candidates do not overlap each other (otherwise use the overlap rules).
    for &a in &near {
        for &b in &near {
            if a < b && rects[a].intersection(rects[b]).is_some() {
                return vec![pick_overlapping(rects, &near, px, py, algorithm)];
            }
        }
    }
    near
}

pub fn pick_overlapping(rects: &[Rect], idxs: &[usize], px: f64, py: f64, algorithm: i32) -> usize {
    match algorithm {
        OVERLAP_LARGEST => *idxs
            .iter()
            .max_by(|&&a, &&b| {
                rects[a]
                    .area()
                    .cmp(&rects[b].area())
                    .then_with(|| b.cmp(&a))
            })
            .unwrap(),
        OVERLAP_CLOSEST_CENTER => *idxs
            .iter()
            .min_by(|&&a, &&b| {
                let da = (rects[a].cx() - px).powi(2) + (rects[a].cy() - py).powi(2);
                let db = (rects[b].cx() - px).powi(2) + (rects[b].cy() - py).powi(2);
                da.total_cmp(&db).then_with(|| a.cmp(&b))
            })
            .unwrap(),
        OVERLAP_POSITIONAL => {
            let depth = |i: usize| {
                let r = rects[i];
                let d = (px - r.x as f64)
                    .min(r.right() as f64 - px)
                    .min(py - r.y as f64)
                    .min(r.bottom() as f64 - py);
                d / r.w.min(r.h).max(1) as f64
            };
            *idxs
                .iter()
                .max_by(|&&a, &&b| depth(a).total_cmp(&depth(b)).then_with(|| b.cmp(&a)))
                .unwrap()
        }
        _ => *idxs
            .iter()
            .min_by(|&&a, &&b| {
                rects[a]
                    .area()
                    .cmp(&rects[b].area())
                    .then_with(|| a.cmp(&b))
            })
            .unwrap(),
    }
}

/// All zones inside the bounding box of the given zones (for multi-zone snapping).
pub fn expand_selection(rects: &[Rect], idxs: &[usize]) -> Vec<usize> {
    let mut set: BTreeSet<usize> = idxs.iter().copied().collect();
    if set.is_empty() {
        return Vec::new();
    }
    loop {
        let Some(box_rect) = union_all(set.iter().map(|&i| rects[i])) else {
            return Vec::new();
        };
        let mut grown = set.clone();
        for (i, &r) in rects.iter().enumerate() {
            if let Some(inter) = r.intersection(box_rect)
                && inter.area() * 2 > r.area()
            {
                grown.insert(i);
            }
        }
        if grown == set {
            return set.into_iter().collect();
        }
        set = grown;
    }
}

// ------------------------------------------------------------------ keyboard navigation

/// Index of the zone nearest to `current` in a direction.
pub fn next_zone_in_direction(
    rects: &[Rect],
    current: Rect,
    direction: Direction,
) -> Option<usize> {
    let mut best: Option<(usize, (u8, i32, f64))> = None;
    for (i, &r) in rects.iter().enumerate() {
        let (ok, primary, secondary) = match direction {
            Direction::Left => (
                r.cx() < current.cx() - 1.0 && (r.right() as f64) <= current.cx() + 1.0,
                current.x - r.right(),
                (r.cy() - current.cy()).abs(),
            ),
            Direction::Right => (
                r.cx() > current.cx() + 1.0 && (r.x as f64) >= current.cx() - 1.0,
                r.x - current.right(),
                (r.cy() - current.cy()).abs(),
            ),
            Direction::Up => (
                r.cy() < current.cy() - 1.0 && (r.bottom() as f64) <= current.cy() + 1.0,
                current.y - r.bottom(),
                (r.cx() - current.cx()).abs(),
            ),
            Direction::Down => (
                r.cy() > current.cy() + 1.0 && (r.y as f64) >= current.cy() - 1.0,
                r.y - current.bottom(),
                (r.cx() - current.cx()).abs(),
            ),
        };
        if !ok {
            continue;
        }
        let overlap = match direction {
            Direction::Left | Direction::Right => {
                r.bottom().min(current.bottom()) - r.y.max(current.y)
            }
            Direction::Up | Direction::Down => r.right().min(current.right()) - r.x.max(current.x),
        };
        let score = (
            if overlap > 0 { 0u8 } else { 1u8 },
            primary.abs(),
            secondary,
        );
        let better = match best {
            None => true,
            Some((_, bs)) => {
                (score.0, score.1) < (bs.0, bs.1)
                    || ((score.0, score.1) == (bs.0, bs.1) && score.2 < bs.2)
            }
        };
        if better {
            best = Some((i, score));
        }
    }
    best.map(|(i, _)| i)
}

// ------------------------------------------------------------------ grid editing

pub fn zone_cell_bounds(cmap: &[Vec<usize>], z: usize) -> Option<(usize, usize, usize, usize)> {
    let mut r0 = usize::MAX;
    let mut c0 = usize::MAX;
    let mut r1 = 0usize;
    let mut c1 = 0usize;
    let mut found = false;
    for (r, row) in cmap.iter().enumerate() {
        for (c, &v) in row.iter().enumerate() {
            if v == z {
                found = true;
                r0 = r0.min(r);
                c0 = c0.min(c);
                r1 = r1.max(r);
                c1 = c1.max(c);
            }
        }
    }
    found.then_some((r0, c0, r1, c1))
}

fn split_axis(pcts: &[i32], position: i32) -> (Vec<i32>, usize, Option<usize>) {
    let mut acc = 0i32;
    for (i, &p) in pcts.iter().enumerate() {
        if (acc - position).abs() < 1 {
            return (pcts.to_vec(), i, None);
        }
        if acc < position && position < acc + p {
            let first = position - acc;
            let mut new = Vec::with_capacity(pcts.len() + 1);
            new.extend_from_slice(&pcts[..i]);
            new.push(first);
            new.push(p - first);
            new.extend_from_slice(&pcts[i + 1..]);
            return (new, i + 1, Some(i));
        }
        acc += p;
    }
    (pcts.to_vec(), pcts.len(), None)
}

/// Split a zone of a grid layout.
///
/// `horizontal` true splits with a horizontal line (zone becomes top/bottom).
/// `position` is the absolute position of the split line in TOTAL units of the whole grid.
pub fn split_zone(
    info: &GridInfo,
    zone: usize,
    position: f64,
    horizontal: bool,
    min_pct: i32,
) -> Option<GridInfo> {
    let mut rows = info.rows_percentage.clone();
    let mut cols = info.columns_percentage.clone();
    let mut cmap = info.cell_child_map.clone();
    let (r0, c0, r1, c1) = zone_cell_bounds(&cmap, zone)?;
    let pcts = if horizontal { &rows } else { &cols };
    let lo: i32 = pcts[..if horizontal { r0 } else { c0 }].iter().sum();
    let hi: i32 = pcts[..=if horizontal { r1 } else { c1 }].iter().sum();
    let position = position.round_ties_even() as i32;
    if position - lo < min_pct || hi - position < min_pct {
        return None;
    }
    let (new_pcts, boundary, inserted) = split_axis(pcts, position);
    if let Some(ins) = inserted {
        if horizontal {
            let dup = cmap[ins].clone();
            cmap.insert(ins + 1, dup);
            rows = new_pcts;
        } else {
            for row in &mut cmap {
                let v = row[ins];
                row.insert(ins + 1, v);
            }
            cols = new_pcts;
        }
    }
    let (r0, c0, r1, c1) = zone_cell_bounds(&cmap, zone)?;
    let new_id = cmap
        .iter()
        .flat_map(|r| r.iter().copied())
        .max()
        .unwrap_or(0)
        + 1;
    for (r, row) in cmap.iter_mut().enumerate().take(r1 + 1).skip(r0) {
        for (c, cell) in row.iter_mut().enumerate().take(c1 + 1).skip(c0) {
            if *cell != zone {
                continue;
            }
            if (horizontal && r >= boundary) || (!horizontal && c >= boundary) {
                *cell = new_id;
            }
        }
    }
    let mut out = grid_info(rows, cols, &cmap);
    out.show_spacing = info.show_spacing;
    out.spacing = info.spacing;
    out.sensitivity_radius = info.sensitivity_radius;
    Some(out)
}

fn collapse(
    mut rows: Vec<i32>,
    mut cols: Vec<i32>,
    mut cmap: Vec<Vec<usize>>,
) -> (Vec<i32>, Vec<i32>, Vec<Vec<usize>>) {
    let mut r = 0;
    while r + 1 < cmap.len() {
        if cmap[r] == cmap[r + 1] {
            rows[r] += rows[r + 1];
            rows.remove(r + 1);
            cmap.remove(r + 1);
        } else {
            r += 1;
        }
    }
    let mut c = 0;
    while c + 1 < cols.len() {
        if cmap.iter().all(|row| row[c] == row[c + 1]) {
            cols[c] += cols[c + 1];
            cols.remove(c + 1);
            for row in &mut cmap {
                row.remove(c + 1);
            }
        } else {
            c += 1;
        }
    }
    (rows, cols, cmap)
}

/// Merge zones into their bounding rectangle (grows to keep zones rectangular).
pub fn merge_zones(info: &GridInfo, zones_in: &[usize]) -> Option<GridInfo> {
    let rows = info.rows_percentage.clone();
    let cols = info.columns_percentage.clone();
    let mut cmap = info.cell_child_map.clone();
    let mut zones: BTreeSet<usize> = zones_in.iter().copied().collect();
    if zones.len() < 2 {
        return None;
    }
    let (mut r0, mut c0, mut r1, mut c1);
    loop {
        r0 = usize::MAX;
        c0 = usize::MAX;
        r1 = 0;
        c1 = 0;
        for &z in &zones {
            let (a, b, c, d) = zone_cell_bounds(&cmap, z)?;
            r0 = r0.min(a);
            c0 = c0.min(b);
            r1 = r1.max(c);
            c1 = c1.max(d);
        }
        let mut grown = zones.clone();
        for row in cmap.iter().take(r1 + 1).skip(r0) {
            for &cell in row.iter().take(c1 + 1).skip(c0) {
                grown.insert(cell);
            }
        }
        if grown == zones {
            break;
        }
        zones = grown;
    }
    let target = *zones.iter().next()?;
    for row in cmap.iter_mut().take(r1 + 1).skip(r0) {
        for cell in row.iter_mut().take(c1 + 1).skip(c0) {
            *cell = target;
        }
    }
    let (rows, cols, cmap) = collapse(rows, cols, cmap);
    let mut out = grid_info(rows, cols, &cmap);
    out.show_spacing = info.show_spacing;
    out.spacing = info.spacing;
    out.sensitivity_radius = info.sensitivity_radius;
    Some(out)
}

/// Movable boundaries: list of `(axis, index, segs)`.
pub fn grid_splitters(info: &GridInfo) -> Vec<(Axis, usize, Vec<usize>)> {
    let rows = &info.rows_percentage;
    let cols = &info.columns_percentage;
    let cmap = &info.cell_child_map;
    let mut out = Vec::new();
    for r in 0..rows.len().saturating_sub(1) {
        let segs: Vec<usize> = (0..cols.len())
            .filter(|&c| cmap[r][c] != cmap[r + 1][c])
            .collect();
        if !segs.is_empty() {
            out.push((Axis::Row, r, segs));
        }
    }
    for c in 0..cols.len().saturating_sub(1) {
        let segs: Vec<usize> = (0..rows.len())
            .filter(|&r| cmap[r][c] != cmap[r][c + 1])
            .collect();
        if !segs.is_empty() {
            out.push((Axis::Col, c, segs));
        }
    }
    out
}

/// Move boundary between `index` and `index + 1` by `delta` (TOTAL units).
pub fn move_splitter(
    info: &GridInfo,
    axis: Axis,
    index: usize,
    delta: f64,
    min_pct: i32,
) -> GridInfo {
    let mut rows = info.rows_percentage.clone();
    let mut cols = info.columns_percentage.clone();
    let cmap = info.cell_child_map.clone();
    let pcts = match axis {
        Axis::Row => &mut rows,
        Axis::Col => &mut cols,
    };
    let a = pcts[index];
    let b = pcts[index + 1];
    let delta = (delta.round_ties_even() as i32).clamp(min_pct - a, b - min_pct);
    pcts[index] = a + delta;
    pcts[index + 1] = b - delta;
    let mut out = grid_info(rows, cols, &cmap);
    out.show_spacing = info.show_spacing;
    out.spacing = info.spacing;
    out.sensitivity_radius = info.sensitivity_radius;
    out
}

pub fn zone_count(info: &GridInfo) -> usize {
    info.cell_child_map
        .iter()
        .flat_map(|row| row.iter().copied())
        .collect::<BTreeSet<_>>()
        .len()
}

pub fn canvas_from_rects(rects: &[Rect], work: Rect) -> CanvasInfo {
    CanvasInfo {
        ref_width: work.w,
        ref_height: work.h,
        zones: rects
            .iter()
            .map(|r| CanvasZone {
                x: r.x - work.x,
                y: r.y - work.y,
                width: r.w,
                height: r.h,
            })
            .collect(),
        sensitivity_radius: None,
    }
}
