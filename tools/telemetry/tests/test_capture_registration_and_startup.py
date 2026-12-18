"""Exercise startup and registration across the host commands and the receiver."""

from contextlib import redirect_stderr, redirect_stdout
from datetime import UTC, datetime
from http.client import HTTPConnection
import io
import json
import os
import socket
import subprocess
import sys
from threading import Thread
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from uuid import UUID

from capture_fixtures import (
    CAPTURE, FLAT_FILES, FLAT_SNAPSHOT, PRE_REST_FILES, PRE_REST_SNAPSHOT, fixture_python_environment, frozen_snapshot, revision_digest,
)
from capture_scenarios import (
    AT, CHILD_THREAD, CONTINUATION, OTHER_THREAD, ROOT_THREAD, RegistrationFixture, START, ServiceFixture, UNRELATED, UpgradeEngine, attribute, envelope, log_record,
)

sys.path.insert(0, str(CAPTURE))
from common.control import ENDPOINT, IDENTITY, authorization, control_key
from common.deadline import Deadline
from common.registration import CaptureError, path_identity, read_json, write_json
from compose_service import PROJECT_LABEL, ComposeService, saved_settings
from control import send_registration, status
from receiver import rollouts
from receiver.project import HostCheckouts
from receiver.receiver import Receiver
from register import main
from upgrade import upgrade


class CaptureStartupTests(ServiceFixture, unittest.TestCase):
    def test_saved_receiver_runs_from_its_snapshot_without_checkout_imports(self):
        service = self.provision()
        manifest = (service.code / "compose.yaml").read_text(encoding="utf-8")
        self.assertIn("working_dir: /capture/code", manifest)
        self.assertIn("command: [python, -B, -m, receiver.receiver]", manifest)
        self.assertIn("${CAPTURE_CODE:?}/collector/collector.yaml", manifest)
        failed = subprocess.run(
            [sys.executable, "-B", "-m", "receiver.receiver"], cwd=service.code,
            env=fixture_python_environment(), capture_output=True, encoding="utf-8", timeout=10,
        )
        self.assertEqual(failed.returncode, 1)
        self.assertIn("Cannot run the capture receiver. 'CAPTURE_PROJECT_ID'", failed.stderr)
        port = self.saved_receiver(service, "receiver.receiver")
        report = status(port, timeout=3)
        self.assertTrue(report["ready"])
        self.assertEqual(report["control_version"], 1)
        self.assertEqual(report["project_id"], self.project.identity)
        self.assertEqual(report["config_id"], service.config_id)
        self.assertEqual(report["rollout_source"], path_identity(service.codex_home))

        source = self.root / "published-source"
        for name, data in service.contents.items():
            destination = source / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(data)
        host_file = source / "register.py"
        host_file.write_bytes((CAPTURE / "register.py").read_bytes())
        with patch("compose_service.SOURCE", source):
            for name, changes_id in (("receiver/receiver.py", True), ("common/archive.py", True), ("register.py", False)):
                with self.subTest(name=name):
                    path = source / name
                    original = path.read_bytes()
                    path.write_bytes(original + b"\n# fixture edit\n")
                    published = ComposeService(self.project, self.args, Deadline.start(10), revision="upgrade")
                    self.assertEqual(published.config_id != service.config_id, changes_id)
                    path.write_bytes(original)
        self.assertEqual(saved_settings(self.project)["config_id"], service.config_id)

    def test_host_entry_points_find_imports_and_register_native_ranges(self):
        variables = fixture_python_environment()
        for script, option in (("register.py", "provision"), ("upgrade.py", "--rollback"),
                               ("records.py", "preserve"), ("environment.py", "compare")):
            with self.subTest(script=script):
                result = subprocess.run(
                    [sys.executable, "-B", str(CAPTURE / script), "--help"], cwd=self.primary,
                    env=variables, capture_output=True, encoding="utf-8", timeout=10,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(option, result.stdout)
        for action, thread, boundary in (("start", ROOT_THREAD, START),
                                         ("include", CONTINUATION, "2026-11-18T10:00:00.000005Z"),
                                         ("stop", ROOT_THREAD, "2026-11-18T10:00:00.000010Z")):
            with self.subTest(action=action):
                result = subprocess.run(
                    [sys.executable, "-B", str(CAPTURE / "register.py"), action, "--project", str(self.primary),
                     "--task", "fixture", "--execution", "native", "--at", boundary],
                    cwd=self.primary, env={**variables, "CODEX_THREAD_ID": thread},
                    capture_output=True, encoding="utf-8", timeout=10,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                receipt = json.loads(result.stdout)
                self.assertEqual((receipt["action"], receipt["thread_id"], receipt["execution_id"]),
                                 (action, thread, "native"))
                self.assertEqual(receipt["registration"], ".agent/task-archives/fixture/native/registration.json")
        registration = read_json(self.project.registration_path("fixture", "native"))
        start, end = "2026-11-18T10:00:00.000000Z", "2026-11-18T10:00:00.000010Z"
        self.assertEqual((registration["root_thread_id"], registration["start_utc"], registration["end_utc"],
                          registration["otel"]), (ROOT_THREAD, start, end, False))
        self.assertEqual(registration["threads"], [
            {"id": ROOT_THREAD, "start_utc": start, "end_utc": end},
            {"id": CONTINUATION, "start_utc": "2026-11-18T10:00:00.000005Z", "end_utc": end},
        ])
        self.assertIsNone(saved_settings(self.project))


class LoopbackReceiver(Receiver):
    def server_bind(self):
        self.server_address = ("127.0.0.1", 0)
        super().server_bind()


class RegistrationControlTests(RegistrationFixture, unittest.TestCase):
    def test_unavailable_receiver_is_reported_without_calling_docker(self):
        service = self.load_installation()
        registration = self.registration()
        original = registration.read_bytes()
        with socket.socket() as endpoint:
            endpoint.bind(("127.0.0.1", 0))
            number = endpoint.getsockname()[1]

            def unavailable_status(port, *, timeout):
                self.assertEqual(port, service.port)
                return status(number, timeout=timeout)

            with (patch("register.status", side_effect=unavailable_status) as probe,
                  patch("register.send_registration") as send,
                  patch("compose_service.docker", side_effect=AssertionError("Registration called Docker")) as docker):
                with self.assertRaisesRegex(CaptureError, "Receiver.*127\\.0\\.0\\.1"):
                    self.cli("stop")
                probe.assert_called_once()
                probe.reset_mock()
                with (patch("register.Path.cwd", return_value=self.primary),
                      patch.object(sys, "argv", ["register.py", "status", "--project", str(self.primary)]),
                      redirect_stdout(io.StringIO()) as output):
                    self.assertEqual(main(), 1)
                report = json.loads(output.getvalue())
                self.assertFalse(report["ready"])
                self.assertIn(f"127.0.0.1:{service.port}/status", report["error"])
                self.assertEqual(report["saved_config_id"], service.config_id)
                self.assertEqual(report["open_registrations"][0]["execution_id"], "a")
                probe.assert_called_once()
                send.assert_not_called()
                docker.assert_not_called()
        self.assertEqual(registration.read_bytes(), original)

    def receiver(self, *, admin=False):
        self.service = self.load_installation()
        self.key = control_key(self.service.settings["token"], self.service.settings["client_token"])
        self.project.authority = lambda: read_json(self.service.authority / "compose-authority.json")
        self.project.checkouts = lambda: HostCheckouts(
            self.project.common, os.name == "nt", frozenset(self.project.authority()["worktree_paths"]),
        )
        self.enterContext(patch.dict(os.environ, self.service.env, clear=False))
        self.enterContext(patch("receiver.project.MOUNTED_HOME", self.service.codex_home))
        self.enterContext(patch("receiver.receiver.query", self.collector))
        receiver = self.enterContext(LoopbackReceiver(self.project))
        self.port = receiver.server_port
        worker = Thread(target=receiver.serve_forever, kwargs={"poll_interval": 0.02})
        worker.start()
        self.addCleanup(worker.join)
        self.addCleanup(receiver.shutdown)
        self.enterContext(patch("register.status", lambda _port, timeout: status(self.port, timeout=timeout)))
        self.enterContext(patch("register.send_registration", self.host_transport))
        self.enterContext(patch("compose_service.docker", side_effect=AssertionError("Registration called Docker")))
        if admin:
            self.enterContext(patch.object(ComposeService, "wait_engine"))
            self.enterContext(patch.object(ComposeService, "containers", return_value={
                name: {"Id": name, "State": {"Running": True}} for name in ("receiver", "collector")
            }))
            self.enterContext(patch.object(ComposeService, "check_logs"))
        self.exec = self.enterContext(patch.object(ComposeService, "legacy_stop"))
        self.receiver_status = receiver.status
        self.active_receiver = receiver

    def host_transport(self, _port, key, request, deadline):
        self.assertIsNone(request["after_turn"])
        return send_registration(self.port, key, request, deadline)

    def collector(self, endpoint, payload, token, timeout):
        self.assertEqual(token, self.service.settings["token"])
        self.assertLessEqual(timeout, 1)
        resource, signal = ("resourceLogs", "logs") if endpoint.endswith("/v1/logs") else ("resourceSpans", "traces")
        for group in payload.get(resource, []):
            ticket = next(item["value"]["stringValue"] for item in group["resource"]["attributes"]
                          if item["key"] == "capture.output")
            spool = self.project.spool / f"{signal}-{ticket}.jsonl"
            spool.write_bytes(json.dumps({resource: [group]}).encode() + b"\n")
        return {}

    def rollout(self, thread, *, cwd=None, source=None, events=(), directory="sessions"):
        path = self.args.codex_home / directory / f"rollout-fixture-{thread}.jsonl"
        records = [{"type": "session_meta", "timestamp": "2026-11-18T10:00:00.000005Z", "payload": {
            "id": thread, "cwd": str(cwd or self.primary), "timestamp": "2026-11-18T10:00:00.000005Z",
            "source": source,
        }}, *events]
        path.write_bytes(b"".join(json.dumps(record).encode() + b"\n" for record in records))
        return path

    def post(self, endpoint, data, headers):
        connection = HTTPConnection("127.0.0.1", self.port, timeout=3)
        try:
            connection.request("POST", endpoint, data, {"Content-Type": "application/json", **headers})
            result = connection.getresponse()
            return result.status, json.load(result)
        finally:
            connection.close()

    def direct(self, action, *, signer=None, exporter=False, **changes):
        current = self.receiver_status()
        packet = {key: current[key] for key in IDENTITY}
        packet.update(action=action, thread=ROOT_THREAD, task="fixture", execution="a", turn_id=None,
                      after_turn=None, at=None, otel=action == "start", deadline_ns=Deadline.start(10).expires_ns)
        packet.update(changes)
        raw = json.dumps(packet).encode()
        headers = {}
        if signer is not None:
            headers["Authorization"] = authorization(signer, raw).decode("ascii")
        if exporter:
            headers["X-Amiga-Codex-Capture"] = self.service.settings["client_token"]
            headers["Authorization"] = f"Bearer {self.service.settings['client_token']}"
        return self.post(ENDPOINT, raw, headers)

    def otlp(self, records):
        self.emit("/v1/logs", envelope(records))

    def emit(self, endpoint, message):
        code, reply = self.post(endpoint, json.dumps(message).encode(), {
            "X-Amiga-Codex-Capture": self.service.settings["client_token"],
        })
        self.assertEqual((code, reply), (200, {}))

    def archive_labels(self, execution):
        files = (self.registration(execution).parent / "otel").glob("logs-*.jsonl")
        return {record["body"]["stringValue"] for file in files
                for group in read_json(file)["resourceLogs"] for scope in group["scopeLogs"]
                for record in scope["logRecords"]}

    def modified_source(self):
        return self.primary / "published"

    def test_flat_control_uses_saved_receiver_for_status_and_registration(self):
        self.args.port = None
        service = self.load_installation()
        configured_port = 14318
        self.save_revision(service, port=configured_port)
        settings_path = service.root / "compose-settings.json"
        # The saved port contributes to the snapshot directory's revision ID.
        service.code.rename(service.code.with_name(read_json(settings_path)["config_id"]))
        service = self.load_installation()
        _, frozen = frozen_snapshot(FLAT_SNAPSHOT, FLAT_FILES)
        self.assertEqual(tuple(service.contents), FLAT_FILES)
        self.assertEqual({path.name for path in service.code.iterdir()}, set(FLAT_FILES))
        self.assertEqual({name: (service.code / name).read_bytes() for name in FLAT_FILES}, frozen)
        self.assertEqual(service.config_id, revision_digest(service.settings, frozen))
        original_settings = settings_path.read_bytes()
        self.port = self.saved_receiver(service, "receiver")

        def receiver_status(port, *, timeout):
            self.assertEqual(port, configured_port)
            return status(self.port, timeout=timeout)

        def receiver_registration(port, key, request, deadline):
            self.assertEqual(port, configured_port)
            return self.host_transport(port, key, request, deadline)

        with (patch("register.status", receiver_status),
              patch("register.send_registration", receiver_registration),
              patch.object(ComposeService, "legacy_stop") as legacy,
              patch("compose_service.docker", side_effect=AssertionError("Registration called Docker")) as docker):
            report = self.cli("status", thread=None)
            self.assertTrue(report["ready"])
            self.assertEqual(report["control"], "http")
            self.assertEqual(report["saved_config_id"], service.config_id)
            self.assertNotEqual(report["published_config_id"], service.config_id)
            docker.assert_not_called()
            with self.assertRaisesRegex(CaptureError, "different capture service revision"):
                self.cli("provision", thread=None)
            docker.assert_not_called()

            started = self.cli("start", at=START)
            self.assertEqual(started["status"], "registered")
            self.assertEqual(started["receiver"]["config_id"], service.config_id)
            self.assertEqual(started["registration_path"], str(self.registration()))

            self.cli("include", thread=CONTINUATION, at="2026-11-18T10:00:00.000005Z")
            before_stop = self.registration().read_bytes()
            with self.assertRaisesRegex(CaptureError, "supports HTTP control"):
                self.cli("stop", legacy_installed=True)
            self.assertEqual(self.registration().read_bytes(), before_stop)
            end = "2026-11-18T10:00:00.000010Z"
            self.cli("stop", at=end)
            legacy.assert_not_called()
            docker.assert_not_called()
        registration = read_json(self.registration())
        self.assertEqual(registration["end_utc"], end)
        self.assertEqual([entry["id"] for entry in registration["threads"]], [ROOT_THREAD, CONTINUATION])
        self.assertEqual(settings_path.read_bytes(), original_settings)

    def test_pre_rest_snapshot_reports_legacy_and_limits_exec_to_the_owned_stop(self):
        self.args.port = None
        service = self.load_installation()
        _, frozen = frozen_snapshot(PRE_REST_SNAPSHOT, PRE_REST_FILES)
        self.assertEqual(service.contents, frozen)
        self.assertEqual(tuple(service.contents), PRE_REST_FILES)
        self.assertEqual(service.config_id, revision_digest(service.settings, frozen))
        self.assertFalse(service.has_control)
        engine = UpgradeEngine(self, service)
        invocations = []
        commands = []
        foreign = False

        def docker(deadline, stage, args, *, env=None, **options):
            commands.append(args[0])
            if args[0] == "exec":
                invocations.append((deadline.expires_ns, args, json.loads(options["input"])))
                self.assertEqual(env["CAPTURE_CONFIG_ID"], service.config_id)
                return SimpleNamespace(returncode=0, stdout='{"action":"stop"}', stderr="")
            result = engine.docker(deadline, stage, args, env=env, **options)
            if foreign and args[0] == "inspect":
                items = json.loads(result.stdout)
                items[0]["Config"]["Labels"][PROJECT_LABEL] = "foreign-project"
                result.stdout = json.dumps(items)
            return result

        deadline = Deadline.start(10)
        at = "2026-11-18T10:00:00.000010Z"
        turn = str(UUID(int=40))
        with (patch("compose_service.docker", docker), patch("register.status", engine.status),
              patch("register.Deadline.start", return_value=deadline),
              patch("register.send_registration") as http):
            report = self.cli("status", thread=None)
            self.assertEqual(report["saved_config_id"], service.config_id)
            self.assertNotEqual(report["published_config_id"], service.config_id)
            self.assertEqual(report["control"], "legacy")
            self.assertEqual(commands, [])
            with self.assertRaisesRegex(CaptureError, "predates REST control"):
                self.cli("stop", at=at, turn_id=turn)
            self.assertEqual(invocations, [])
            self.assertEqual(commands, [])
            foreign = True
            with self.assertRaisesRegex(CaptureError, "different capture ownership"):
                self.cli("stop", at=at, turn_id=turn, legacy_installed=True)
            self.assertEqual(invocations, [])
            foreign = False
            self.assertEqual(self.cli("stop", at=at, turn_id=turn, legacy_installed=True), {"action": "stop"})
            http.assert_not_called()

        [(transport_deadline, command, packet)] = invocations
        self.assertEqual(command, ("exec", "-i", "receiver", "python", "-B",
                                   "/capture/code/register.py", "--mounted-request"))
        self.assertEqual(transport_deadline, deadline.expires_ns)
        self.assertEqual(packet["arguments"], {
            "task": "fixture", "execution": "a", "action": "stop", "at": at, "turn_id": turn,
        })
        self.assertEqual(packet["thread"], ROOT_THREAD)
        self.assertEqual(packet["deadline_ns"], deadline.expires_ns)
        self.assertFalse(packet["verify_rollout"])
        self.assertIsNone(packet["startup"])

    def test_startup_index_routes_closed_ranges_without_reading_registration_files(self):
        registration = self.registration()
        with patch.object(self.project, "registrations", wraps=self.project.registrations) as scans:
            self.receiver()
        scans.assert_called_once_with()
        with patch.object(self.project, "registrations", side_effect=AssertionError("Archive scanned again")), \
                patch("common.registration.read_json", side_effect=AssertionError("Registration read again")):
            self.otlp([log_record(ROOT_THREAD, AT + 7000, "first-delayed")])
            self.otlp([log_record(ROOT_THREAD, AT + 8000, "second-delayed"),
                       log_record(ROOT_THREAD, AT + 11000, "outside")])
        self.assertEqual(self.archive_labels("a"), {"first-delayed", "second-delayed"})
        self.assertEqual(self.receiver_status()["counts"]["accepted_after_stop"], 2)
        self.assertEqual(read_json(registration)["latest_admitted_ns"], AT + 8000)

    def test_live_index_keeps_reused_thread_ranges_and_new_continuations(self):
        self.receiver()
        self.cli("start", at=START)
        self.cli("stop", at="2026-11-18T10:00:00.000010Z")
        self.cli("start", execution="b", at="2026-11-18T10:00:00.000020Z")
        self.cli("include", execution="b", thread=CONTINUATION, at="2026-11-18T10:00:00.000022Z")
        with patch.object(self.project, "registrations", side_effect=AssertionError("Archive scanned again")):
            self.otlp([log_record(ROOT_THREAD, AT + 7000, "closed"),
                       log_record(ROOT_THREAD, AT + 15000, "between"),
                       log_record(ROOT_THREAD, AT + 23000, "new-root"),
                       log_record(CONTINUATION, AT + 23000, "new-continuation")])
        self.assertEqual(self.archive_labels("a"), {"closed"})
        self.assertEqual(self.archive_labels("b"), {"new-root", "new-continuation"})

    def test_receiver_rejects_retired_controls_without_activating_a_saved_pending_range(self):
        setup = str(UUID(int=40))
        path = self.registration()
        self.receiver()
        original = path.read_bytes()
        for action, changes, message in (
            ("start", {"execution": "b", "thread": OTHER_THREAD, "after_turn": setup}, "Delayed activation"),
            ("arm", {"thread": None}, "Unknown registration operation"),
        ):
            with self.subTest(action=action):
                code, reply = self.direct(action, signer=self.key, **changes)
                self.assertEqual(code, 400)
                self.assertIn(message, reply["error"])
                self.assertEqual(path.read_bytes(), original)
                self.assertFalse(self.registration("b").exists())
        self.otlp([log_record(ROOT_THREAD, AT + 25000, "pending")])
        self.assertEqual(self.archive_labels("a"), set())
        with self.assertRaisesRegex(CaptureError, "saved registration never activated"):
            self.cli("include", thread=CONTINUATION, at="2026-11-18T10:00:00.000025Z")
        self.assertEqual(path.read_bytes(), original)
        self.cli("stop", at="2026-11-18T10:00:00.000030Z")
        self.assertEqual(read_json(path).get("pending_after_turn_id"), setup)
        self.otlp([log_record(ROOT_THREAD, AT + 25000, "late-pending")])
        self.assertEqual(self.archive_labels("a"), set())

    def test_receiver_respects_a_saved_after_turn_bound_for_late_records(self):
        setup = str(UUID(int=40))
        self.receiver()
        excluded = log_record(ROOT_THREAD, AT + 25000, "excluded-turn")
        excluded["attributes"].append(attribute("turn.id", setup))
        with patch.object(self.project, "registrations", side_effect=AssertionError("Archive scanned again")):
            self.otlp([log_record(ROOT_THREAD, AT + 5000, "setup"),
                       excluded, log_record(ROOT_THREAD, AT + 25000, "work")])
        self.assertEqual(self.archive_labels("a"), {"work"})

    def test_failed_registration_write_keeps_the_cached_range_open(self):
        self.receiver()
        self.cli("start", at=START)
        original = self.registration().read_bytes()
        with patch("common.registration.write_json", side_effect=OSError("Archive unavailable")):
            self.assertEqual(self.direct("stop", signer=self.key,
                                         at="2026-11-18T10:00:00.000010Z")[0], 503)
        self.assertEqual(self.registration().read_bytes(), original)
        self.otlp([log_record(ROOT_THREAD, AT + 11000, "still-open")])
        self.assertEqual(self.archive_labels("a"), {"still-open"})

    def test_failed_admission_write_retries_the_watermark_before_forwarding(self):
        self.receiver()
        self.cli("start", at=START)
        original = self.registration().read_bytes()
        packet = json.dumps(envelope([log_record(ROOT_THREAD, AT + 9000, "retried")])).encode()
        with patch("receiver.admission.write_json", side_effect=OSError("Archive unavailable")):
            self.assertEqual(self.post("/v1/logs", packet, {})[0], 503)
        self.assertEqual(self.registration().read_bytes(), original)
        self.assertEqual(self.archive_labels("a"), set())
        self.otlp([log_record(ROOT_THREAD, AT + 9000, "retried")])
        self.assertEqual(read_json(self.registration())["latest_admitted_ns"], AT + 9000)
        self.assertEqual(self.archive_labels("a"), {"retried"})

    def test_receiver_restart_restores_saved_registration_changes(self):
        self.receiver()
        self.cli("start", at=START)
        self.cli("include", thread=CONTINUATION, at=START)
        self.otlp([log_record(ROOT_THREAD, AT + 9000, "before-restart")])
        self.cli("stop", at="2026-11-18T10:00:00.000010Z")
        self.active_receiver.shutdown()
        with LoopbackReceiver(self.project) as restarted:
            self.port = restarted.server_port
            worker = Thread(target=restarted.serve_forever, kwargs={"poll_interval": 0.02})
            worker.start()
            try:
                with patch.object(self.project, "registrations", side_effect=AssertionError("Archive scanned again")):
                    self.otlp([log_record(CONTINUATION, AT + 8000, "delayed-continuation"),
                               log_record(ROOT_THREAD, AT + 11000, "after-stop")])
            finally:
                restarted.shutdown()
                worker.join()
        self.assertEqual(read_json(self.registration())["latest_admitted_ns"], AT + 9000)
        self.assertEqual(self.archive_labels("a"), {"before-restart", "delayed-continuation"})

    def test_status_combines_readiness_revisions_and_only_open_registrations(self):
        self.receiver()
        original = self.registration("open").read_bytes()
        settings = saved_settings(self.project)
        with patch("compose_service.SOURCE", self.modified_source()):
            report = self.cli("status", thread=None)
        self.assertTrue(report["ready"])
        self.assertEqual(report["config_id"], self.service.config_id)
        self.assertEqual(report["saved_config_id"], self.service.config_id)
        self.assertNotEqual(report["published_config_id"], report["saved_config_id"])
        self.assertEqual(report["port"], self.service.port)
        self.assertEqual(report["control"], "http")
        self.assertNotIn("services", report)
        self.assertNotIn("containers", report)
        self.assertEqual(report["open_registrations"], [{
            "task_id": "fixture", "execution_id": "open", "root_thread_id": ROOT_THREAD,
        }])
        self.assertEqual(self.registration("open").read_bytes(), original)
        self.assertEqual(saved_settings(self.project), settings)

    def test_status_rejects_a_receiver_from_another_installation(self):
        self.receiver()
        current = self.receiver_status()
        authority = self.service.authority / "compose-authority.json"
        original = authority.read_bytes()
        for field in ("project_id", "compose_project", "config_id", "rollout_source", "upstream"):
            with (self.subTest(field=field),
                  patch.object(self.active_receiver, "status", return_value={**current, field: "foreign"}),
                  patch("register.send_registration") as send):
                with self.assertRaisesRegex(CaptureError, "different service"):
                    self.cli("status", thread=None)
                with self.assertRaisesRegex(CaptureError, "different service"):
                    self.cli("start")
                send.assert_not_called()
        self.assertFalse(self.registration().exists())
        self.assertEqual(authority.read_bytes(), original)

    def test_status_reports_unavailable_collector_from_receiver_http(self):
        self.receiver()
        with patch("receiver.receiver.query", side_effect=OSError("Collector unavailable")):
            report = self.cli("status", thread=None)
        self.assertFalse(report["ready"])
        self.assertIn("HTTP 503", report["error"])
        self.assertEqual(report["saved_config_id"], self.service.config_id)

    def test_start_reports_unavailable_collector_without_recovery(self):
        self.receiver()
        with patch("compose_service.SOURCE", self.modified_source()):
            with (patch("receiver.receiver.query", side_effect=OSError("Collector unavailable")),
                  patch("register.send_registration") as send):
                with self.assertRaisesRegex(CaptureError, "Receiver.*HTTP 503"):
                    self.cli("start", at=START)
                send.assert_not_called()
            self.assertFalse(self.registration().exists())
            receipt = self.cli("start", at=START)
            self.assertTrue(receipt["receiver"]["ready"])
            self.assertEqual(receipt["receiver"]["config_id"], self.service.config_id)
            self.assertEqual(read_json(self.registration())["root_thread_id"], ROOT_THREAD)

    def check_readiness_reply_budget(self):
        instant = 1_000_000_000
        for remaining, delay, expected in ((180, 6, 10), (3, 2, 3)):
            with self.subTest(remaining=remaining):
                self.service.deadline = Deadline(instant + remaining * 1_000_000_000)
                clock = instant

                def delayed_status(_port, *, timeout):
                    nonlocal clock
                    self.assertEqual(timeout, expected)
                    if timeout < delay:
                        raise TimeoutError
                    clock += delay * 1_000_000_000
                    return self.receiver_status()

                with patch("common.deadline.time.time_ns", side_effect=lambda: clock), \
                        patch.object(self.service, "containers") as inspect:
                    running = {name: {"Id": name, "State": {"Running": True}}
                               for name in ("receiver", "collector")}
                    self.assertTrue(self.service.wait_ready(running, delayed_status, START)["ready"])
                inspect.assert_not_called()

    def test_provision_reuses_installed_services_without_creating_registration(self):
        self.receiver(admin=True)
        settings = saved_settings(self.project)
        with patch.object(ComposeService, "compose", side_effect=AssertionError("Services already running")):
            report = self.cli("provision", thread=None)
        self.check_readiness_reply_budget()
        self.assertTrue(report["ready"])
        self.assertEqual(saved_settings(self.project), settings)
        self.assertEqual(list(self.project.registrations()), [])

    def test_changed_source_closes_only_the_owned_range_and_can_start_and_include(self):
        self.receiver()
        self.cli("start", at=START)
        turn = str(UUID(int=40))
        next_turn = str(UUID(int=41))
        end = "2026-11-18T10:00:00.000050Z"
        next_start = "2026-11-18T10:00:00.000081Z"
        self.rollout(ROOT_THREAD, events=[
            {"type": "event_msg", "timestamp": end,
             "payload": {"type": "task_complete", "turn_id": turn}},
            {"type": "event_msg", "timestamp": next_start,
             "payload": {"type": "task_started", "turn_id": next_turn}},
        ])
        with patch("compose_service.SOURCE", self.modified_source()):
            receipt = self.cli("stop", at=end, turn_id=turn)
            started = self.cli("start", execution="b", at=next_start, turn_id=next_turn)
            self.cli("include", execution="b", thread=CONTINUATION, at="2026-11-18T10:00:00.000090Z")
        record = read_json(self.registration())
        self.assertEqual(receipt["registration"], self.registration().relative_to(self.primary).as_posix())
        self.assertEqual(record["end_utc"], end)
        self.assertEqual(record["end_turn_id"], turn)
        self.assertEqual(record["threads"], [{"id": ROOT_THREAD, "start_utc": "2026-11-18T10:00:00.000000Z",
                                              "end_utc": end, "end_turn_id": turn}])
        after = read_json(self.registration("b"))
        self.assertEqual(started["boundary_utc"], next_start)
        self.assertEqual(after["start_turn_id"], next_turn)
        self.assertEqual([item["id"] for item in after["threads"]], [ROOT_THREAD, CONTINUATION])
        self.exec.assert_not_called()

    def test_invalid_credentials_identity_rollout_and_boundaries_keep_registry_intact(self):
        self.receiver()
        self.cli("start", at=START)
        original = self.registration().read_bytes()
        foreign_key = control_key("fe" * 32, "de" * 32)
        rejected = [
            (401, dict()),
            (401, dict(exporter=True)),
            (401, dict(signer=foreign_key)),
            (409, dict(signer=self.key, project_id="another repository")),
            (409, dict(signer=self.key, instance_id="another receiver")),
            (400, dict(signer=self.key, thread=UNRELATED)),
            (400, dict(signer=self.key, at="2026-11-18T09:00:00Z")),
        ]
        for code, argument in rejected:
            with self.subTest(argument=argument):
                self.assertEqual(self.direct("stop", **argument)[0], code)
                self.assertEqual(self.registration().read_bytes(), original)
        self.assertEqual(self.direct("include", signer=self.key, thread=OTHER_THREAD, at=START)[0], 400)
        self.assertEqual(self.registration().read_bytes(), original)
        mismatched = {**read_json(self.registration()), "execution_id": "wrong"}
        write_json(self.registration(), mismatched)
        self.assertEqual(self.direct("stop", signer=self.key)[0], 400)
        self.assertEqual(read_json(self.registration()), mismatched)
        self.assertFalse((self.registration().parent / "otel").exists())
        with patch("register.control_key", return_value=foreign_key):
            with self.assertRaisesRegex(CaptureError, "HTTP 401"):
                self.cli("stop")
        with self.assertRaisesRegex(CaptureError, "supports HTTP control"):
            self.cli("stop", legacy_installed=True)
        self.exec.assert_not_called()

    def test_missing_collector_output_logs_the_wait_timeout(self):
        self.receiver()
        self.cli("start", at=START)
        before = self.receiver_status()["counts"].get("failed_requests", 0)
        record = log_record(ROOT_THREAD, AT + 9000, "private log body")
        client_token = self.service.settings["client_token"]
        collector_reply = {"partialSuccess": {"rejectedLogRecords": "0", "errorMessage": "private Collector reply"}}

        with (patch("receiver.receiver.query", return_value=collector_reply) as forward,
              patch("receiver.receiver.time") as clock,
              redirect_stderr(io.StringIO()) as errors):
            clock.monotonic.side_effect = [0, 1.975, 2]
            status_code, reply = self.post("/v1/logs", json.dumps(envelope([record])).encode(), {
                "X-Amiga-Codex-Capture": client_token,
            })

        forward.assert_called_once()
        (url, forwarded, token), options = forward.call_args
        self.assertEqual((url, token, options),
                         ("http://collector:4318/v1/logs", self.service.settings["token"], {"timeout": 1}))
        [group] = forwarded["resourceLogs"]
        [scope] = group["scopeLogs"]
        self.assertEqual(scope["logRecords"], [record])
        self.assertIn(attribute("capture.route", "fixture/a"), group["resource"]["attributes"])
        self.assertEqual(clock.monotonic.call_count, 3)
        clock.sleep.assert_called_once_with(0.025)
        self.assertEqual((status_code, reply), (503, {"error": "Could not process or export the capture request."}))
        self.assertEqual(self.receiver_status()["counts"]["failed_requests"], before + 1)
        self.assertEqual(errors.getvalue().splitlines(), [
            "Capture request failed for /v1/logs while attempting to wait for complete Collector output. "
            "No complete usable file arrived within 2 seconds.",
        ])

    def test_admission_watermark_and_closed_range_keep_archive_routes_independent(self):
        self.receiver()
        self.cli("start", at=START)
        self.cli("start", execution="b", thread=OTHER_THREAD, at=START)
        self.cli("include", thread=CONTINUATION, at=START)
        self.check_rollout_lookup_reuse()
        self.otlp([log_record(thread, AT + 9000, label) for thread, label in [
            (ROOT_THREAD, "root"), (CHILD_THREAD, "child"), (CONTINUATION, "continuation"),
            (OTHER_THREAD, "other"), (UNRELATED, "unrelated"),
        ]])
        accepted = {"traceId": "12" * 16, "spanId": "34" * 8, "name": "accepted",
                    "startTimeUnixNano": str(AT + 8000), "endTimeUnixNano": str(AT + 9000),
                    "attributes": [attribute("conversation.id", CHILD_THREAD)]}
        unmatched = {**accepted, "spanId": "56" * 8, "name": "unmatched",
                     "attributes": [attribute("conversation.id", UNRELATED)]}
        self.emit("/v1/traces", {"resourceSpans": [{"scopeSpans": [{"spans": [accepted, unmatched]}]}]})
        trace_paths = (self.registration("a").parent / "otel").glob("traces-*.jsonl")
        self.assertEqual([span for path in trace_paths for group in read_json(path)["resourceSpans"]
                          for scope in group["scopeSpans"] for span in scope["spans"]], [accepted])
        self.assertEqual(list((self.registration("b").parent / "otel").glob("traces-*.jsonl")), [])
        with self.assertRaisesRegex(CaptureError, "Telemetry accepted after"):
            self.cli("stop", at="2026-11-18T10:00:00.000008Z")
        self.assertIsNone(read_json(self.registration())["end_utc"])
        self.cli("stop", at="2026-11-18T10:00:00.000010Z")
        self.otlp([log_record(ROOT_THREAD, AT + 7000, "delayed"),
                   log_record(ROOT_THREAD, AT + 11000, "after"),
                   log_record(OTHER_THREAD, AT + 11000, "still-open")])
        self.assertEqual(self.archive_labels("a"), {"root", "child", "continuation", "delayed", ROOT_THREAD,
                                                   CHILD_THREAD, str(UUID(int=50)), str(UUID(int=51)),
                                                   "archived child", "archived child again"})
        self.assertEqual(self.archive_labels("b"), {"other", "still-open"})
        self.assertIsNone(read_json(self.registration("b"))["end_utc"])

    def check_rollout_lookup_reuse(self):
        parent = self.rollout(ROOT_THREAD)
        child_source = {"subagent": {"thread_spawn": {"parent_thread_id": ROOT_THREAD}}}
        child = self.rollout(CHILD_THREAD, source=child_source, directory="archived_sessions")
        (self.args.codex_home / "sessions" / child.name).unlink(missing_ok=True)
        initial = list(self.args.codex_home.rglob("rollout-*.jsonl"))
        self.assertIn(parent, initial)
        self.assertIn(child, initial)
        def send(*threads):
            self.otlp([log_record(thread, AT + 9000) for thread in threads])

        def verify_sweep():
            self.assertCountEqual([call.args[0] for call in walk.call_args_list], [
                self.args.codex_home / "sessions", self.args.codex_home / "archived_sessions",
            ])
            walk.reset_mock()

        def verify_header_reads(paths):
            self.assertCountEqual([call.args[0] for call in read_header.call_args_list], paths)
            read_header.reset_mock()

        with patch("receiver.rollouts.os.walk", wraps=os.walk) as walk, \
                patch.object(rollouts, "read_rollout_header", wraps=rollouts.read_rollout_header) as read_header:
            send(ROOT_THREAD, CHILD_THREAD)
            verify_sweep()
            verify_header_reads(initial)

            send(ROOT_THREAD, CHILD_THREAD)
            walk.assert_not_called()
            read_header.assert_not_called()

            new_thread, newest_thread = str(UUID(int=50)), str(UUID(int=51))
            newer = self.rollout(new_thread, source=child_source)
            newest = self.rollout(newest_thread, source=child_source, directory="archived_sessions")
            send(new_thread, newest_thread, UNRELATED)
            verify_sweep()
            verify_header_reads([newer, newest])

            child.unlink()
            moved = self.rollout(CHILD_THREAD, source=child_source)
            send(CHILD_THREAD)
            verify_sweep()
            verify_header_reads([moved])

            send(CHILD_THREAD)
            walk.assert_not_called()
            read_header.assert_not_called()

            # Keep the old path present while changing the session found by a normal read.
            relocated = self.args.codex_home / "archived_sessions" / parent.name
            relocated.write_bytes(parent.read_bytes())
            parent.write_bytes(newer.read_bytes())
            send(ROOT_THREAD)
            verify_sweep()
            verify_header_reads([relocated])

            send(ROOT_THREAD, CHILD_THREAD)
            walk.assert_not_called()
            read_header.assert_not_called()

            archived_child = self.args.codex_home / "archived_sessions" / moved.name
            archived_child.write_bytes(moved.read_bytes())
            moved.write_bytes(newer.read_bytes())
            send(UNRELATED)
            verify_sweep()
            verify_header_reads([archived_child])

            self.otlp([log_record(CHILD_THREAD, AT + 9000, "archived child")])
            self.assertIn("archived child", self.archive_labels("a"))
            verify_sweep()
            read_header.assert_not_called()

            self.otlp([log_record(CHILD_THREAD, AT + 9000, "archived child again")])
            self.assertIn("archived child again", self.archive_labels("a"))
            walk.assert_not_called()
            read_header.assert_not_called()

    def test_direct_control_cannot_start_after_upgrade_closed_check(self):
        self.receiver(admin=True)
        self.cli("start", at=START)
        args = SimpleNamespace(project=self.primary, rollback=False)
        registration = self.registration()
        original = registration.read_bytes()

        def replace(service, stage):
            for action, changes in (
                ("start", {"execution": "b"}),
                ("stop", {"at": "2026-11-18T10:00:00.000020Z"}),
            ):
                code, response = self.direct(action, signer=self.key, **changes)
                self.assertEqual(code, 409)
                self.assertIn("Capture control is busy", response["error"])
            self.assertFalse(self.registration("b").exists())
            self.assertEqual(registration.read_bytes(), original)
            self.assertTrue(status(self.port)["ready"])
            return {"ready": True, "config_id": service.config_id}

        with patch("compose_service.SOURCE", self.modified_source()), \
                patch("upgrade.status", lambda _port, timeout: status(self.port, timeout=timeout)), \
                patch.object(ComposeService, "compose") as compose, patch("upgrade.replace_services", replace):
            report = upgrade(args, self.primary)
        self.assertEqual(report["status"], "upgraded")
        self.assertNotEqual(report["config_id"], self.service.config_id)
        self.assertEqual(registration.read_bytes(), original)
        self.assertIsNone(read_json(registration)["end_utc"])
        self.assertFalse((self.project.control / "control-mutation").exists())
        compose.assert_called_once_with("Capture upgrade configuration", "config", "--quiet")

    def test_live_start_and_confirmation_preserve_deadline_and_native_needs_no_docker(self):
        with patch.object(ComposeService, "wait_engine", side_effect=AssertionError("Native capture uses Docker")), \
                patch("register.send_registration", side_effect=AssertionError("Native capture uses HTTP")):
            self.cli("start", execution="native", otel=False, at=START)
            native = self.cli("stop", execution="native", at="2026-11-18T10:00:00.000003Z")
            self.assertEqual(native["boundary_utc"], "2026-11-18T10:00:00.000003Z")
        self.provision()
        self.receiver()
        now = AT + 5000

        class CaptureClock(datetime):
            @classmethod
            def now(cls, tz=None):
                return datetime(2026, 11, 18, 10, 0, 0, 5, UTC).astimezone(tz)

        with patch("time.time_ns", return_value=now), patch("common.registration.datetime", CaptureClock):
            receipt = self.cli("start")
        self.assertFalse((self.registration().parent / "otel").exists())
        self.assertEqual(receipt.get("status"), "registered")
        self.assertEqual(receipt["registration_path"], str(self.registration()))
        self.assertEqual(receipt["deadline_ns"], now + 180 * 1_000_000_000)
        self.assertEqual(read_json(self.registration())["startup"]["deadline_ns"], receipt["deadline_ns"])
        with patch("time.time_ns", return_value=now + 1000):
            self.assertEqual(self.cli("confirm", wait_seconds=0)["status"], "pending")
            self.otlp([log_record(ROOT_THREAD, now + 700, "fresh")])
            proved = self.cli("confirm", wait_seconds=0)
        self.assertEqual(proved["status"], "confirmed")
        self.assertEqual(proved["record"]["event_ns"], now + 700)
        with patch("time.time_ns", return_value=receipt["deadline_ns"]):
            with self.assertRaisesRegex(CaptureError, "deadline expired"):
                self.cli("confirm", wait_seconds=0)

    def test_start_rejects_receipts_without_a_matching_primary_archive(self):
        self.receiver()
        path = self.registration()
        relative = path.relative_to(self.primary).as_posix()
        claim = {"action": "start", "task_id": "fixture", "execution_id": "a", "thread_id": ROOT_THREAD,
                 "boundary_utc": START, "registration": relative}
        self.assertTrue(self.registration("other").is_file())
        with patch("register.send_registration", return_value=claim):
            with self.assertRaisesRegex(CaptureError, "Cannot verify registration"):
                self.cli("start")
        self.assertFalse(path.exists())

        receipt = self.cli("start", at=START)
        wrong_path = self.registration("other").relative_to(self.primary).as_posix()
        with patch("register.send_registration", return_value={**receipt, "registration": wrong_path}):
            with self.assertRaisesRegex(CaptureError, "receipt does not match registration"):
                self.cli("start", at=START)

if __name__ == "__main__":
    unittest.main()
