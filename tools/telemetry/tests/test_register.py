"""Check capture registration arguments and saved registration verification."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
import os
import sys
import unittest
from unittest.mock import patch

from capture_fixtures import CAPTURE
from capture_scenarios import AT, CONTINUATION, OTHER_THREAD, ROOT_THREAD, RegistrationFixture, START

sys.path.insert(0, str(CAPTURE))
from common.registration import CaptureError, read_json, write_json
from compose_service import ComposeService
from register import arguments, main


class RegisterArgumentTests(unittest.TestCase):
    def test_removed_handoff_command_is_rejected_before_service_access(self):
        with patch.object(sys, "argv", ["register.py", "handoff", "--project", "fixture-project"]), \
                redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as error:
                arguments()
        self.assertEqual(error.exception.code, 2)

    def test_removed_recover_command_is_rejected_before_service_access(self):
        with patch.object(sys, "argv", ["register.py", "recover", "--project", "fixture-project"]), \
                redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as error:
                arguments()
        self.assertEqual(error.exception.code, 2)

    def test_retired_cli_controls_are_rejected_before_service_access(self):
        options = ["--project", "fixture-project", "--task", "fixture", "--execution", "a"]
        for action, selection in (("start", ["--after-turn", ROOT_THREAD]), ("arm", [])):
            with self.subTest(action=action), \
                    patch("register.host_request", side_effect=AssertionError("Accessed capture services")), \
                    patch.object(sys, "argv", ["register.py", action, *options, *selection]), \
                    redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as error:
                    main()
                self.assertEqual(error.exception.code, 2)


class RegisterVerificationTests(RegistrationFixture, unittest.TestCase):
    def test_verify_checks_the_saved_registration_without_services_or_telemetry(self):
        path = self.registration()
        original = read_json(path)
        with patch.object(ComposeService, "__init__", side_effect=AssertionError("verify uses Compose")), \
                patch("register.send_registration", side_effect=AssertionError("verify sends a request")), \
                patch("register.confirm", side_effect=AssertionError("verify scans telemetry")), \
                patch("time.sleep", side_effect=AssertionError("verify waits")), \
                patch("time.time_ns", return_value=AT + 200 * 1_000_000_000):
            self.assertFalse((path.parent / "otel").exists())
            argv = ["register.py", "verify", "--project", str(self.primary), "--task", "fixture", "--execution", "a"]
            output = io.StringIO()
            with patch.object(sys, "argv", argv), patch("register.Path.cwd", return_value=self.primary), \
                    patch.dict(os.environ, CODEX_THREAD_ID=ROOT_THREAD), redirect_stdout(output):
                self.assertEqual(main(), 0)
            receipt = json.loads(output.getvalue())
            self.assertEqual(receipt["status"], "registered")
            self.assertEqual(receipt["registration_path"], str(path))
            self.assertEqual((receipt["task_id"], receipt["execution_id"], receipt["thread_id"],
                              receipt["boundary_utc"]), ("fixture", "a", ROOT_THREAD, START))
            self.assertEqual(read_json(path), original)
            with self.assertRaisesRegex(CaptureError, "requested task, execution and initiating thread"):
                self.cli("verify", thread=OTHER_THREAD)

            invalid = (
                ({"schema_version": 2}, "Invalid registration schema"),
                ({"task_id": "other"}, "requested task, execution and initiating thread"),
                ({"execution_id": "other"}, "requested task, execution and initiating thread"),
                ({"git_common_dir": str(self.root / ".git")}, "different Git repository"),
                ({"end_utc": START}, "open OTLP registration"),
                ({"otel": False}, "open OTLP registration"),
                ({"pending_after_turn_id": CONTINUATION}, "open OTLP registration"),
                ({"start_utc": "invalid"}, "ISO 8601"),
                ({"start_utc": "0001-01-01T00:00:00+00:01"}, "Cannot verify registration"),
                ({"threads": []}, "no matching open range"),
            )
            for change, diagnosis in invalid:
                with self.subTest(change=change):
                    write_json(path, {**original, **change})
                    with self.assertRaisesRegex(CaptureError, diagnosis):
                        self.cli("verify")
            path.write_text("{", encoding="utf-8")
            with self.assertRaisesRegex(CaptureError, "Cannot verify registration"):
                self.cli("verify")

if __name__ == "__main__":
    unittest.main()
