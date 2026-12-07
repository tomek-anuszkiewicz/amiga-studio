"""Check independent native Floppy FPS case comparisons."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from contracts.fixtures import case, prepared_with
from fps import peak, reference

from ..fixtures import case_observations


class FloppyNativeDispatchTests(unittest.TestCase):
    def test_each_engine_uses_its_own_approved_peak(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        cases = [case(name) for name in ("FL-FPS-01", "FL-FPS-09", "FL-FPS-11", "FL-FPS-13")]
        prepared = prepared_with(cases, directory, references={})
        baselines = [100, 120, 80, 110]
        prepared.references.update({
            item.id: {"approved": True, "approval": "fixture approval", "fps": baseline, "unit": "fields/s",
                      "tolerance": 0.05, "inputs": reference.compatibility(prepared.evidence_inputs(item)),
                      "runtime": {}}
            for item, baseline in zip(cases, baselines)
        })
        failed = case_observations(cases[2].id, 80)
        failed["state_at_end"]["ready"] = False
        measured = [case_observations(cases[0].id, 104), case_observations(cases[1].id, 110),
                    failed, case_observations(cases[3].id, 114)]
        with (patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "native_measurement", side_effect=measured) as measure):
            rows = [prepared.run_case(item) for item in cases]
        self.assertEqual([call.args[0] for call in measure.call_args_list], cases)
        self.assertEqual([row["verdict"] for row in rows], ["passed", "failed", "failed", "passed"])
        self.assertEqual([row["reference"]["fps"] if row["reference"] else None for row in rows], [100, 120, None, 110])
        self.assertIn("outside", rows[1]["reason"])
        self.assertIn("Incorrect DF0 state", rows[2]["reason"])
