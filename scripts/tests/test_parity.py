#!/usr/bin/env python3
"""Pure helpers extracted from the optional clip-parity harness."""

from __future__ import annotations

import sys
import unittest
from fractions import Fraction
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from parity.clip_common import close, rational, rat
from parity.clip_compare import cam_number, center_at, plan_spans


class Rationals(unittest.TestCase):
    def test_rat_rounds_to_millionths(self):
        self.assertEqual(rat(0.5), "500000/1000000")
        self.assertEqual(rat(Fraction(1, 3)), "333333/1000000")

    def test_rational_and_close(self):
        self.assertEqual(rational("1/2"), Fraction(1, 2))
        self.assertTrue(close("1/2", 0.5))
        self.assertFalse(close("1/2", 0.5001))


class PlanHelpers(unittest.TestCase):
    def test_cam_number_reads_a_camera_name(self):
        self.assertEqual(cam_number("CAM 3"), 3)
        self.assertEqual(cam_number("show/CAM 12"), 12)
        self.assertIsNone(cam_number("PRG"))

    def test_plan_spans_read_the_paste_actions(self):
        plan = {
            "candidate": {"asset_name": "CAM 1"},
            "angles": [{"asset": 1, "asset_name": "CAM 1"}],
            "actions": [
                {
                    "action": "paste",
                    "track": 0,
                    "segment": {
                        "Clip": {
                            "id": 1,
                            "asset": 1,
                            "asset_in": "0/1",
                            "asset_out": "2/1",
                        }
                    },
                }
            ],
        }
        self.assertEqual(
            plan_spans(plan),
            [{"cam": 1, "start": 0.0, "end": 2.0, "center": None}],
        )

    def test_center_at_interpolates_a_crop(self):
        crop = {"keys": [{"at": "0/1", "x": 10.0}, {"at": "2/1", "x": 30.0}]}
        self.assertAlmostEqual(center_at(crop, 1.0), 20.0)


if __name__ == "__main__":
    unittest.main()
