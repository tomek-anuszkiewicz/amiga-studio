"""Check the verifier's command execution results."""

import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import execution
from rust_test_commands import nextest_run


class CommandExecutionTests(unittest.TestCase):

    def test_exact_rust_run_rejects_zero_matching_tests(self):
        for count, expected in ((0, 1), (1, 0)):
            process = unittest.mock.MagicMock()
            process.__enter__.return_value = process
            process.stdout = [f"test result: ok. {count} passed; 0 failed; 0 ignored; 0 measured;\n"]
            process.wait.return_value = 0
            with self.subTest(count=count), tempfile.TemporaryDirectory() as temporary, patch.object(execution.subprocess, 'Popen', return_value=process), contextlib.redirect_stdout(io.StringIO()):
                code, _, _ = execution.run_cmd(['cargo', 'test', '--', 'case', '--exact'], log_dir=temporary)
            self.assertEqual(code, expected)

    def test_exact_nextest_run_uses_the_authoritative_selection_before_execution(self):
        command = nextest_run(["-p", "sample", "--test", "target"], ["case", "--exact"], require_tests=True)
        for matches in (0, 1, 2):
            with self.subTest(matches=matches), tempfile.TemporaryDirectory() as temporary:
                listing = {"rust-suites": {
                    f"sample::target{index}": {"testcases": {
                        "case": {"filter-match": {"status": "matches" if index < matches else "mismatch"}}
                    }} for index in range(2)
                }}
                result = subprocess.CompletedProcess([], 0, stdout=json.dumps(listing), stderr="")
                process = unittest.mock.MagicMock()
                process.__enter__.return_value = process
                process.stdout = []
                process.wait.return_value = 0
                with (patch.object(execution.subprocess, "run", return_value=result) as select,
                      patch.object(execution.subprocess, "Popen", return_value=process) as launch,
                      contextlib.redirect_stdout(io.StringIO()) as output):
                    code, detail, _ = execution.run_cmd(command, log_dir=temporary)
                listing_args = select.call_args.args[0]
                self.assertEqual(listing_args[:3], ["cargo", "nextest", "list"])
                self.assertEqual(listing_args[-7:], command[-7:])
                self.assertEqual(code, int(matches != 1))
                self.assertEqual(launch.call_count, int(matches == 1))
                if matches != 1:
                    self.assertIn(f"--exact selected {matches} tests", detail)
                    self.assertIn(detail, output.getvalue())


if __name__ == "__main__":
    unittest.main()
