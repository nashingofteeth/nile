"""Pure helpers in the visual sidecar: MAR math and YuNet face rows."""

import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import visual_cv


class MouthRatioTest(unittest.TestCase):
    def test_gap_over_width(self):
        points = [[0.0, 0.0] for _ in range(68)]
        points[48] = [0.2, 0.5]
        points[54] = [0.6, 0.5]
        points[62] = [0.4, 0.45]
        points[66] = [0.4, 0.55]
        self.assertAlmostEqual(visual_cv.mouth_ratio(points), 0.25)

    def test_zero_width_is_none(self):
        points = [[0.0, 0.0] for _ in range(68)]
        points[48] = [0.3, 0.5]
        points[54] = [0.3, 0.5]
        self.assertIsNone(visual_cv.mouth_ratio(points))


class YunetFaceTest(unittest.TestCase):
    def row(self):
        # x, y, w, h, re_x, re_y, le_x, le_y, nose_x, nose_y, mouth_x,
        # mouth_y, re_e, le_e, score.
        return [10, 20, 40, 40, 14, 20, 54, 20, 36, 30, 34, 34, 0.9, 0.9, 0.99]

    def test_box_yaw_and_mar(self):
        face = visual_cv.yunet_face(self.row(), 100, 100, 0.12)
        self.assertEqual(face["x"], 0.3)
        self.assertEqual(face["y"], 0.4)
        self.assertEqual(face["w"], 0.4)
        self.assertEqual(face["h"], 0.4)
        self.assertEqual(face["yaw"], 0.05)  # (36 - 34) / 40
        self.assertEqual(face["mar"], 0.12)

    def test_no_mar_key_without_a_ratio(self):
        face = visual_cv.yunet_face(self.row(), 100, 100)
        self.assertNotIn("mar", face)

    def test_a_short_row_has_no_yaw(self):
        face = visual_cv.yunet_face([0, 0, 10, 10], 100, 100)
        self.assertNotIn("yaw", face)


class MouthSignalTest(unittest.TestCase):
    def test_only_yunet_with_a_landmark_model_has_mar(self):
        self.assertTrue(visual_cv.has_mouth_signal("yunet", object()))
        self.assertFalse(visual_cv.has_mouth_signal("haar", object()))
        self.assertFalse(visual_cv.has_mouth_signal("yunet", None))
        self.assertFalse(visual_cv.has_mouth_signal(None, object()))


class ManifestTimesTest(unittest.TestCase):
    def test_reads_rational_and_numeric_times(self):
        with tempfile.TemporaryDirectory() as directory:
            with open(
                os.path.join(directory, "manifest.json"), "w", encoding="utf-8"
            ) as handle:
                handle.write(
                    '{"frames":[{"file":"frame_0000.ppm","time":"30000/1001"},'
                    '{"file":"frame_0001.ppm","time":0.5}]}'
                )
            times = visual_cv.manifest_times(directory)
            self.assertAlmostEqual(times["frame_0000.ppm"], 30000 / 1001)
            self.assertEqual(times["frame_0001.ppm"], 0.5)

    def test_a_missing_manifest_is_empty(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assertEqual(visual_cv.manifest_times(directory), {})


class LandmarkPathTest(unittest.TestCase):
    def test_an_explicit_path_wins(self):
        self.assertEqual(
            visual_cv.landmark_path("/models/landmark.onnx", "/other/face.onnx"),
            "/models/landmark.onnx",
        )

    def test_the_face_model_sibling_is_preferred(self):
        with tempfile.TemporaryDirectory() as directory:
            face = os.path.join(directory, "face.onnx")
            sibling = os.path.join(directory, "face_landmarker_68.onnx")
            with open(sibling, "w", encoding="utf-8"):
                pass
            self.assertEqual(visual_cv.landmark_path(None, face), sibling)

    def test_the_script_default_is_the_fallback(self):
        path = visual_cv.landmark_path(None, "/no/such/face.onnx")
        self.assertTrue(path.endswith("face_landmarker_68.onnx"))
        self.assertIn(os.path.join("python", "ml"), path)


if __name__ == "__main__":
    unittest.main()

class LumaThirdsTest(unittest.TestCase):
    def test_thirds_split_the_raster_into_three_means(self):
        self.assertEqual(visual_cv.luma_thirds([10, 20, 30], 3, 1), [10.0, 20.0, 30.0])
        self.assertEqual(
            visual_cv.luma_thirds([0, 1, 2, 3, 4, 5], 6, 1),
            [0.5, 2.5, 4.5],
        )

    def test_a_short_raster_is_zeroed(self):
        self.assertEqual(visual_cv.luma_thirds([], 4, 2), [0.0, 0.0, 0.0])
        self.assertEqual(visual_cv.luma_thirds([1, 2], 4, 1), [0.0, 0.0, 0.0])
        self.assertEqual(visual_cv.luma_thirds([10, 30], 2, 1), [20.0, 20.0, 20.0])


class WorkRegionTest(unittest.TestCase):
    def test_material_and_vivid_centroids(self):
        width, height = 100, 50
        pixels = bytearray([20, 20, 20] * width * height)
        for y in range(10, 40):
            for x in range(70, 80):
                offset = (y * width + x) * 3
                pixels[offset:offset + 3] = bytes([220, 170, 160])
            for x in range(20, 30):
                offset = (y * width + x) * 3
                pixels[offset:offset + 3] = bytes([20, 200, 40])
        vivid, material, left, right = visual_cv.work_regions(
            width, height, list(pixels), step=1
        )
        self.assertAlmostEqual(material["x"], 0.75, places=2)
        self.assertAlmostEqual(vivid["x"], 0.25, places=2)
        self.assertAlmostEqual(right["x"], 0.75, places=2)
        self.assertIsNone(left, "the synthetic left block is vivid, not warm")
        self.assertGreater(material["frac"], 0.05)
        self.assertGreater(vivid["frac"], 0.05)
