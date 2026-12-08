"""Layout geometry: templates, zone rectangles, hit testing and grid editing.

Pure Python, no GUI imports, so it is unit-testable.
"""

import math

from .config import OVERLAP_SMALLEST, OVERLAP_LARGEST, OVERLAP_POSITIONAL, OVERLAP_CLOSEST_CENTER

TOTAL = 10000  # percentages are stored in 1/100 of a percent

TEMPLATE_NAMES = {
    "blank": "No layout",
    "focus": "Focus",
    "columns": "Columns",
    "rows": "Rows",
    "grid": "Grid",
    "priority-grid": "Priority Grid",
}
TEMPLATE_ORDER = ["blank", "focus", "columns", "rows", "grid", "priority-grid"]
MAX_ZONES = 40


class Rect:
    __slots__ = ("x", "y", "w", "h")

    def __init__(self, x, y, w, h):
        self.x, self.y, self.w, self.h = int(round(x)), int(round(y)), int(round(w)), int(round(h))

    @property
    def right(self):
        return self.x + self.w

    @property
    def bottom(self):
        return self.y + self.h

    @property
    def cx(self):
        return self.x + self.w / 2.0

    @property
    def cy(self):
        return self.y + self.h / 2.0

    def area(self):
        return max(0, self.w) * max(0, self.h)

    def contains(self, px, py):
        return self.x <= px < self.right and self.y <= py < self.bottom

    def inflate(self, d):
        return Rect(self.x - d, self.y - d, self.w + 2 * d, self.h + 2 * d)

    def intersection(self, o):
        x1, y1 = max(self.x, o.x), max(self.y, o.y)
        x2, y2 = min(self.right, o.right), min(self.bottom, o.bottom)
        if x2 <= x1 or y2 <= y1:
            return None
        return Rect(x1, y1, x2 - x1, y2 - y1)

    def union(self, o):
        x1, y1 = min(self.x, o.x), min(self.y, o.y)
        x2, y2 = max(self.right, o.right), max(self.bottom, o.bottom)
        return Rect(x1, y1, x2 - x1, y2 - y1)

    def tuple(self):
        return (self.x, self.y, self.w, self.h)

    def __eq__(self, o):
        return isinstance(o, Rect) and self.tuple() == o.tuple()

    def __repr__(self):
        return "Rect(%d, %d, %d, %d)" % self.tuple()


def union_all(rects):
    rects = list(rects)
    if not rects:
        return None
    r = rects[0]
    for o in rects[1:]:
        r = r.union(o)
    return r


# ------------------------------------------------------------------ percentages

def split_evenly(n):
    base = TOTAL // n
    parts = [base] * n
    parts[-1] += TOTAL - base * n
    return parts


def normalize_percents(parts):
    s = sum(parts)
    if s <= 0:
        return split_evenly(len(parts))
    out = [int(round(p * TOTAL / s)) for p in parts]
    out[-1] += TOTAL - sum(out)
    return out


def renumber(cell_map):
    """Renumber zone ids in reading order (first appearance row by row)."""
    mapping = {}
    for row in cell_map:
        for v in row:
            if v not in mapping:
                mapping[v] = len(mapping)
    return [[mapping[v] for v in row] for row in cell_map]


def grid_info(rows_pct, cols_pct, cell_map):
    cell_map = renumber(cell_map)
    return {
        "rows": len(rows_pct),
        "columns": len(cols_pct),
        "rows-percentage": list(rows_pct),
        "columns-percentage": list(cols_pct),
        "cell-child-map": cell_map,
    }


# ------------------------------------------------------------------ templates

def template_grid(ltype, n):
    """Return grid info for a template type, or None for non-grid templates."""
    n = max(1, min(MAX_ZONES, int(n or 1)))
    if ltype == "columns":
        return grid_info([TOTAL], split_evenly(n), [list(range(n))])
    if ltype == "rows":
        return grid_info(split_evenly(n), [TOTAL], [[i] for i in range(n)])
    if ltype == "grid":
        cols = int(math.ceil(math.sqrt(n)))
        rows = int(math.ceil(n / cols))
        cmap = []
        idx = 0
        for r in range(rows):
            row = []
            for c in range(cols):
                row.append(min(idx, n - 1))
                idx += 1
            cmap.append(row)
        return grid_info(split_evenly(rows), split_evenly(cols), cmap)
    if ltype == "priority-grid":
        if n == 1:
            return grid_info([TOTAL], [TOTAL], [[0]])
        if n == 2:
            return grid_info([TOTAL], [6667, 3333], [[0, 1]])
        if n == 3:
            return grid_info([TOTAL], [2500, 5000, 2500], [[0, 1, 2]])
        side = n - 1
        left = int(math.ceil(side / 2.0))
        right = side - left
        rows = left * right // math.gcd(left, right)
        cmap = []
        for r in range(rows):
            li = r * left // rows
            ri = r * right // rows
            cmap.append([("L", li), ("C", 0), ("R", ri)])
        return grid_info(split_evenly(rows), [2500, 5000, 2500], cmap)
    return None


def focus_rects(n, work):
    n = max(1, min(MAX_ZONES, int(n or 1)))
    rects = []
    w, h = int(work.w * 0.4), int(work.h * 0.4)
    step = max(10, int(min(work.w, work.h) * 0.03))
    x0 = work.x + int(work.w * 0.1)
    y0 = work.y + int(work.h * 0.1)
    for i in range(n):
        x = min(x0 + i * step, work.right - w)
        y = min(y0 + i * step, work.bottom - h)
        rects.append(Rect(x, y, w, h))
    return rects


# ------------------------------------------------------------------ zone rects

def _edges(start, length, pcts, spacing):
    usable = length - spacing * (len(pcts) + 1)
    edges = []
    acc = 0
    for p in pcts:
        a = start + spacing * (len(edges) + 1) + int(round(usable * acc / TOTAL))
        acc += p
        b = start + spacing * (len(edges) + 1) + int(round(usable * acc / TOTAL))
        edges.append((a, b))
    return edges


def grid_rects(info, work, spacing=0):
    rows = info["rows-percentage"]
    cols = info["columns-percentage"]
    cmap = info["cell-child-map"]
    redges = _edges(work.y, work.h, rows, spacing)
    cedges = _edges(work.x, work.w, cols, spacing)
    bounds = {}
    for r, row in enumerate(cmap):
        for c, z in enumerate(row):
            b = bounds.get(z)
            if b is None:
                bounds[z] = [r, c, r, c]
            else:
                b[0] = min(b[0], r); b[1] = min(b[1], c)
                b[2] = max(b[2], r); b[3] = max(b[3], c)
    out = []
    for z in sorted(bounds):
        r0, c0, r1, c1 = bounds[z]
        x, y = cedges[c0][0], redges[r0][0]
        out.append(Rect(x, y, cedges[c1][1] - x, redges[r1][1] - y))
    return out


def canvas_rects(info, work):
    rw = info.get("ref-width") or work.w or 1
    rh = info.get("ref-height") or work.h or 1
    sx, sy = work.w / float(rw), work.h / float(rh)
    return [Rect(work.x + z["X"] * sx, work.y + z["Y"] * sy, z["width"] * sx, z["height"] * sy)
            for z in info.get("zones", [])]


def zone_rects(resolved, work):
    """Zone rectangles for a resolved layout (see config.Store.resolve)."""
    if not resolved:
        return []
    kind = resolved["kind"]
    if kind == "grid":
        return grid_rects(resolved["info"], work, resolved.get("spacing", 0))
    if kind == "canvas":
        return canvas_rects(resolved["info"], work)
    if kind == "focus":
        return focus_rects(resolved["info"]["zone-count"], work)
    return []


# ------------------------------------------------------------------ hit testing

def zones_at_point(rects, px, py, sensitivity, algorithm=OVERLAP_SMALLEST):
    """Indices of zones to highlight for the cursor at (px, py)."""
    strict = [i for i, r in enumerate(rects) if r.contains(px, py)]
    if len(strict) > 1:
        return [pick_overlapping(rects, strict, px, py, algorithm)]
    near = [i for i, r in enumerate(rects) if r.inflate(sensitivity).contains(px, py)]
    if len(near) <= 1:
        return strict or near
    # Near a boundary between non-overlapping zones: span them, as long as the
    # candidates do not overlap each other (otherwise use the overlap rules).
    for a in near:
        for b in near:
            if a < b and rects[a].intersection(rects[b]) is not None:
                return [pick_overlapping(rects, near, px, py, algorithm)]
    return near


def pick_overlapping(rects, idxs, px, py, algorithm):
    if algorithm == OVERLAP_LARGEST:
        return max(idxs, key=lambda i: (rects[i].area(), -i))
    if algorithm == OVERLAP_CLOSEST_CENTER:
        return min(idxs, key=lambda i: ((rects[i].cx - px) ** 2 + (rects[i].cy - py) ** 2, i))
    if algorithm == OVERLAP_POSITIONAL:
        # Split the overlap: the zone in which the cursor is "deepest" wins.
        def depth(i):
            r = rects[i]
            return min(px - r.x, r.right - px, py - r.y, r.bottom - py) / float(max(1, min(r.w, r.h)))
        return max(idxs, key=lambda i: (depth(i), -i))
    return min(idxs, key=lambda i: (rects[i].area(), i))


def expand_selection(rects, idxs):
    """All zones inside the bounding box of the given zones (for multi-zone snapping)."""
    idxs = set(idxs)
    if not idxs:
        return []
    while True:
        box = union_all(rects[i] for i in idxs)
        grown = set(idxs)
        for i, r in enumerate(rects):
            inter = r.intersection(box)
            if inter is not None and inter.area() * 2 > r.area():
                grown.add(i)
        if grown == idxs:
            return sorted(idxs)
        idxs = grown


# ------------------------------------------------------------------ keyboard navigation

def next_zone_in_direction(rects, current, direction, extra_rects=None):
    """Index of the zone nearest to ``current`` (Rect) in a direction.

    direction: 'left' | 'right' | 'up' | 'down'. ``rects`` may contain zones of
    several monitors. Returns None when there is none.
    """
    best, best_score = None, None
    for i, r in enumerate(rects):
        if direction == "left":
            ok = r.cx < current.cx - 1 and r.right <= current.cx + 1
            primary, secondary = current.x - r.right, abs(r.cy - current.cy)
        elif direction == "right":
            ok = r.cx > current.cx + 1 and r.x >= current.cx - 1
            primary, secondary = r.x - current.right, abs(r.cy - current.cy)
        elif direction == "up":
            ok = r.cy < current.cy - 1 and r.bottom <= current.cy + 1
            primary, secondary = current.y - r.bottom, abs(r.cx - current.cx)
        else:
            ok = r.cy > current.cy + 1 and r.y >= current.cy - 1
            primary, secondary = r.y - current.bottom, abs(r.cx - current.cx)
        if not ok:
            continue
        # prefer zones overlapping in the orthogonal axis
        if direction in ("left", "right"):
            overlap = min(r.bottom, current.bottom) - max(r.y, current.y)
        else:
            overlap = min(r.right, current.right) - max(r.x, current.x)
        score = (0 if overlap > 0 else 1, abs(primary), secondary)
        if best_score is None or score < best_score:
            best, best_score = i, score
    return best


# ------------------------------------------------------------------ grid editing

def _copy_grid(info):
    return ([*info["rows-percentage"]], [*info["columns-percentage"]],
            [list(r) for r in info["cell-child-map"]])


def zone_cell_bounds(cmap, z):
    r0 = c0 = 10 ** 9
    r1 = c1 = -1
    for r, row in enumerate(cmap):
        for c, v in enumerate(row):
            if v == z:
                r0, c0, r1, c1 = min(r0, r), min(c0, c), max(r1, r), max(c1, c)
    return r0, c0, r1, c1


def _split_axis(pcts, position):
    """Ensure there is a boundary at ``position`` (0..TOTAL). Returns (pcts, index_of_boundary, inserted_at)."""
    acc = 0
    for i, p in enumerate(pcts):
        if abs(acc - position) < 1:
            return pcts, i, None
        if acc < position < acc + p:
            first = position - acc
            new = pcts[:i] + [first, p - first] + pcts[i + 1:]
            return new, i + 1, i
        acc += p
    return pcts, len(pcts), None


def split_zone(info, zone, position, horizontal, min_pct=100):
    """Split a zone of a grid layout.

    ``horizontal`` True splits with a horizontal line (zone becomes top/bottom).
    ``position`` is the absolute position of the split line in TOTAL units of the
    whole grid (y for horizontal, x for vertical). Returns new info or None.
    """
    rows, cols, cmap = _copy_grid(info)
    r0, c0, r1, c1 = zone_cell_bounds(cmap, zone)
    if r1 < 0:
        return None
    pcts = rows if horizontal else cols
    lo = sum(pcts[:r0 if horizontal else c0])
    hi = sum(pcts[:(r1 if horizontal else c1) + 1])
    position = int(round(position))
    if position - lo < min_pct or hi - position < min_pct:
        return None
    new_pcts, boundary, inserted = _split_axis(pcts, position)
    if inserted is not None:
        if horizontal:
            cmap.insert(inserted + 1, list(cmap[inserted]))
            rows = new_pcts
        else:
            for row in cmap:
                row.insert(inserted + 1, row[inserted])
            cols = new_pcts
    r0, c0, r1, c1 = zone_cell_bounds(cmap, zone)
    new_id = max(max(r) for r in cmap) + 1
    for r in range(r0, r1 + 1):
        for c in range(c0, c1 + 1):
            if cmap[r][c] != zone:
                continue
            if (horizontal and r >= boundary) or (not horizontal and c >= boundary):
                cmap[r][c] = new_id
    return grid_info(rows, cols, cmap)


def _collapse(rows, cols, cmap):
    # merge identical adjacent rows
    r = 0
    while r < len(cmap) - 1:
        if cmap[r] == cmap[r + 1]:
            rows[r] += rows[r + 1]
            del rows[r + 1]
            del cmap[r + 1]
        else:
            r += 1
    c = 0
    while c < len(cols) - 1:
        if all(row[c] == row[c + 1] for row in cmap):
            cols[c] += cols[c + 1]
            del cols[c + 1]
            for row in cmap:
                del row[c + 1]
        else:
            c += 1
    return rows, cols, cmap


def merge_zones(info, zones):
    """Merge zones into their bounding rectangle (grows to keep zones rectangular)."""
    rows, cols, cmap = _copy_grid(info)
    zones = set(zones)
    if len(zones) < 2:
        return None
    while True:
        r0 = c0 = 10 ** 9
        r1 = c1 = -1
        for z in zones:
            a, b, c, d = zone_cell_bounds(cmap, z)
            r0, c0, r1, c1 = min(r0, a), min(c0, b), max(r1, c), max(c1, d)
        grown = set(zones)
        for r in range(r0, r1 + 1):
            for c in range(c0, c1 + 1):
                grown.add(cmap[r][c])
        if grown == zones:
            break
        zones = grown
    target = min(zones)
    for r in range(r0, r1 + 1):
        for c in range(c0, c1 + 1):
            cmap[r][c] = target
    rows, cols, cmap = _collapse(rows, cols, cmap)
    return grid_info(rows, cols, cmap)


def grid_splitters(info):
    """Movable boundaries: list of (axis, index) where axis 'row'|'col' and index is
    the boundary after row/column ``index``. Each entry also has the list of cell
    segments along which the boundary is visible (two different zones meet)."""
    rows, cols, cmap = info["rows-percentage"], info["columns-percentage"], info["cell-child-map"]
    out = []
    for r in range(len(rows) - 1):
        segs = [c for c in range(len(cols)) if cmap[r][c] != cmap[r + 1][c]]
        if segs:
            out.append(("row", r, segs))
    for c in range(len(cols) - 1):
        segs = [r for r in range(len(rows)) if cmap[r][c] != cmap[r][c + 1]]
        if segs:
            out.append(("col", c, segs))
    return out


def move_splitter(info, axis, index, delta, min_pct=300):
    """Move boundary between index and index+1 by delta (TOTAL units)."""
    rows, cols, cmap = _copy_grid(info)
    pcts = rows if axis == "row" else cols
    a, b = pcts[index], pcts[index + 1]
    delta = int(round(delta))
    delta = max(min_pct - a, min(b - min_pct, delta))
    pcts[index] = a + delta
    pcts[index + 1] = b - delta
    return grid_info(rows, cols, cmap)


def zone_count(info):
    return len({v for row in info["cell-child-map"] for v in row})


def canvas_from_rects(rects, work):
    return {
        "ref-width": work.w,
        "ref-height": work.h,
        "zones": [{"X": r.x - work.x, "Y": r.y - work.y, "width": r.w, "height": r.h} for r in rects],
    }
