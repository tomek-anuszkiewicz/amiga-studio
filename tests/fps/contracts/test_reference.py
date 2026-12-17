"""Check compatibility and tolerance rules for approved FPS references."""

from hashlib import sha256
import json
from pathlib import Path
import tempfile
import unittest

import contracts
from fps import field_trace, reference

NS = field_trace.SECOND_NS


class FpsReferenceTests(unittest.TestCase):
    def test_approval_scope_unit_and_band_endpoints(self):
        build = {"profile": "release", "local_overrides": False, "features": []}
        settings = {"target": "x86_64-pc-windows-msvc", "compiler": {"release": "fixture"},
                    "artifact": {"cargo_profile": "release", "features": []}}
        compatible = {"protocol": dict(field_trace.PROTOCOL), "launch_mode": "native-uncapped",
                      "platform": "native", "build": build, "lto": "off", "pgo": {"mode": "off", "settings": settings}}
        inputs = {"protocol": dict(field_trace.PROTOCOL), "launch_mode": "native-uncapped", "build": build,
                  "platform": "native",
                  "artifact": {"sha256": sha256(b"fixture executable").hexdigest(), "lto": "off",
                               "profile": {"opt_level": "3"},
                               "pgo": {"mode": "off", "profile_sha256": None, "settings": settings}}}
        record = {"approved": True, "approval": "fixture decision", "unit": "fields/s",
                  "tolerance": 0.05, "fps": 100.0, "runtime": {}, "inputs": compatible}
        self.assertEqual(reference.compatibility(inputs), compatible)
        for measured, verdict in ((95, "passed"), (105, "passed"), (94.999, "failed"), (105.001, "failed")):
            result = {"inputs": inputs, "runtime": {}, "peak": {"fps": measured}}
            reference.compare("case", result, record, "fixture digest")
            self.assertEqual(result["verdict"], verdict)
            self.assertEqual(result["comparison"]["minimum_fps"], 95)
            self.assertEqual(result["comparison"]["maximum_fps"], 105)
        for change in ({"approved": False}, {"approval": ""}, {"unit": "seconds"}, {"tolerance": 0.10},
                       {"inputs": {**compatible, "launch_mode": "browser"}},
                       {"inputs": {**compatible, "workload": "other"}},
                       {"inputs": {**compatible, "build": {**build, "local_overrides": True}}},
                       {"inputs": {**compatible, "protocol": {**field_trace.PROTOCOL, "horizon_ns": 10 * NS}}}):
            with self.subTest(change=change):
                result = {"inputs": inputs, "runtime": {}, "peak": {"fps": 100}}
                reference.compare("case", result, {**record, **change}, "fixture digest")
                self.assertEqual(result["verdict"], "unverified")
                self.assertIn("peak FPS", result["reason"])
                self.assertNotIn("comparison", result)
                self.assertEqual("reference" in result, "inputs" in change)
        result = {"inputs": {**inputs, "build": {**build, "local_overrides": True}},
                  "runtime": {}, "peak": {"fps": 100}}
        reference.compare("case", result, record, "fixture digest")
        self.assertEqual(result["verdict"], "unverified")
        self.assertEqual(result["reason"], "FPS reference comparison requires the standard release settings.")
        self.assertEqual(result["peak"], {"fps": 100})
        self.assertNotIn("comparison", result)
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "reference.json"
            original = json.dumps({"schema": 1, "cases": {"one": record}}).encode()
            path.write_bytes(original)
            self.assertEqual(reference.load(path)[0], {"one": record})
            self.assertEqual(path.read_bytes(), original)
            path.write_text('{"schema": 1, "cases": {"one": {}, "one": {}}}', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Duplicate"):
                reference.load(path)
