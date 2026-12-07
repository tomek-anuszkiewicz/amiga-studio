"""Check compatibility and tolerance rules for approved FPS references."""

import json
from pathlib import Path
import tempfile
import unittest

import contracts
from fps import field_trace, reference

NS = field_trace.SECOND_NS


class FpsReferenceTests(unittest.TestCase):
    def test_approval_scope_unit_and_band_endpoints(self):
        inputs = {"protocol": dict(field_trace.PROTOCOL), "launch_mode": "native-uncapped",
                  "artifact": {"sha256": "candidate"}}
        record = {"approved": True, "approval": "fixture decision", "unit": "fields/s",
                     "tolerance": 0.05, "fps": 100.0, "runtime": {},
                     "inputs": reference.compatibility(inputs)}
        for measured, verdict in ((95, "passed"), (105, "passed"), (94.999, "failed"), (105.001, "failed")):
            result = {"inputs": inputs, "runtime": {}, "peak": {"fps": measured}}
            reference.compare("case", result, record, "fixture digest")
            self.assertEqual(result["verdict"], verdict)
            self.assertEqual(result["comparison"]["minimum_fps"], 95)
            self.assertEqual(result["comparison"]["maximum_fps"], 105)
        for change in ({"approved": False}, {"approval": ""}, {"unit": "seconds"}, {"tolerance": 0.10},
                       {"inputs": {**inputs, "launch_mode": "browser"}}, {"inputs": {"workload": "other"}},
                       {"inputs": {"build": {"local_overrides": True}}},
                       {"inputs": {"protocol": {**field_trace.PROTOCOL, "horizon_ns": 10 * NS}}}):
            with self.subTest(change=change):
                result = {"inputs": inputs, "runtime": {}, "peak": {"fps": 100}}
                reference.compare("case", result, {**record, **change}, "fixture digest")
                self.assertEqual(result["verdict"], "unverified")
                self.assertIn("peak FPS", result["reason"])
                self.assertNotIn("comparison", result)
                self.assertEqual("reference" in result, "inputs" in change)
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "reference.json"
            original = json.dumps({"schema": 1, "cases": {"one": record}}).encode()
            path.write_bytes(original)
            self.assertEqual(reference.load(path)[0], {"one": record})
            self.assertEqual(path.read_bytes(), original)
            path.write_text('{"schema": 1, "cases": {"one": {}, "one": {}}}', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Duplicate"):
                reference.load(path)
