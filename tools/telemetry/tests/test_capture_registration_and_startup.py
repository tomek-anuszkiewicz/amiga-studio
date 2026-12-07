"""Exercise archive startup proof, Compose identity and the receiver admission boundary."""

from collections import Counter
from contextlib import redirect_stderr, redirect_stdout
from datetime import UTC, datetime
from email.message import Message
from functools import cached_property
from hashlib import sha256
from http.client import HTTPConnection
import io
import json
import os
from pathlib import Path
import subprocess
import sys
from threading import Thread
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from uuid import UUID

from capture_fixtures import (
    FLAT_FILES, FLAT_SNAPSHOT, NO_SERVICE_CASES, PRE_REST_FILES, PRE_REST_SNAPSHOT, case_directory,
    fixture_python_environment, frozen_snapshot, revision_digest,
)

CAPTURE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(CAPTURE))
from common.control import ENDPOINT, IDENTITY, authorization, control_key
from common.deadline import Deadline
from common.registration import CaptureError, epoch_ns, path_identity, read_json, write_json
from compose_service import (
    COLLECTOR_IMAGE, CONFIG_LABEL, LABEL, PROJECT_LABEL, ComposeService,
    copy_runtime_file, rename_without_overwrite, saved_settings,
)
from confirmation import confirm
from control import send_registration, status
from receiver.admission import Admission
from receiver.project import HostCheckouts, MountedProject
from receiver.receiver import CollectorOutput, Receiver
from receiver.registration import baseline
from register import arguments, host_request, main
from registry import Project
from snapshots import PREVIOUS_LAYOUT_CONFIG, capture_data_paths, service_config_id
from upgrade import upgrade


ROOT_THREAD = str(UUID(int=1))
CONTINUATION = str(UUID(int=2))
OTHER_THREAD = str(UUID(int=3))
CHILD_THREAD = str(UUID(int=4))
UNRELATED = str(UUID(int=5))
START = "2026-11-18T10:00:00Z"
AT = epoch_ns(START)
ROUTE = "fixture/execution"
SAVED_RECEIVER_DRIVER = Path(__file__).with_name("fixtures") / "run_saved_receiver.py"
NEW_SNAPSHOT = (
    "collector/collector.yaml", "common/__init__.py", "common/archive.py", "common/control.py",
    "common/deadline.py", "common/otlp.py", "common/registration.py", "common/rollouts.py", "compose.yaml",
    "receiver/__init__.py", "receiver/admission.py", "receiver/project.py", "receiver/receiver.py",
    "receiver/registration.py", "receiver/rollouts.py",
)


def attribute(key, value):
    return {"key": key, "value": {"stringValue": value}}


def log_record(thread, event, value=None):
    return {"timeUnixNano": str(event),
            "attributes": [attribute("conversation.id", thread)],
            "body": {"stringValue": value or thread}}


def envelope(records, route=ROUTE, diagnostic=False):
    attributes = [attribute("capture.route", route)]
    if diagnostic:
        attributes.append({"key": "capture.diagnostic", "value": {"boolValue": True}})
    return {"resourceLogs": [{"resource": {"attributes": attributes},
                              "scopeLogs": [{"logRecords": records}]}]}


def log_line(thread, event, route=ROUTE, diagnostic=False):
    return json.dumps(envelope([log_record(thread, event)], route, diagnostic)).encode() + b"\n"


def fake_git(cwd, *args):
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, check=True)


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


class ServiceFixture:
    def setUp(self):
        if self._testMethodName in NO_SERVICE_CASES:
            return
        self.root = case_directory(self)
        self.primary = self.root / "sessions"
        self.ignore = self.primary / ".gitignore"
        self.args = SimpleNamespace(port=4318, codex_home=self.root / "codex", collector_image=None)

    @cached_property
    def project(self):
        return Project(self.primary, self.primary)

    def provision(self):
        service = ComposeService(self.project, self.args, Deadline.start(10))
        service.persist(self.primary)
        return service

    def save_revision(self, service, **changes):
        settings = {**service.settings, **changes}
        config_id = revision_digest(settings, service.contents)
        write_json(service.root / "compose-settings.json", {**settings, "config_id": config_id})

    def load_installation(self):
        return ComposeService(self.project, self.args, Deadline.start(10), revision="saved")

    def select_settings_input(self):
        # This case already opened its Project before changing the saved settings.
        settings = read_json(self.root / "settings-input.json")
        write_json(self.project.service_root / "compose-settings.json", settings)
        return settings["config_id"]

    def saved_receiver(self, service, module):
        variables = {name: value for name, value in service.env.items() if name.startswith("CAPTURE_")}
        ready = self.root / "receiver.port"
        driver = SAVED_RECEIVER_DRIVER.read_text(encoding="utf-8")
        process = subprocess.Popen(
            [sys.executable, "-B", "-c", driver, module, str(self.primary), str(ready)],
            cwd=service.code, env={**fixture_python_environment(), **variables},
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, encoding="utf-8",
        )

        def stop_process():
            if process.poll() is None:
                process.kill()
            process.communicate(timeout=5)

        self.addCleanup(stop_process)
        deadline = time.monotonic() + 10
        while not ready.exists() and process.poll() is None and time.monotonic() < deadline:
            time.sleep(0.02)
        if not ready.exists():
            if process.poll() is None:
                process.kill()
            _, errors = process.communicate(timeout=5)
            self.fail(f"Saved Receiver failed to bind loopback: {errors}")
        return int(ready.read_text(encoding="utf-8"))


class ServicePathsTests(ServiceFixture, unittest.TestCase):
    def test_new_installation_derives_a_name_and_reloads_it(self):
        service = self.provision()
        expected = f"amiga-capture-{self.project.identity[:24]}"
        self.assertEqual(saved_settings(self.project)["compose_project"], expected)
        loaded = ComposeService(self.project, self.args, Deadline.start(10))
        self.assertFalse(loaded.new)
        self.assertEqual(loaded.name, expected)
        self.assertEqual(loaded.config_id, service.config_id)
        self.assertEqual(tuple(loaded.contents), NEW_SNAPSHOT)
        saved = {path.relative_to(loaded.code).as_posix(): path for path in loaded.code.rglob("*")}
        self.assertEqual({name for name, path in saved.items() if path.is_dir()}, {"collector", "common", "receiver"})
        self.assertEqual({name for name, path in saved.items() if path.is_file()}, set(NEW_SNAPSHOT))
        for filename in NEW_SNAPSHOT:
            with self.subTest(filename=filename):
                self.assertEqual(saved[filename].read_bytes(),
                                 (CAPTURE / filename).read_bytes().replace(b"\r\n", b"\n"))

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

    def test_saved_snapshot_rejects_missing_extra_mixed_and_changed_entries(self):
        service = self.provision()
        module = service.code / "receiver/receiver.py"
        original = module.read_bytes()
        module.unlink()
        with self.assertRaisesRegex(CaptureError, "saved service snapshot is incomplete or unexpected"):
            self.load_installation()
        module.write_bytes(original)
        for name in ("common/extra.py", "control.py"):
            with self.subTest(name=name):
                extra = service.code / name
                extra.touch()
                with self.assertRaisesRegex(CaptureError, "saved service snapshot is incomplete or unexpected"):
                    self.load_installation()
                extra.unlink()
        module.write_bytes(original + b"\n# changed saved bytes\n")
        with self.assertRaisesRegex(CaptureError, "saved service snapshot differs"):
            self.load_installation()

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

    def test_reloads_compose_name_from_the_saved_revision(self):
        config_id = self.select_settings_input()
        loaded = self.provision()
        self.assertFalse(loaded.new)
        self.assertEqual(loaded.name, "amiga-capture")
        self.assertEqual(loaded.env["CAPTURE_COMPOSE_PROJECT"], "amiga-capture")
        self.assertEqual(loaded.config_id, config_id)
        self.assertEqual(loaded.env["CAPTURE_PROJECT_ID"], self.project.identity)
        self.assertEqual(saved_settings(self.project)["compose_project"], "amiga-capture")
        with patch.object(loaded, "call") as docker_call:
            loaded.compose("fixture", "config", "--quiet")
        docker_call.assert_called_once_with(
            "fixture", "compose", "--project-name", "amiga-capture", "--file",
            str(loaded.code / "compose.yaml"), "config", "--quiet",
        )

    def test_shared_project_disables_orphan_removal_even_if_enabled_by_the_caller(self):
        self.select_settings_input()
        with patch.dict(os.environ, {"COMPOSE_REMOVE_ORPHANS": "true"}):
            loaded = self.provision()
        self.assertEqual(loaded.env["COMPOSE_REMOVE_ORPHANS"], "false")

    def test_short_name_requires_full_git_identity_and_matching_options(self):
        service = self.load_installation()
        self.select_settings_input()
        with self.assertRaisesRegex(CaptureError, "settings differ from the saved project"):
            ComposeService(self.project, self.args, Deadline.start(10))

        self.save_revision(service, compose_project="amiga-capture")
        self.args.port += 1
        with self.assertRaisesRegex(CaptureError, "settings differ from the saved project"):
            ComposeService(self.project, self.args, Deadline.start(10))

    def test_saved_compose_name_is_part_of_the_configuration_digest(self):
        self.select_settings_input()
        with self.assertRaisesRegex(CaptureError, "different capture service revision"):
            ComposeService(self.project, self.args, Deadline.start(10))

    def test_settings_code_and_authority_use_distinct_paths_outside_the_archive(self):
        service = self.provision()
        root = self.primary / ".agent/tools/workflow-capture"
        self.assertEqual(Path(service.env["CAPTURE_CODE"]), root / "compose" / service.config_id)
        self.assertEqual(Path(service.env["CAPTURE_AUTHORITY"]), root / "authority")
        self.assertEqual(set(root.iterdir()), {
            root / "authority", root / "compose", root / "compose-settings.json",
            root / "receiver", root / "collector",
        })
        config = saved_settings(self.project)
        self.assertEqual(config["config_id"], service.config_id)
        authority = root / "authority/compose-authority.json"
        self.assertEqual(json.loads(authority.read_text(encoding="utf-8"))["project_id"], self.project.identity)
        self.assertEqual(self.project.control, root / "receiver")
        self.assertEqual(self.project.spool, root / "collector/spool")
        self.assertEqual(list(self.project.control.iterdir()), [])
        self.assertTrue(self.project.spool.is_dir())
        self.assertTrue(self.project.archive.is_dir())
        self.assertFalse((self.project.archive / "_receiver").exists())

    def test_mounted_receiver_accepts_only_archive_and_separate_runtime_data_paths(self):
        service = self.load_installation()
        with patch("receiver.project.MOUNTED_PROJECT", self.primary), \
                patch("receiver.project.MOUNTED_AUTHORITY", service.authority), \
                patch("receiver.project.MOUNTED_RECEIVER_STATE", self.project.control), \
                patch("receiver.project.MOUNTED_COLLECTOR_OUTPUT", self.project.spool), \
                patch.dict(os.environ, {"CAPTURE_PROJECT_ID": self.project.identity}):
            mounted = MountedProject()
        self.assertEqual(mounted.control, self.project.control)
        self.assertEqual(mounted.spool, self.project.spool)
        mounted.authority = lambda: {"archive_ignored": True, "service_ignored": True}
        for path in (mounted.archive / "task/execution/otel/logs.jsonl",
                     mounted.control / "lineage-source.json", mounted.spool / "logs-ticket.jsonl"):
            mounted.require_ignored(path)
        for path in (service.root / "compose-settings.json", service.code / "receiver/receiver.py",
                     service.authority / "compose-authority.json", mounted.archive, mounted.control, mounted.spool):
            with self.subTest(path=path), self.assertRaisesRegex(CaptureError, "outside the ignored"):
                mounted.require_ignored(path)
        mounted.authority = lambda: {"archive_ignored": True}
        with self.assertRaisesRegex(CaptureError, "outside the ignored"):
            mounted.require_ignored(mounted.control / "lineage-source.json")

    def test_native_receiver_state_cannot_overwrite_tracked_data(self):
        state = self.project.control / "tracked.json"
        with self.assertRaisesRegex(CaptureError, "Receiver state contains tracked files"):
            self.project.prepare()
        self.assertEqual(state.read_bytes(), b"preserved state\n")

    def test_invalid_saved_revision_is_rejected_before_selecting_runtime_paths(self):
        with self.assertRaisesRegex(CaptureError, "saved service revision is invalid"):
            Project(self.primary, self.primary)

    def test_missing_ignore_rule_or_tracked_content_blocks_private_service_writes(self):
        root = self.primary / ".agent/tools/workflow-capture"
        with self.assertRaisesRegex(CaptureError, "ignore the entire service directory"):
            self.provision()
        self.assertFalse(root.exists())
        self.ignore.write_text(".agent/task-archives/\n.agent/tools/\n", encoding="utf-8")
        root.mkdir(parents=True)
        tracked = root / "tracked.txt"
        tracked.touch()
        fake_git(self.primary, "add", "-f", str(tracked))
        with self.assertRaisesRegex(CaptureError, "service directory must be untracked"):
            self.provision()
        self.assertEqual(list(root.iterdir()), [tracked])

    def test_legacy_configuration_or_credential_backup_blocks_provision(self):
        for name in ("compose", "compose-authority.json", "compose-settings.json",
                     "compose-settings.before-output-isolation-fixture.json"):
            with self.subTest(name=name):
                path = self.project.archive / "_receiver" / name
                if name != "compose":
                    path.touch()
                with self.assertRaisesRegex(CaptureError, "migrate the legacy service files"):
                    self.provision()
                self.assertTrue(path.is_file())
                path.unlink()

    def test_session_bind_inside_the_archive_or_covering_the_primary_is_refused(self):
        for home in (self.project.archive, self.primary.parent):
            with self.subTest(home=home):
                self.args.codex_home = home
                with self.assertRaisesRegex(CaptureError, "must be separate from the capture paths"):
                    self.provision()

    def revised_installation(self):
        return (self.load_installation(), self.primary / "selected-source",
                SimpleNamespace(project=self.primary, rollback=False))

    def archive_layout_installation(self):
        installed = self.load_installation()
        self.assertEqual(tuple(installed.contents), FLAT_FILES)
        self.assertTrue(installed.has_control)
        self.assertEqual(self.project.control, self.project.archive / "_receiver")
        self.assertEqual(self.project.spool, self.project.control / "collector-output")
        return installed

    def test_upgrade_moves_legacy_state_and_spool_out_of_task_archives(self):
        installed = self.archive_layout_installation()
        cache = installed.control / "lineage-source.json"
        spool = installed.spool / "logs-pending.jsonl"
        private = installed.control / "control.json"
        registration = self.project.registration_path("task", "execution")
        registered = registration.read_bytes()
        engine = UpgradeEngine(self, installed)
        args = SimpleNamespace(project=self.primary, rollback=False)
        write_json(registration, {**read_json(registration), "end_utc": None})
        open_registration = registration.read_bytes()
        with patch("compose_service.docker") as docker:
            with self.assertRaisesRegex(CaptureError, "Close all capture registrations"):
                upgrade(args, self.primary)
        docker.assert_not_called()
        self.assertEqual(registration.read_bytes(), open_registration)
        self.assertEqual(saved_settings(self.project), installed.settings)
        registration.write_bytes(registered)
        with patch("compose_service.docker", engine.docker), patch("upgrade.status", engine.status):
            report = upgrade(args, self.primary)
        backup = self.primary / report["previous_layout"]
        current = Project(self.primary, self.primary)
        self.assertFalse(installed.control.exists())
        self.assertEqual((current.control / cache.name).read_bytes(), b'{"descendant":"parent"}\n')
        self.assertEqual((backup / cache.name).read_bytes(), b'{"descendant":"parent"}\n')
        self.assertEqual((current.spool / spool.name).read_bytes(), b'{"pending":true}\n')
        self.assertEqual((backup / private.name).read_bytes(), b'{"token":"historical-credential"}\n')
        self.assertFalse((current.control / private.name).exists())
        self.assertEqual(registration.read_bytes(), registered)
        self.assertEqual([action for action, _ in engine.actions], ["config", "stop", "up"])

    def test_failed_layout_switch_restores_old_services_and_preserves_new_pending_output(self):
        installed = self.archive_layout_installation()
        cache = installed.control / "lineage-source.json"
        engine = UpgradeEngine(self, installed, fail_after_receiver=True)

        def docker(*args, **kwargs):
            result = engine.docker(*args, **kwargs)
            if result.returncode:
                (Path(kwargs["env"]["CAPTURE_COLLECTOR_OUTPUT"]) / "late.jsonl").write_bytes(b"late output\n")
            return result

        args = SimpleNamespace(project=self.primary, rollback=False)
        with patch("compose_service.docker", docker), patch("upgrade.status", engine.status):
            with self.assertRaisesRegex(CaptureError, "installed revision was restored"):
                upgrade(args, self.primary)
        self.assertEqual(saved_settings(self.project)["config_id"], installed.config_id)
        self.assertEqual((installed.spool / "late.jsonl").read_bytes(), b"late output\n")
        self.assertEqual(cache.read_bytes(), b"{}\n")
        self.assertEqual(set(engine.revisions.values()), {installed.config_id})
        self.assertFalse((installed.root / "previous-layout").exists())
        with patch("compose_service.docker", engine.docker), patch("upgrade.status", engine.status):
            report = upgrade(args, self.primary)
        self.assertEqual(report["status"], "upgraded")
        current = Project(self.primary, self.primary)
        self.assertEqual((current.spool / "late.jsonl").read_bytes(), b"late output\n")

    def test_interrupted_spool_copy_leaves_rollback_without_partial_input(self):
        installed = self.archive_layout_installation()
        original = installed.spool / "logs-pending.jsonl"
        args = SimpleNamespace(project=self.primary, rollback=True)
        selected = ComposeService(self.project, args, Deadline.start(10), revision="upgrade")
        # The upgrade saves the selected snapshot before stopping the installed services.
        selected.persist_code()
        destination = selected.spool / original.name
        engine = UpgradeEngine(self, installed)
        with patch("compose_service.docker", engine.docker):
            installed.compose("Capture migration stop", "stop", "receiver", "collector")

        # Exit during the actual file write without running Python cleanup.
        child = """
import os
from pathlib import Path
import sys
sys.path.insert(0, sys.argv[1])
from compose_service import copy_runtime_file
from registry import Project

class InterruptedWrite:
    def __init__(self, stream):
        self.stream = stream
    def __enter__(self):
        return self
    def __exit__(self, *_):
        self.stream.close()
    def write(self, data):
        self.stream.write(data[:3])
        self.stream.flush()
        os._exit(83)

open_path = Path.open
def open_for_copy(path, mode="r", *args, **kwargs):
    stream = open_path(path, mode, *args, **kwargs)
    return InterruptedWrite(stream) if mode == "xb" else stream

primary, source, destination = map(Path, sys.argv[2:])
project = Project(primary, primary)
Path.open = open_for_copy
copy_runtime_file(project, source, destination)
"""
        result = subprocess.run(
            [sys.executable, "-B", "-c", child, str(CAPTURE), str(self.primary), str(original), str(destination)],
            capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(result.returncode, 83, result.stderr)
        with patch("compose_service.docker", engine.docker), patch("upgrade.status", engine.status):
            self.assertEqual(upgrade(args, self.primary)["status"], "restored")
        self.assertFalse(destination.exists())
        self.assertEqual(original.read_bytes(), b"complete pending output\n")
        self.assertEqual(original.stat().st_nlink, 1)
        self.assertEqual(set(engine.revisions.values()), {installed.config_id})
        self.assertTrue(all(engine.running.values()))

    def test_expired_cutover_stops_selected_services_and_restores_with_a_fresh_deadline(self):
        installed = self.archive_layout_installation()
        engine = UpgradeEngine(self, installed)
        now = AT
        recovery_deadlines = []
        late = installed.spool / "late.jsonl"

        def docker(deadline, stage, args, *, env=None, **options):
            nonlocal now
            deadline.remaining(stage)
            result = engine.docker(deadline, stage, args, env=env, **options)
            if stage == "Capture upgrade":
                (Path(env["CAPTURE_COLLECTOR_OUTPUT"]) / late.name).write_bytes(b"late output\n")
                self.assertEqual(set(engine.revisions.values()), {env["CAPTURE_CONFIG_ID"]})
                now = deadline.expires_ns
            elif "rollback" in stage:
                recovery_deadlines.append(deadline.expires_ns)
                if stage == "Capture rollback":
                    self.assertEqual(late.read_bytes(), b"late output\n")
            return result

        args = SimpleNamespace(project=self.primary, rollback=False)
        with patch("compose_service.docker", docker), patch("upgrade.status", engine.status), \
                patch("time.time_ns", side_effect=lambda: now):
            with self.assertRaisesRegex(CaptureError, "deadline expired.*installed revision was restored"):
                upgrade(args, self.primary)
        self.assertEqual([action for action, _ in engine.actions], ["config", "stop", "up", "config", "stop", "up"])
        self.assertEqual(engine.actions[4], ("stop", engine.actions[2][1]))
        self.assertEqual(engine.actions[5], ("up", installed.config_id))
        self.assertEqual(recovery_deadlines, [now + 180 * 10**9] * 3)
        self.assertEqual(saved_settings(self.project)["config_id"], installed.config_id)
        self.assertTrue(all(engine.running.values()))

    def test_spool_publication_preserves_a_conflict_created_after_staging(self):
        service = self.load_installation()
        original = service.control / "pending.jsonl"
        destination = service.spool / original.name

        def publish(temporary, target):
            self.assertEqual(temporary.read_bytes(), original.read_bytes())
            self.assertFalse(temporary.is_relative_to(service.spool))
            self.assertEqual(temporary.stat().st_dev, target.parent.stat().st_dev)
            target.write_bytes(b"other pending output\n")
            rename_without_overwrite(temporary, target)

        with patch("compose_service.rename_without_overwrite", publish):
            with self.assertRaisesRegex(CaptureError, "Conflicting runtime migration destination"):
                copy_runtime_file(self.project, original, destination)
        self.assertEqual(original.read_bytes(), b"complete pending output\n")
        self.assertEqual(destination.read_bytes(), b"other pending output\n")
        self.assertEqual(list(service.spool.parent.iterdir()), [service.spool])

    def test_retention_failure_after_settings_publication_finishes_on_retry(self):
        installed = self.archive_layout_installation()
        engine = UpgradeEngine(self, installed)
        args = SimpleNamespace(project=self.primary, rollback=False)
        private = installed.control / "control.json"
        pending = installed.spool / "logs-pending.jsonl"
        registration = self.project.registration_path("task", "execution")
        registered = registration.read_bytes()

        def refuse_retention(path, destination):
            self.assertEqual(path, installed.control)
            self.assertFalse((installed.control / "control-mutation").exists())
            self.assertTrue((installed.root / "receiver/control-mutation").is_dir())
            raise PermissionError("retention fixture")

        with patch("compose_service.docker", engine.docker), patch("upgrade.status", engine.status):
            with patch("upgrade.rename_without_overwrite", refuse_retention):
                with self.assertRaisesRegex(CaptureError, "Previous layout retention is incomplete.*retention fixture"):
                    upgrade(args, self.primary)
            current = Project(self.primary, self.primary)
            current_revision = saved_settings(current)["config_id"]
            self.assertNotEqual(current_revision, installed.config_id)
            self.assertEqual(private.read_bytes(), b"historical credential\n")
            self.assertEqual(current.spool.joinpath(pending.name).read_bytes(), b"pending data\n")
            backup = installed.root / "previous-layout" / installed.config_id / "receiver"
            backup.mkdir()
            occupied = backup / "preserved.txt"
            occupied.write_bytes(b"pre-existing retention\n")
            with self.assertRaisesRegex(CaptureError, "Previous layout retention is incomplete.*destination exists"):
                upgrade(SimpleNamespace(project=self.primary, rollback=True), self.primary)
            self.assertEqual(occupied.read_bytes(), b"pre-existing retention\n")
            self.assertEqual(private.read_bytes(), b"historical credential\n")
            occupied.unlink()
            backup.rmdir()
            report = upgrade(args, self.primary)
        self.assertEqual(report["status"], "already_current")
        self.assertEqual(report["previous_config_id"], installed.config_id)
        self.assertEqual(report["previous_layout"], backup.relative_to(self.primary).as_posix())
        self.assertFalse(installed.control.exists())
        self.assertEqual(backup.joinpath(private.name).read_bytes(), b"historical credential\n")
        self.assertEqual(backup.joinpath("collector-output", pending.name).read_bytes(), b"pending data\n")
        self.assertEqual(current.spool.joinpath(pending.name).read_bytes(), b"pending data\n")
        self.assertEqual(registration.read_bytes(), registered)
        self.assertEqual(saved_settings(current), {**installed.settings, "config_id": current_revision})
        self.assertEqual([action for action, _ in engine.actions], ["config", "stop", "up"])

    def test_rollback_after_retention_rename_completes_without_moving_the_backup(self):
        installed = self.archive_layout_installation()
        engine = UpgradeEngine(self, installed)
        args = SimpleNamespace(project=self.primary, rollback=False)
        historical = installed.control / "historical.txt"

        def stop_before_clear(path, settings):
            if PREVIOUS_LAYOUT_CONFIG not in settings:
                raise KeyboardInterrupt
            write_json(path, settings)

        with patch("compose_service.docker", engine.docker), patch("upgrade.status", engine.status):
            with patch("upgrade.write_json", stop_before_clear):
                with self.assertRaises(KeyboardInterrupt):
                    upgrade(args, self.primary)
            self.assertFalse(installed.control.exists())
            backup = installed.root / "previous-layout" / installed.config_id / "receiver"
            self.assertEqual(backup.joinpath(historical.name).read_bytes(), b"preserved data\n")
            settings = saved_settings(self.project)
            self.assertEqual(settings[PREVIOUS_LAYOUT_CONFIG], installed.config_id)
            self.assertNotEqual(settings["config_id"], installed.config_id)
            args.rollback = True
            with patch("upgrade.rename_without_overwrite") as move:
                report = upgrade(args, self.primary)
            move.assert_not_called()
        self.assertEqual(report["status"], "already_current")
        self.assertEqual(report["previous_layout"], backup.relative_to(self.primary).as_posix())
        self.assertEqual(backup.joinpath(historical.name).read_bytes(), b"preserved data\n")
        self.assertEqual(saved_settings(self.project), {**installed.settings, "config_id": settings["config_id"]})
        self.assertEqual([action for action, _ in engine.actions], ["config", "stop", "up"])

    def test_existing_previous_layout_blocks_migration_before_services_are_stopped(self):
        installed = self.archive_layout_installation()
        backup = installed.root / "previous-layout" / installed.config_id / "receiver"
        marker = backup / "preserved.txt"
        engine = UpgradeEngine(self, installed)
        args = SimpleNamespace(project=self.primary, rollback=False)
        with patch("compose_service.docker", engine.docker), patch("upgrade.status", engine.status):
            with self.assertRaisesRegex(CaptureError, "previous-layout destination exists"):
                upgrade(args, self.primary)
        self.assertEqual(engine.actions, [])
        self.assertEqual(marker.read_bytes(), b"previous attempt\n")
        self.assertTrue(all(engine.running.values()))

    def test_layout_migration_collision_preserves_both_spools_and_restores_old_services(self):
        installed = self.archive_layout_installation()
        original = installed.spool / "pending.jsonl"
        destination = installed.root / "collector/spool/pending.jsonl"
        engine = UpgradeEngine(self, installed)
        args = SimpleNamespace(project=self.primary, rollback=False)
        with patch("compose_service.docker", engine.docker), patch("upgrade.status", engine.status):
            with self.assertRaisesRegex(CaptureError, "Conflicting runtime.*installed revision was restored"):
                upgrade(args, self.primary)
        self.assertEqual(original.read_bytes(), b"original output\n")
        self.assertEqual(destination.read_bytes(), b"other output\n")
        self.assertEqual(set(engine.revisions.values()), {installed.config_id})
        self.assertTrue(all(engine.running.values()))
        self.assertEqual(saved_settings(self.project)["config_id"], installed.config_id)

    def test_upgrade_preserves_the_host_settings_and_reuses_the_matching_revision(self):
        installed, source, args = self.revised_installation()
        self.assertNotEqual(installed.settings["collector_image"], COLLECTOR_IMAGE)
        registration = self.project.registration_path("task", "execution")
        write_json(registration, {**read_json(registration), "end_utc": None})
        spool = self.project.spool / "fixture.jsonl"
        old_files = [*installed.code.iterdir(), spool, registration,
                     installed.authority / "compose-authority.json"]
        old_bytes = {path: path.read_bytes() for path in old_files}
        engine = UpgradeEngine(self, installed)
        with patch("compose_service.SOURCE", source), patch("compose_service.docker", engine.docker), \
                patch("upgrade.status", engine.status):
            with self.assertRaisesRegex(CaptureError, "different capture service revision"):
                self.provision()
            report = upgrade(args, self.primary)
            self.assertEqual(report["status"], "upgraded")
            self.assertEqual(report["previous_config_id"], installed.config_id)
            self.assertNotEqual(report["config_id"], installed.config_id)
            self.assertEqual(saved_settings(self.project), {**installed.settings, "config_id": report["config_id"]})
            self.assertEqual(self.provision().config_id, report["config_id"])
            self.assertEqual(upgrade(args, self.primary)["status"], "already_current")
        self.assertEqual(engine.actions, [("config", report["config_id"]), ("up", report["config_id"])])
        self.assertEqual({path: path.read_bytes() for path in old_files}, old_bytes)
        self.assertIsNone(read_json(registration)["end_utc"])

        installed = self.load_installation()
        engine = UpgradeEngine(self, installed, selected_collector_image=COLLECTOR_IMAGE)

        def ready(port, *, timeout):
            self.assertEqual(saved_settings(self.project), installed.settings)
            return engine.status(port, timeout=timeout)

        with patch("compose_service.SOURCE", source), patch("compose_service.docker", engine.docker):
            with patch("upgrade.status", ready):
                report = upgrade(SimpleNamespace(**vars(args), update_collector=True), self.primary)
            self.assertEqual(report["status"], "upgraded")
            self.assertEqual(report["previous_config_id"], installed.config_id)
            self.assertNotEqual(report["config_id"], installed.config_id)
            self.assertEqual(saved_settings(self.project), {
                **installed.settings, "config_id": report["config_id"], "collector_image": COLLECTOR_IMAGE,
            })
            self.assertEqual(self.provision().config_id, report["config_id"])
            with patch("upgrade.status", engine.status):
                self.assertEqual(upgrade(args, self.primary)["status"], "already_current")
        self.assertEqual(engine.actions, [("config", report["config_id"]), ("up", report["config_id"])])
        self.assertEqual(set(engine.revisions.values()), {report["config_id"]})
        self.assertEqual({path: path.read_bytes() for path in old_files}, old_bytes)

    def test_partial_upgrade_recovers_both_installed_services_with_the_saved_settings(self):
        installed, source, args = self.revised_installation()
        args.update_collector = True
        self.assertNotEqual(installed.settings["collector_image"], COLLECTOR_IMAGE)
        engine = UpgradeEngine(self, installed, fail_after_receiver=True, selected_collector_image=COLLECTOR_IMAGE)
        settings = installed.root / "compose-settings.json"
        original = settings.read_bytes()
        with patch("compose_service.SOURCE", source), patch("compose_service.docker", engine.docker), \
                patch("upgrade.status", engine.status):
            with self.assertRaisesRegex(CaptureError, "cutover fixture.*installed revision was restored"):
                upgrade(args, self.primary)
        self.assertEqual([action for action, _ in engine.actions], ["config", "up", "config", "up"])
        self.assertEqual(engine.actions[-2:], [("config", installed.config_id), ("up", installed.config_id)])
        self.assertEqual(set(engine.revisions.values()), {installed.config_id})
        self.assertTrue(all(engine.running.values()))
        self.assertEqual(settings.read_bytes(), original)

        def interrupt(*args, **kwargs):
            result = engine.docker(*args, **kwargs)
            if result.returncode:
                raise SystemExit(83)
            return result

        engine.fail_after_receiver = True
        with patch("compose_service.SOURCE", source), patch("compose_service.docker", interrupt):
            with patch("upgrade.status", engine.status), self.assertRaisesRegex(SystemExit, "83"):
                upgrade(args, self.primary)
        self.assertEqual(engine.revisions["collector"], installed.config_id)
        self.assertNotEqual(engine.revisions["receiver"], installed.config_id)
        self.assertEqual(settings.read_bytes(), original)

        args.rollback = True
        with patch("compose_service.SOURCE", source), patch("compose_service.docker", engine.docker), \
                patch("upgrade.status", engine.status):
            self.assertEqual(upgrade(args, self.primary)["status"], "restored")
        self.assertEqual(engine.actions[-2:], [("config", installed.config_id), ("up", installed.config_id)])
        self.assertEqual(set(engine.revisions.values()), {installed.config_id})
        self.assertTrue(all(engine.running.values()))
        self.assertEqual(settings.read_bytes(), original)

    def test_upgrade_rejects_open_capture_and_a_changed_installed_snapshot(self):
        installed, source, args = self.revised_installation()
        registration = self.project.registration_path("task", "execution")
        original = registration.read_bytes()
        selected_manifest = (source / "compose.yaml").read_bytes().replace(b"\r\n", b"\n")
        selected_spool = installed.root / "collector/other-spool"

        def paths(root, archive, manifest):
            if manifest == selected_manifest:
                return installed.control, selected_spool
            return capture_data_paths(root, archive, manifest)

        with patch("compose_service.SOURCE", source), patch("compose_service.docker") as docker:
            with patch("compose_service.capture_data_paths", paths):
                with self.assertRaisesRegex(CaptureError, "Close all capture registrations"):
                    upgrade(args, self.primary)
                self.assertEqual(registration.read_bytes(), original)
                write_json(registration, {**read_json(registration), "end_utc": START})
                with self.assertRaisesRegex(CaptureError, "Unexpected capture runtime layout"):
                    upgrade(args, self.primary)
            self.assertFalse(selected_spool.exists())
            self.assertEqual(saved_settings(self.project), installed.settings)
            (installed.code / "receiver.py").write_bytes(b"changed installed snapshot")
            with self.assertRaisesRegex(CaptureError, "saved service snapshot differs"):
                upgrade(args, self.primary)
        docker.assert_not_called()



class LoopbackReceiver(Receiver):
    def server_bind(self):
        self.server_address = ("127.0.0.1", 0)
        super().server_bind()


class RegistrationControlTests(ServiceFixture, unittest.TestCase):
    def receiver(self):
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
        for group in payload.get("resourceLogs", []):
            ticket = next(item["value"]["stringValue"] for item in group["resource"]["attributes"]
                          if item["key"] == "capture.output")
            spool = self.project.spool / f"logs-{ticket}.jsonl"
            spool.write_bytes(json.dumps({"resourceLogs": [group]}).encode() + b"\n")
        return {}

    def rollout(self, thread, *, cwd=None, source=None, events=()):
        path = self.args.codex_home / "sessions" / f"rollout-fixture-{thread}.jsonl"
        records = [{"type": "session_meta", "timestamp": "2026-11-18T10:00:00.000005Z", "payload": {
            "id": thread, "cwd": str(cwd or self.primary), "timestamp": "2026-11-18T10:00:00.000005Z",
            "source": source,
        }}, *events]
        path.write_bytes(b"".join(json.dumps(record).encode() + b"\n" for record in records))

    def cli(self, action, execution="a", thread=ROOT_THREAD, **kwargs):
        args = SimpleNamespace(
            action=action, execution=execution, task="fixture", project=self.primary, port=None, codex_home=None,
            collector_image=None, otel=action == "start", at=None, turn_id=None,
        )
        vars(args).update(kwargs)
        with patch("register.Path.cwd", return_value=self.primary), patch.dict(os.environ):
            if thread is None:
                os.environ.pop("CODEX_THREAD_ID", None)
            else:
                os.environ["CODEX_THREAD_ID"] = thread
            return host_request(args)

    def registration(self, execution="a"):
        return self.project.registration_path("fixture", execution)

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
        code, reply = self.post("/v1/logs", json.dumps(envelope(records)).encode(), {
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

    def test_flat_control_uses_saved_receiver_for_status_registration_and_recovery(self):
        service = self.load_installation()
        _, frozen = frozen_snapshot(FLAT_SNAPSHOT, FLAT_FILES)
        self.assertEqual(tuple(service.contents), FLAT_FILES)
        self.assertEqual({path.name for path in service.code.iterdir()}, set(FLAT_FILES))
        self.assertEqual({name: (service.code / name).read_bytes() for name in FLAT_FILES}, frozen)
        self.assertEqual(service.config_id, revision_digest(service.settings, frozen))
        original_settings = (service.root / "compose-settings.json").read_bytes()
        self.port = self.saved_receiver(service, "receiver")
        running = {name: {"Id": name, "State": {"Running": True}} for name in ("receiver", "collector")}
        with (patch("register.status", lambda _port, timeout: status(self.port, timeout=timeout)),
              patch("register.send_registration", self.host_transport),
              patch.object(ComposeService, "wait_engine"),
              patch.object(ComposeService, "containers", return_value=running) as containers,
              patch.object(ComposeService, "check_logs"),
              patch.object(ComposeService, "legacy_stop") as legacy,
              patch.object(ComposeService, "call") as docker):
            report = self.cli("status", thread=None)
            self.assertTrue(report["ready"])
            self.assertEqual(report["control"], "http")
            self.assertEqual(report["saved_config_id"], service.config_id)
            self.assertNotEqual(report["published_config_id"], service.config_id)
            docker.assert_not_called()
            with self.assertRaisesRegex(CaptureError, "different capture service revision"):
                self.cli("provision", thread=None)
            docker.assert_not_called()

            containers.side_effect = [{"receiver": running["receiver"]}, running]
            started = self.cli("start", at=START)
            docker.assert_called_once_with(
                "Compose recovery", "compose", "--project-name", service.name, "--file",
                str(service.code / "compose.yaml"), "up", "--detach", "--no-recreate", "receiver", "collector",
            )
            self.assertEqual(started["status"], "registered")
            self.assertEqual(started["receiver"]["config_id"], service.config_id)
            self.assertEqual(started["registration_path"], str(self.registration()))
            containers.side_effect = None

            self.cli("include", thread=CONTINUATION, at="2026-11-18T10:00:00.000005Z")
            before_stop = self.registration().read_bytes()
            with self.assertRaisesRegex(CaptureError, "supports HTTP control"):
                self.cli("stop", legacy_installed=True)
            self.assertEqual(self.registration().read_bytes(), before_stop)
            end = "2026-11-18T10:00:00.000010Z"
            self.cli("stop", at=end)
            legacy.assert_not_called()
        registration = read_json(self.registration())
        self.assertEqual(registration["end_utc"], end)
        self.assertEqual([entry["id"] for entry in registration["threads"]], [ROOT_THREAD, CONTINUATION])
        self.assertEqual((service.root / "compose-settings.json").read_bytes(), original_settings)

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
            self.assertEqual(commands, ["info", "ps", "inspect"])
            with self.assertRaisesRegex(CaptureError, "predates REST control"):
                self.cli("stop", at=at, turn_id=turn)
            self.assertEqual(invocations, [])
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
        with patch("compose_service.SOURCE", self.modified_source()), \
                patch.object(ComposeService, "compose", side_effect=AssertionError("Status changes services")):
            report = self.cli("status", thread=None)
        self.assertTrue(report["ready"])
        self.assertEqual(report["config_id"], self.service.config_id)
        self.assertEqual(report["saved_config_id"], self.service.config_id)
        self.assertNotEqual(report["published_config_id"], report["saved_config_id"])
        self.assertEqual(report["port"], self.service.port)
        self.assertEqual(report["control"], "http")
        self.assertEqual(report["services"], {"receiver": "running", "collector": "running"})
        self.assertEqual(report["open_registrations"], [{
            "task_id": "fixture", "execution_id": "open", "root_thread_id": ROOT_THREAD,
        }])
        self.assertEqual(self.registration("open").read_bytes(), original)
        self.assertEqual(saved_settings(self.project), settings)

    def test_status_reports_stopped_or_missing_services_without_starting_them(self):
        self.receiver()
        for containers, expected in (
            ({"receiver": {"Id": "receiver", "State": {"Running": False}}},
             {"receiver": "stopped", "collector": "missing"}),
            ({}, {"receiver": "missing", "collector": "missing"}),
        ):
            with self.subTest(services=expected), \
                    patch.object(ComposeService, "containers", return_value=containers), \
                    patch.object(ComposeService, "compose", side_effect=AssertionError("Status starts services")), \
                    patch("register.Path.cwd", return_value=self.primary), \
                    patch.object(sys, "argv", ["register.py", "status", "--project", str(self.primary)]), \
                    redirect_stdout(io.StringIO()) as output:
                self.assertEqual(main(), 1)
            report = json.loads(output.getvalue())
            self.assertFalse(report["ready"])
            self.assertEqual(report["services"], expected)
            self.assertEqual(report["saved_config_id"], self.service.config_id)
            self.assertEqual(report["open_registrations"][0]["execution_id"], "a")

    def test_status_rejects_a_receiver_from_another_installation(self):
        self.receiver()
        with patch("register.status", return_value={"ready": True, "project_id": "foreign"}):
            with self.assertRaisesRegex(CaptureError, "different service"):
                self.cli("status", thread=None)

    def test_status_reports_unavailable_collector_even_when_both_containers_run(self):
        self.receiver()
        with patch("receiver.receiver.query", side_effect=OSError("Collector unavailable")):
            report = self.cli("status", thread=None)
        self.assertFalse(report["ready"])
        self.assertEqual(report["services"], {"receiver": "running", "collector": "running"})
        self.assertEqual(report["saved_config_id"], self.service.config_id)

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

    def test_start_restores_missing_or_stopped_collector_from_the_saved_installation(self):
        self.receiver()
        running = {name: {"Id": name, "State": {"Running": True}}
                   for name in ("receiver", "collector")}
        with patch("compose_service.SOURCE", self.modified_source()):
            for execution, thread, collector in (
                ("missing", ROOT_THREAD, None),
                ("stopped", OTHER_THREAD, {"Id": "collector", "State": {"Running": False}}),
            ):
                initial = {"receiver": running["receiver"]}
                if collector is not None:
                    initial["collector"] = collector
                with self.subTest(collector=execution), \
                        patch.object(ComposeService, "containers", side_effect=[initial, running]), \
                        patch.object(ComposeService, "compose") as compose:
                    receipt = self.cli("start", execution=execution, thread=thread, at=START)
                compose.assert_called_once_with(
                    "Compose recovery", "up", "--detach", "--no-recreate", "receiver", "collector",
                )
                self.assertTrue(receipt["receiver"]["ready"])
                self.assertEqual(receipt["receiver"]["config_id"], self.service.config_id)
                self.assertEqual(read_json(self.registration(execution))["root_thread_id"], thread)

    def test_provision_reuses_installed_services_without_creating_registration(self):
        self.receiver()
        settings = saved_settings(self.project)
        with patch.object(ComposeService, "compose", side_effect=AssertionError("Services already running")):
            report = self.cli("provision", thread=None)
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

    def test_admission_watermark_and_closed_range_keep_archive_routes_independent(self):
        self.receiver()
        self.cli("start", at=START)
        self.cli("start", execution="b", thread=OTHER_THREAD, at=START)
        self.cli("include", thread=CONTINUATION, at=START)
        self.otlp([log_record(thread, AT + 9000, label) for thread, label in [
            (ROOT_THREAD, "root"), (CHILD_THREAD, "child"), (CONTINUATION, "continuation"),
            (OTHER_THREAD, "other"), (UNRELATED, "unrelated"),
        ]])
        with self.assertRaisesRegex(CaptureError, "Telemetry accepted after"):
            self.cli("stop", at="2026-11-18T10:00:00.000008Z")
        self.assertIsNone(read_json(self.registration())["end_utc"])
        self.cli("stop", at="2026-11-18T10:00:00.000010Z")
        self.otlp([log_record(ROOT_THREAD, AT + 7000, "delayed"),
                   log_record(ROOT_THREAD, AT + 11000, "after"),
                   log_record(OTHER_THREAD, AT + 11000, "still-open")])
        self.assertEqual(self.archive_labels("a"), {"root", "child", "continuation", "delayed"})
        self.assertEqual(self.archive_labels("b"), {"other", "still-open"})
        self.assertIsNone(read_json(self.registration("b"))["end_utc"])

    def test_direct_control_cannot_start_after_upgrade_closed_check(self):
        self.receiver()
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


class UpgradeEngine:
    def __init__(self, test, installed, *, fail_after_receiver=False, selected_collector_image=None):
        self.test = test
        self.installed = installed
        self.revisions = dict.fromkeys(("receiver", "collector"), installed.config_id)
        self.running = dict.fromkeys(("receiver", "collector"), True)
        self.actions = []
        self.fail_after_receiver = fail_after_receiver
        self.selected_collector_image = selected_collector_image or installed.settings["collector_image"]

    def docker(self, _deadline, stage, args, *, env=None, **_options):
        result = SimpleNamespace(returncode=0, stdout="", stderr="")
        installed = self.installed
        if args[0] == "info":
            result.stdout = "linux"
        elif args[0] == "ps":
            self.test.assertIn(f"label={LABEL}.project=amiga", args)
            result.stdout = "receiver collector book-review"
        elif args[0] == "inspect":
            self.test.assertEqual(set(args[1:]), {"receiver", "collector", "book-review"})
            result.stdout = json.dumps([
                {"Id": name, "Config": {"Labels": {f"{LABEL}.service": name,
                                                   PROJECT_LABEL: installed.project.identity,
                                                   CONFIG_LABEL: config}},
                 "State": {"Running": self.running[name]},
                 "HostConfig": {"RestartPolicy": {"Name": "unless-stopped"}}}
                for name, config in self.revisions.items()
            ] + [{"Config": {"Labels": {f"{LABEL}.service": "book-review"}}}])
        elif args[0] == "compose":
            revision = env["CAPTURE_CONFIG_ID"]
            self.test.assertEqual(args[1:5], ("--project-name", "amiga", "--file",
                                             str(installed.code.parent / revision / "compose.yaml")))
            self.test.assertEqual(env["COMPOSE_REMOVE_ORPHANS"], "false")
            runtime_keys = {"CAPTURE_RECEIVER_STATE", "CAPTURE_COLLECTOR_OUTPUT"}
            dynamic_keys = {"CAPTURE_CODE", "CAPTURE_CONFIG_ID", "CAPTURE_COLLECTOR_IMAGE", *runtime_keys}
            self.test.assertEqual({key: value for key, value in env.items()
                                   if key.startswith("CAPTURE_") and key not in dynamic_keys},
                                  {key: value for key, value in installed.env.items()
                                   if key.startswith("CAPTURE_") and key not in dynamic_keys})
            selected_image = (installed.settings["collector_image"] if revision == installed.config_id
                              else self.selected_collector_image)
            self.test.assertEqual(env["CAPTURE_COLLECTOR_IMAGE"], selected_image)
            manifest = Path(args[4]).read_bytes()
            if b"${CAPTURE_RECEIVER_STATE:?}" in manifest:
                receiver_state = installed.root / "receiver"
                spool = installed.root / "collector/spool"
            else:
                receiver_state = installed.project.archive / "_receiver"
                spool = receiver_state / "collector-output"
            self.test.assertEqual(env["CAPTURE_RECEIVER_STATE"], str(receiver_state))
            self.test.assertEqual(env["CAPTURE_COLLECTOR_OUTPUT"], str(spool))
            self.test.assertEqual(saved_settings(installed.project), installed.settings)
            self.actions.append((args[5], revision))
            if args[5] == "config":
                self.test.assertEqual(args[6:], ("--quiet",))
                self.test.assertTrue(Path(args[4]).is_file())
            elif args[5] == "stop":
                self.test.assertEqual(args[6:], ("receiver", "collector"))
                self.running.update(receiver=False, collector=False)
            else:
                self.test.assertEqual(args[5:], ("up", "--detach", "--no-deps", "--force-recreate",
                                                "receiver", "collector"))
                if receiver_state != installed.control:
                    self.test.assertTrue((installed.control / "control-mutation").is_dir())
                    self.test.assertTrue((receiver_state / "control-mutation").is_dir())
                self.revisions["receiver"] = revision
                self.running["receiver"] = True
                if self.fail_after_receiver:
                    self.fail_after_receiver = False
                    return SimpleNamespace(returncode=1, stdout="", stderr="cutover fixture")
                self.revisions["collector"] = revision
                self.running["collector"] = True
        else:
            self.test.assertEqual(args[0], "logs", stage)
        return result

    def status(self, port, *, timeout):
        installed = self.installed
        self.test.assertEqual(port, installed.port)
        self.test.assertGreater(timeout, 0)
        self.test.assertEqual(set(self.revisions.values()), {self.revisions["receiver"]})
        return dict(ready=True, project_id=installed.project.identity, compose_project="amiga",
                    config_id=self.revisions["receiver"], rollout_source=path_identity(installed.codex_home),
                    upstream="http://collector:4318")


class ComposeContractTests(unittest.TestCase):
    def test_frozen_flat_snapshot_ids_use_the_original_settings_and_file_order(self):
        for archive, names, expected in (
            (FLAT_SNAPSHOT, FLAT_FILES, "f9cb75f4f5d75de550507ae2aa7e0a324ee46968324be0d1d21b2d586bbdee0d"),
            (PRE_REST_SNAPSHOT, PRE_REST_FILES, "9d4a1af1bebbfc856d0656231ee1a93801ce4ceca6f8d8136dcd83a316a64383"),
        ):
            with self.subTest(archive=archive.name):
                settings, contents = frozen_snapshot(archive, names)
                self.assertEqual(settings["config_id"], expected)
                self.assertEqual(service_config_id(settings, contents), expected)

    def test_only_an_unambiguous_client_credential_can_supply_startup_evidence(self):
        receiver = object.__new__(Receiver)
        receiver.client_token = b"fixture-client"
        headers = Message()
        self.assertTrue(receiver.diagnostic(headers))
        headers.add_header("x-amiga-codex-capture", "fixture-client")
        self.assertFalse(receiver.diagnostic(headers))
        headers.add_header("X-Capture-Diagnostic", "1")
        self.assertTrue(receiver.diagnostic(headers))
        del headers["X-Capture-Diagnostic"]
        headers.add_header("x-amiga-codex-capture", "fixture-client")
        self.assertTrue(receiver.diagnostic(headers))

    def test_windows_common_directory_is_preserved_and_only_proven_worktrees_match(self):
        common = r"D:\Fixture\Primary\.git"
        checkouts = HostCheckouts(common, True, frozenset({r"d:\fixture\primary", r"d:\fixture\worktree"}))
        self.assertEqual(checkouts("d:/Fixture/Worktree"), common)
        self.assertEqual(checkouts("D:/FIXTURE/PRIMARY"), common)
        self.assertIsNone(checkouts(r"D:\AnotherClone\worktree"))
        self.assertIsNone(checkouts(r"D:\Fixture\Other\..\worktree"))
        self.assertIsNone(checkouts(r"D:\Fixture\worktree\unverified-repository"))

    def compose_service(self, name="amiga"):
        service = object.__new__(ComposeService)
        service.name, service.config_id = name, "selected-config"
        service.code = Path("saved/capture")
        service.project = SimpleNamespace(identity="selected-primary")
        return service

    def container(self, name, **labels):
        return {
            "Config": {"Labels": {f"{LABEL}.service": name, **labels}},
            "HostConfig": {"RestartPolicy": {"Name": "unless-stopped"}},
            "State": {"Running": True},
        }

    def test_shared_project_selects_only_capture_containers(self):
        service = self.compose_service()
        capture_labels = {PROJECT_LABEL: "selected-primary", CONFIG_LABEL: "selected-config"}
        receiver = self.container("receiver", **capture_labels)
        collector = self.container("collector", **capture_labels)
        peers = [self.container(name) for name in ("book-review", "qdrant", "rag-qdrant")]
        with patch.object(service, "call", side_effect=[
            "book receiver qdrant collector rag",
            json.dumps([peers[0], receiver, peers[1], collector, peers[2]]),
        ]):
            self.assertEqual(service.containers(), {"receiver": receiver, "collector": collector})

    def test_capture_collision_in_the_shared_project_is_rejected(self):
        service = self.compose_service()
        items = [
            self.container("receiver"),
            self.container("receiver", **{PROJECT_LABEL: "foreign-primary", CONFIG_LABEL: "selected-config"}),
            self.container("collector", **{PROJECT_LABEL: "selected-primary", CONFIG_LABEL: "foreign-config"}),
            self.container("unexpected", **{PROJECT_LABEL: "selected-primary"}),
            self.container("book-review", **{CONFIG_LABEL: "selected-config"}),
        ]
        for item in items:
            with self.subTest(labels=item["Config"]["Labels"]):
                with patch.object(service, "call", side_effect=["fixture-id", json.dumps([item])]):
                    with self.assertRaisesRegex(CaptureError, "different capture ownership"):
                        service.containers()

    def test_recovery_starts_only_the_capture_services(self):
        service = self.compose_service()
        receiver, collector = self.container("receiver"), self.container("collector")
        before = {"receiver": receiver}
        after = {**before, "collector": collector}
        with patch.object(service, "wait_engine"), patch.object(service, "persist"), \
                patch.object(service, "check_logs"), patch.object(service, "call") as docker_call, \
                patch.object(service, "containers", side_effect=[before, after]), \
                patch.object(service, "healthy", return_value={"ready": True}) as healthy:
            self.assertEqual(service.ensure(Path.cwd(), None), {"ready": True})
        healthy.assert_called_once_with(after, None)
        docker_call.assert_called_once_with(
            "Compose recovery", "compose", "--project-name", "amiga", "--file",
            str(service.code / "compose.yaml"), "up", "--detach", "--no-recreate",
            "receiver", "collector",
        )

    def test_unavailable_engine_consumes_the_original_deadline(self):
        service = object.__new__(ComposeService)
        service.deadline = Deadline(AT + 1_000)
        stages = []

        def probe(deadline, stage, args, **options):
            stages.append((deadline.expires_ns, stage))
            return SimpleNamespace(returncode=1, stdout="", stderr="Engine offline")

        with patch("compose_service.docker", side_effect=probe), \
                patch("time.time_ns", side_effect=[AT, AT + 500, AT + 1_000]), \
                patch("time.sleep"):
            with self.assertRaisesRegex(CaptureError, "Docker engine unavailable:.*deadline expired"):
                service.wait_engine()
        self.assertTrue(stages)
        self.assertTrue(all(observed == (AT + 1_000, "Docker engine") for observed in stages))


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
        lineage = SimpleNamespace(parent=lambda thread, _: (ROOT_THREAD, AT + 5) if thread == CHILD_THREAD else None,
                                  save=lambda _proofs: None)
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
