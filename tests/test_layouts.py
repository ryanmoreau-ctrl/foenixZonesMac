import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
os.environ["FOENIXZONES_CONFIG_DIR"] = tempfile.mkdtemp()

from foenixzones import layouts as L  # noqa: E402
from foenixzones.layouts import Rect  # noqa: E402
from foenixzones import config  # noqa: E402

WORK = Rect(0, 0, 1000, 800)


class Templates(unittest.TestCase):
    def test_counts(self):
        for t in ("columns", "rows", "grid", "priority-grid"):
            for n in range(1, 15):
                info = L.template_grid(t, n)
                self.assertEqual(L.zone_count(info), n, (t, n))
                self.assertEqual(sum(info["rows-percentage"]), L.TOTAL)
                self.assertEqual(sum(info["columns-percentage"]), L.TOTAL)
                self.assertEqual(len(L.grid_rects(info, WORK, 16)), n)

    def test_columns_spacing(self):
        rects = L.grid_rects(L.template_grid("columns", 2), WORK, 10)
        self.assertEqual(rects[0].x, 10)
        self.assertEqual(rects[1].right, 990)
        self.assertEqual(rects[1].x - rects[0].right, 10)
        self.assertEqual(rects[0].y, 10)
        self.assertEqual(rects[0].bottom, 790)

    def test_priority_grid_center(self):
        rects = L.grid_rects(L.template_grid("priority-grid", 5), WORK, 0)
        big = max(rects, key=lambda r: r.area())
        self.assertEqual((big.x, big.w, big.h), (250, 500, 800))

    def test_focus(self):
        self.assertEqual(len(L.focus_rects(3, WORK)), 3)


class HitTest(unittest.TestCase):
    def setUp(self):
        self.rects = L.grid_rects(L.template_grid("columns", 2), WORK, 0)

    def test_inside(self):
        self.assertEqual(L.zones_at_point(self.rects, 100, 100, 20), [0])
        self.assertEqual(L.zones_at_point(self.rects, 900, 100, 20), [1])

    def test_boundary_spans(self):
        self.assertEqual(L.zones_at_point(self.rects, 495, 100, 20), [0, 1])

    def test_overlap_algorithms(self):
        rects = [Rect(0, 0, 500, 500), Rect(100, 100, 200, 200)]
        self.assertEqual(L.zones_at_point(rects, 150, 150, 0, config.OVERLAP_SMALLEST), [1])
        self.assertEqual(L.zones_at_point(rects, 150, 150, 0, config.OVERLAP_LARGEST), [0])
        self.assertEqual(L.zones_at_point(rects, 200, 200, 0, config.OVERLAP_CLOSEST_CENTER), [1])

    def test_expand(self):
        rects = L.grid_rects(L.template_grid("grid", 4), WORK, 0)
        self.assertEqual(L.expand_selection(rects, [0, 3]), [0, 1, 2, 3])
        self.assertEqual(L.expand_selection(rects, [0, 1]), [0, 1])

    def test_direction(self):
        rects = L.grid_rects(L.template_grid("grid", 4), WORK, 0)
        self.assertEqual(L.next_zone_in_direction(rects, rects[0], "right"), 1)
        self.assertEqual(L.next_zone_in_direction(rects, rects[0], "down"), 2)
        self.assertIsNone(L.next_zone_in_direction(rects, rects[0], "left"))


class GridEdit(unittest.TestCase):
    def test_split_and_merge(self):
        info = L.template_grid("columns", 1)
        info = L.split_zone(info, 0, 5000, horizontal=False)
        self.assertEqual(L.zone_count(info), 2)
        info = L.split_zone(info, 1, 2500, horizontal=True)
        self.assertEqual(L.zone_count(info), 3)
        self.assertEqual(info["rows"], 2)
        rects = L.grid_rects(info, WORK, 0)
        self.assertEqual(rects[0].h, 800)  # left zone spans both rows
        merged = L.merge_zones(info, [1, 2])
        self.assertEqual(L.zone_count(merged), 2)
        self.assertEqual(merged["rows"], 1)

    def test_merge_grows_to_rectangle(self):
        info = L.template_grid("grid", 9)
        merged = L.merge_zones(info, [0, 4])
        self.assertEqual(L.zone_count(merged), 6)

    def test_move_splitter(self):
        info = L.template_grid("columns", 2)
        info = L.move_splitter(info, "col", 0, 1000)
        self.assertEqual(info["columns-percentage"], [6000, 4000])

    def test_split_too_small(self):
        info = L.template_grid("columns", 1)
        self.assertIsNone(L.split_zone(info, 0, 10, horizontal=False))


class StoreTest(unittest.TestCase):
    def test_resolve_defaults(self):
        s = config.Store()
        a = s.default_applied(vertical=False)
        r = s.resolve(a)
        self.assertEqual(r["kind"], "grid")
        self.assertEqual(r["name"], "16 grid")
        self.assertEqual(len(L.zone_rects(r, WORK)), 16)
        s.set_applied("HDMI-0", 0, a)
        s.save_applied()
        self.assertIsNotNone(config.Store().applied_for("HDMI-0", 0))

    def test_default_falls_back_when_custom_deleted(self):
        s = config.Store()
        s.custom_layouts = []
        r = s.resolve(s.default_applied(vertical=False))
        self.assertEqual(len(L.zone_rects(r, WORK)), 3)  # priority grid


if __name__ == "__main__":
    unittest.main()
