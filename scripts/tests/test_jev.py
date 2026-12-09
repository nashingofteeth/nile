#!/usr/bin/env python3
"""Unit and fixture tests for the opt-in Jev decision scripts."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent.parent
FIXTURES = SCRIPTS / "fixtures"


def load(name: str):
    path = SCRIPTS / f"{name}.py"
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


filter_script = load("jev-filter-selection")
route_script = load("jev-route-feedback")
camera_script = load("jev-camera")


def fixture(name: str) -> dict:
    return json.loads((FIXTURES / name).read_text(encoding="utf-8"))


class Probability(unittest.TestCase):
    def test_dict_list_and_choice_forms(self):
        self.assertEqual(filter_script.probability({"probabilities": {"on_step": 0.8}}, "on_step"), 0.8)
        self.assertEqual(
            filter_script.probability(
                {"probabilities": [{"value": "on_step", "probability": 0.7}]}, "on_step"
            ),
            0.7,
        )
        self.assertEqual(filter_script.probability({"choice": "on_step"}, "on_step"), 1.0)
        self.assertEqual(filter_script.probability({}, "on_step"), 0.0)


class SelectionFilter(unittest.TestCase):
    def test_questions_name_each_clip_and_pair(self):
        clips = [{"id": "a", "quote": "one"}, {"id": "b", "quote": "two"}]
        asks = filter_script.questions(clips)
        self.assertEqual(
            set(asks), {"open_0", "end_0", "open_1", "end_1", "dup_0_1"}
        )
        self.assertIn("Quote: one", asks["open_0"]["instructions"])
        self.assertIn("FIRST: one", asks["dup_0_1"]["instructions"])

    def test_answers_drop_a_dangling_opening_and_a_duplicate(self):
        answers = fixture("jev-selection-answers.json")
        selection = {
            "clips": [
                {"id": "a", "quote": "And then we cut the stem.", "score": 5},
                {"id": "b", "quote": "Place the flower in the vase.", "score": 4},
                {"id": "c", "quote": "Place the flower in the vase.", "score": 3},
            ]
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, target = root / "selection.json", root / "filtered.json"
            source.write_text(json.dumps(selection), encoding="utf-8")
            run = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPTS / "jev-filter-selection.py"),
                    "--selection",
                    str(source),
                    "--answers",
                    str(FIXTURES / "jev-selection-answers.json"),
                    "--out",
                    str(target),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr)
            filtered = json.loads(target.read_text(encoding="utf-8"))
        self.assertEqual([clip["id"] for clip in filtered["clips"]], ["b"])
        dropped = {item["id"]: item["reason"] for item in filtered["jev_checks"]["dropped"]}
        self.assertEqual(dropped, {"a": "dangling opening", "c": "near-duplicate"})
        self.assertEqual(filtered["jev_checks"]["checks"]["a"]["opens_complete"], 0.0)
        self.assertEqual(filtered["jev_checks"]["checks"]["b"]["ends_on_step"], 1.0)


class FeedbackRouter(unittest.TestCase):
    def test_a_note_routes_to_camera(self):
        answers = fixture("jev-route-answers.json")
        with tempfile.TemporaryDirectory() as tmp:
            show = Path(tmp)
            feedback = show / "clips" / "feedback"
            feedback.mkdir(parents=True)
            (feedback / "one.md").write_text(
                '---\nclip: one\n— note: "move the camera left"\n', encoding="utf-8"
            )
            target = show / "routed.json"
            run = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPTS / "jev-route-feedback.py"),
                    "--show",
                    str(show),
                    "--answers",
                    str(FIXTURES / "jev-route-answers.json"),
                    "--out",
                    str(target),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr)
            routed = json.loads(target.read_text(encoding="utf-8"))
        self.assertEqual(routed["notes"][0]["route"], "camera_angle")
        self.assertEqual(routed["counts"], {"camera_angle": 1})
        self.assertEqual(routed["notes"][0]["p"]["camera_angle"], 0.9)


class CameraDecisions(unittest.TestCase):
    def test_plan_spans_motion_and_probabilities(self):
        plan = {
            "portrait": {
                "angles": [{"asset": 1, "asset_name": "CAM 1"}],
                "actions": [
                    {
                        "action": "paste",
                        "track": 0,
                        "segment": {
                            "Clip": {
                                "asset": 1,
                                "asset_in": "0/1",
                                "asset_out": "2/1",
                            }
                        },
                    }
                ],
            }
        }
        self.assertEqual(camera_script.plan_spans(plan), [{"cam": 1, "start": 0.0, "end": 2.0}])
        frames = [
            {"cam": 1, "t": 0.5, "motion": {"frac": 0.01}},
            {"cam": 1, "t": 1.0, "motion": {"frac": 0.02}},
        ]
        self.assertEqual(camera_script.face_motion(frames, 0.0, 2.0), 0.015)
        words = [
            (0.1, 0.4, "place"),
            (0.5, 0.8, "the"),
            (0.9, 1.2, "flower"),
            (1.3, 1.6, "carefully"),
        ]
        self.assertEqual(camera_script.candidates(plan, frames, words, 8.0, 0.07, 4)[0]["cam"], 1)
        self.assertEqual(
            camera_script.probabilities({"probabilities": {"CAM3": 0.9}}), {"CAM3": 0.9}
        )

    def test_answers_write_a_work_window(self):
        answers = fixture("jev-camera-answers.json")
        plan = {
            "portrait": {
                "angles": [{"asset": 1, "asset_name": "CAM 1"}],
                "actions": [
                    {
                        "action": "paste",
                        "track": 0,
                        "segment": {
                            "Clip": {
                                "asset": 1,
                                "asset_in": "0/1",
                                "asset_out": "2/1",
                            }
                        },
                    }
                ],
            }
        }
        frames = {
            "frames": [
                {"cam": 1, "t": 0.5, "motion": {"frac": 0.01}},
                {"cam": 1, "t": 1.0, "motion": {"frac": 0.02}},
            ]
        }
        transcript = {
            "words": [
                {"start": 0.1, "end": 0.4, "w": "place"},
                {"start": 0.5, "end": 0.8, "w": "the"},
                {"start": 0.9, "end": 1.2, "w": "flower"},
                {"start": 1.3, "end": 1.6, "w": "carefully"},
            ]
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "plan.json").write_text(json.dumps(plan), encoding="utf-8")
            (root / "frames.json").write_text(json.dumps(frames), encoding="utf-8")
            (root / "transcript.jsonl").write_text(json.dumps(transcript) + "\n", encoding="utf-8")
            target = root / "decisions.json"
            run = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPTS / "jev-camera.py"),
                    "--plan",
                    str(root / "plan.json"),
                    "--frames",
                    str(root / "frames.json"),
                    "--transcript",
                    str(root / "transcript.jsonl"),
                    "--answers",
                    str(FIXTURES / "jev-camera-answers.json"),
                    "--out",
                    str(target),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stderr)
            decisions = json.loads(target.read_text(encoding="utf-8"))
        self.assertEqual(decisions["windows"], [{"from": 0.0, "to": 2.0, "cam": 3}])


if __name__ == "__main__":
    unittest.main()
