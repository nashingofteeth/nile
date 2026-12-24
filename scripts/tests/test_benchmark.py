#!/usr/bin/env python3
"""Unit and fixture-contract tests for the public verifiable-edit benchmark."""

from __future__ import annotations

import importlib.util
import json
import unittest
from fractions import Fraction
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent.parent
ROOT = SCRIPTS.parent


def load():
    spec = importlib.util.spec_from_file_location("nile_benchmark", SCRIPTS / "benchmark.py")
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


benchmark = load()


class Helpers(unittest.TestCase):
    def test_wire_rationals_parse_exactly(self):
        self.assertEqual(benchmark.ratio("4/5"), Fraction(4, 5))
        self.assertEqual(benchmark.ratio("0.25"), Fraction(1, 4))

    def test_ppm_parsing_and_cell_color_classification(self):
        # 2x1 image: one red pixel and one green pixel.
        blob = b"P6\n2 1\n255\n\xfd\x00\x00\x00\x80\x00"
        width, height, pixels = benchmark.parse_ppm(blob)
        self.assertEqual((width, height), (2, 1))
        self.assertEqual(benchmark.classify_pixel(pixels, width, 0, 0), "red")
        self.assertEqual(benchmark.classify_pixel(pixels, width, 1, 0), "green")
        with self.assertRaises(ValueError):
            benchmark.parse_ppm(b"P6\n2 1\n255\n\x00")

    def test_summary_scores_invariants_and_perception_and_explains_failure(self):
        results = [
            {
                "id": "ok",
                "passed": True,
                "checks": [
                    {"name": "invariant", "dimension": "invariant", "passed": True},
                    {"name": "look_sheet", "dimension": "perception", "passed": True},
                ],
            },
            {
                "id": "bad",
                "passed": False,
                "checks": [
                    {"name": "invariant", "dimension": "invariant", "passed": True},
                    {
                        "name": "look_sheet",
                        "dimension": "perception",
                        "passed": False,
                        "detail": "frames [0, 31] != expected [0, 30]",
                    },
                ],
            },
        ]
        report = benchmark.summarize("fixture", results)
        summary = report["summary"]
        self.assertFalse(summary["passed"])
        self.assertEqual(summary["tasks_passed"], 1)
        self.assertEqual(summary["invariants"], {"passed": 2, "total": 2, "score": 1.0})
        self.assertEqual(
            summary["perception"], {"passed": 1, "total": 2, "score": 0.5}
        )
        self.assertEqual(summary["score"], 0.75)
        self.assertIn("!= expected", report["tasks"][1]["checks"][1]["detail"])


class Fixture(unittest.TestCase):
    def test_checked_in_tasks_score_invariants_and_perception(self):
        fixture = json.loads(
            (SCRIPTS / "fixtures" / "benchmark.json").read_text(encoding="utf-8")
        )
        self.assertEqual(fixture["schema"], "nile.benchmark/1")
        self.assertEqual(fixture["fixture"], "2-cam show")
        ids = [task["id"] for task in fixture["tasks"]]
        self.assertEqual(ids, ["split_beats", "tighten_opener", "fractional_cuts"])
        for task in fixture["tasks"]:
            checks = task["checks"]
            self.assertEqual(set(checks), {"duration", "sheet", "transcript", "levels"})
            self.assertEqual(checks["sheet"]["cuts"], True)
            self.assertTrue(checks["sheet"]["colors"])
            self.assertEqual(len(checks["sheet"]["frames"]), len(checks["sheet"]["colors"]))
            self.assertTrue(checks["transcript"]["words"])
            self.assertGreater(checks["levels"]["min_peak_millionths"], 0)


if __name__ == "__main__":
    unittest.main()
