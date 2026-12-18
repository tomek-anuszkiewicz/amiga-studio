"""Check how archived collector output confirms a capture."""

from contextlib import redirect_stderr
import errno
from hashlib import sha256
import io
import json
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from capture_fixtures import CAPTURE, case_directory
from capture_scenarios import (
    AT, CHILD_THREAD, OTHER_THREAD, ROOT_THREAD, ROUTE, START, attribute, envelope, log_line, log_record,
)

sys.path.insert(0, str(CAPTURE))
from common.deadline import Deadline
from common.registration import CaptureError
from confirmation import confirm
from receiver.receiver import CollectorOutput, Receiver
from receiver.registration import baseline
from registry import Project


class ArchiveProofTests(unittest.TestCase):
    def setUp(self):
        self.primary = case_directory(self)
        self.project = Project(self.primary, self.primary)
        self.registration = self.project.registration_path("fixture", "execution")
        self.logs = self.registration.parent / "otel" / "logs.jsonl"

    def register(self, **changes):
        value = {
            "schema_version": 1, "task_id": "fixture", "execution_id": "execution",
            "git_common_dir": str(self.project.common), "root_thread_id": ROOT_THREAD,
            "start_utc": START, "end_utc": None, "otel": True,
            "startup": {"deadline_ns": AT + 20_000, "baseline": baseline(self.project, self.registration)},
        }
        self.registration.write_text(json.dumps({**value, **changes}), encoding="utf-8")

    def read_proof(self, now=AT + 1_000):
        with patch("time.time_ns", return_value=now):
            return confirm(self.project, self.registration, ROOT_THREAD, 0, Deadline)

    def test_stale_or_ineligible_appends_do_not_confirm_and_a_completed_append_does(self):
        # A preexisting file can even carry a later-looking timestamp.
        prefix = log_line(ROOT_THREAD, AT + 10)
        self.register()
        self.assertEqual(self.read_proof()["status"], "pending")
        invalid = (
            log_line(ROOT_THREAD, AT - 1) + log_line(ROOT_THREAD, AT)
            + log_line(OTHER_THREAD, AT + 11) + log_line(CHILD_THREAD, AT + 12)
            + log_line(ROOT_THREAD, AT + 13, "fixture/other-execution")
            + log_line(ROOT_THREAD, AT + 14, diagnostic=True)
        )
        valid = log_line(ROOT_THREAD, AT + 15)
        self.logs.write_bytes(prefix + invalid + valid[:-1])
        self.assertEqual(self.read_proof()["status"], "pending")
        self.logs.write_bytes(prefix + invalid + valid)
        proof = self.read_proof()
        self.assertEqual(proof["status"], "confirmed")
        self.assertEqual(proof["deadline_ns"], AT + 20_000)
        self.assertEqual(proof["record"]["event_ns"], AT + 15)
        self.assertEqual(proof["record"]["byte_start"], len(prefix + invalid))
        self.assertEqual(proof["record"]["byte_end"], len(prefix + invalid + valid))
        self.assertEqual(proof["record"]["line_sha256"], sha256(valid).hexdigest())

    def collector_output(self):
        return CollectorOutput(self.project, b"fixture-private-key")

    def test_new_collector_chunks_obey_the_archive_baseline_and_retain_exact_bytes(self):
        output = self.collector_output()
        for event in (AT + 10, AT + 11):
            message = envelope([log_record(ROOT_THREAD, event)])
            [name] = output.assign("/v1/logs", message)
            raw = json.dumps(message).encode() + b"\n"
            source = output.directory / name
            source.write_bytes(raw[:-1])
            self.assertFalse(output.promote(source))
            source.write_bytes(raw)
            if event == AT + 10:
                self.registration.touch()
                self.assertTrue(output.promote(source))
                self.register()
                self.assertEqual(self.read_proof()["status"], "pending")
            else:
                self.assertTrue(output.promote(source))

        self.assertFalse(source.exists())
        final = self.logs.parent / name
        self.assertEqual(final.read_bytes(), raw)
        proof = self.read_proof()["record"]
        self.assertTrue(proof["path"].endswith("/otel/" + name))
        self.assertEqual((proof["event_ns"], proof["byte_start"], proof["byte_end"]),
                         (AT + 11, 0, len(raw)))
        self.assertEqual(proof["line_sha256"], sha256(raw).hexdigest())

    def test_spool_recovery_is_idempotent_and_rejects_changed_admission(self):
        output = self.collector_output()
        self.register()
        message = envelope([log_record(ROOT_THREAD, AT + 10)], diagnostic=True)
        [name] = output.assign("/v1/logs", message)
        raw = json.dumps(message).encode() + b"\n"
        source = output.directory / name
        resource = message["resourceLogs"][0]["resource"]
        resource["attributes"].pop(1)
        source.write_bytes(json.dumps(message).encode() + b"\n")
        output.drain()
        final = self.logs.parent / name
        self.assertFalse(final.exists())
        source.write_bytes(raw)
        with patch("pathlib.Path.replace", side_effect=OSError("publication failed")):
            with self.assertRaisesRegex(OSError, "publication failed"):
                output.drain()
        self.assertEqual(source.read_bytes(), raw)
        self.assertFalse(final.exists())
        output.drain()
        self.assertEqual(final.read_bytes(), raw)
        source.write_bytes(raw)
        with patch("pathlib.Path.replace", side_effect=AssertionError("already published")):
            output.drain()
        self.assertFalse(source.exists())
        self.assertEqual(self.read_proof()["status"], "pending")

    def spool_chunk(self, output, endpoint, message):
        [name] = output.assign(endpoint, message)
        source = output.directory / name
        raw = json.dumps(message).encode() + b"\n"
        source.write_bytes(raw)
        return source, raw

    def test_missing_registration_logs_once_until_background_recovery(self):
        output = self.collector_output()
        receiver = SimpleNamespace(output=output, output_error=False)
        trace = {
            "resourceSpans": [{
                "resource": {"attributes": [attribute("capture.route", ROUTE)]},
                "scopeSpans": [{"spans": [{
                    "traceId": "12" * 16, "spanId": "34" * 8, "name": "private span name",
                    "attributes": [attribute("conversation.id", ROOT_THREAD)],
                    "startTimeUnixNano": str(AT + 10), "endTimeUnixNano": str(AT + 11),
                }]}],
            }],
        }
        source, raw = self.spool_chunk(output, "/v1/traces", trace)
        final = self.logs.with_name(source.name)
        message = (
            "Capture background publication failed for traces while attempting to publish Collector output "
            "(look up the execution registration). No matching execution registration file was found."
        )

        self.assertFalse(self.registration.exists())
        with redirect_stderr(io.StringIO()) as errors:
            Receiver.service_actions(receiver)
            self.assertEqual(errors.getvalue().splitlines(), [message])
            Receiver.service_actions(receiver)
            self.assertEqual(errors.getvalue().splitlines(), [message])
            self.assertEqual(source.read_bytes(), raw)
            self.assertFalse(final.exists())

            self.register()
            Receiver.service_actions(receiver)
            self.assertEqual(errors.getvalue().splitlines(), [message])
            self.assertFalse(source.exists())
            self.assertEqual(final.read_bytes(), raw)

            self.registration.unlink()
            next_source, next_raw = self.spool_chunk(output, "/v1/traces", trace)
            self.assertNotEqual(next_source, source)
            Receiver.service_actions(receiver)
            self.assertEqual(errors.getvalue().splitlines(), [message, message])
            self.assertEqual(next_source.read_bytes(), next_raw)
            self.assertFalse(self.logs.with_name(next_source.name).exists())

    def test_pending_archive_rename_error_logs_system_code_and_retries(self):
        self.register()
        output = self.collector_output()
        receiver = SimpleNamespace(output=output, output_error=False)
        source, raw = self.spool_chunk(
            output, "/v1/logs", envelope([log_record(ROOT_THREAD, AT + 10, "private log body")]),
        )
        final = self.logs.with_name(source.name)
        pending = final.with_suffix(".pending")

        def fail_rename(source_path, target_path):
            self.assertEqual((source_path, target_path), (pending, final))
            self.assertEqual(source_path.read_bytes(), raw)
            raise OSError(errno.EIO, "private rename failure", "private filename")

        with (patch.object(Path, "replace", autospec=True, side_effect=fail_rename) as rename,
              redirect_stderr(io.StringIO()) as errors):
            Receiver.service_actions(receiver)

        rename.assert_called_once_with(pending, final)
        self.assertEqual(source.read_bytes(), raw)
        self.assertFalse(pending.exists())
        self.assertFalse(final.exists())
        self.assertEqual(errors.getvalue().splitlines(), [
            "Capture background publication failed for logs while attempting to publish Collector output "
            f"(rename the pending archive file). System error EIO (errno {errno.EIO}).",
        ])

        with redirect_stderr(io.StringIO()) as retry_errors:
            Receiver.service_actions(receiver)

        self.assertEqual(retry_errors.getvalue(), "")
        self.assertEqual(final.read_bytes(), raw)
        self.assertFalse(pending.exists())
        self.assertFalse(source.exists())

    def test_native_only_and_wrong_execution_archives_cannot_confirm(self):
        with self.assertRaisesRegex(CaptureError, "open OTLP registration"):
            self.read_proof()
        self.register()
        wrong_path = self.registration.parent.parent / "wrong" / "otel" / "logs.jsonl"
        wrong_path.parent.mkdir(parents=True)
        wrong_path.write_bytes(log_line(ROOT_THREAD, AT + 10))
        self.assertEqual(self.read_proof()["status"], "pending")

    def test_archive_truncation_and_git_ignore_failure_block_confirmation(self):
        self.register()
        self.logs.write_bytes(b"")
        with self.assertRaisesRegex(CaptureError, "file was truncated"):
            self.read_proof()
        self.primary.joinpath(".gitignore").write_text("", encoding="utf-8")
        with self.assertRaisesRegex(CaptureError, "Git must ignore"):
            self.read_proof()

    def test_trace_proof_carries_its_event_start_and_indexes(self):
        trace = {
            "resourceSpans": [{
                "resource": {"attributes": [attribute("capture.route", ROUTE)]},
                "scopeSpans": [{"spans": [
                    {"attributes": [attribute("conversation.id", ROOT_THREAD)],
                     "startTimeUnixNano": str(AT + 69), "endTimeUnixNano": str(AT + 70)}
                ]}],
            }],
        }
        self.logs.with_name("traces.jsonl").write_bytes(json.dumps(trace).encode() + b"\n")
        proof = self.read_proof()
        self.assertEqual(proof["record"]["signal"], "resourceSpans")
        self.assertEqual(proof["record"]["event_ns"], AT + 69)
        self.assertEqual([proof["record"][key] for key in ("resource_index", "scope_index", "record_index")],
                         [0, 0, 0])

if __name__ == "__main__":
    unittest.main()
