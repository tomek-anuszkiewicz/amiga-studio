"""Check which archive receives each telemetry record."""

from collections import Counter
from pathlib import Path
from types import SimpleNamespace
import sys
import unittest
from unittest.mock import patch

from capture_fixtures import CAPTURE
from capture_scenarios import (
    AT, CHILD_THREAD, CONTINUATION, OTHER_THREAD, ROOT_THREAD, START, UNRELATED, envelope, log_record,
)

sys.path.insert(0, str(CAPTURE))
from receiver.admission import Admission


class RoutingTests(unittest.TestCase):
    def test_mixed_concurrent_ranges_keep_child_continuation_and_thread_routes(self):
        selections = [
            (Path("a/registration.json"), {
                "task_id": "fixture", "execution_id": "a", "root_thread_id": ROOT_THREAD, "otel": True,
                "threads": [{"id": thread, "start_utc": START, "end_utc": None}
                            for thread in (ROOT_THREAD, CONTINUATION)],
            }),
            (Path("b/registration.json"), {
                "task_id": "fixture", "execution_id": "b", "root_thread_id": OTHER_THREAD, "otel": True,
                "threads": [{"id": OTHER_THREAD, "start_utc": START, "end_utc": None}],
            }),
        ]
        project = SimpleNamespace(registrations=lambda: iter(selections), archive=Path("fixture-archive"),
                                  require_ignored=lambda _path: None)
        lookup = SimpleNamespace(parent=lambda thread, _: (ROOT_THREAD, AT + 5) if thread == CHILD_THREAD else None,
                                 save=lambda _proofs: None)
        lineage = SimpleNamespace(request=lambda: lookup)
        admission = Admission(project, lineage)
        records = [log_record(thread, AT + 9) for thread in
                   (ROOT_THREAD, OTHER_THREAD, UNRELATED, CHILD_THREAD, CONTINUATION)]
        with patch.object(admission, "turn_coverage", return_value={}), patch("receiver.admission.write_json"):
            routed = admission.filter("/v1/logs", envelope(records), resolve_common=lambda _cwd: None, diagnostic=True)
        actual = {
            group["resource"]["attributes"][0]["value"]["stringValue"]:
            {entry["body"]["stringValue"] for entry in group["scopeLogs"][0]["logRecords"]}
            for group in routed["resourceLogs"]
        }
        self.assertEqual(actual, {"fixture/a": {ROOT_THREAD, CHILD_THREAD, CONTINUATION},
                                  "fixture/b": {OTHER_THREAD}})
        self.assertEqual(admission.stats, Counter(accepted=4, unresolved=1))

if __name__ == "__main__":
    unittest.main()
