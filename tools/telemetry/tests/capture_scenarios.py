"""Provide capture event data and service setup for tests."""

from functools import cached_property
import json
import os
from pathlib import Path
import subprocess
import sys
import time
from types import SimpleNamespace
from unittest.mock import patch
from uuid import UUID

from capture_fixtures import CAPTURE, case_directory, fixture_python_environment, revision_digest

sys.path.insert(0, str(CAPTURE))
from common.deadline import Deadline
from common.registration import epoch_ns, path_identity, read_json, write_json
from compose_service import CONFIG_LABEL, LABEL, PROJECT_LABEL, ComposeService, saved_settings
from register import host_request
from registry import Project


ROOT_THREAD = str(UUID(int=1))
CONTINUATION = str(UUID(int=2))
OTHER_THREAD = str(UUID(int=3))
CHILD_THREAD = str(UUID(int=4))
UNRELATED = str(UUID(int=5))
START = "2026-11-18T10:00:00Z"
AT = epoch_ns(START)
ROUTE = "fixture/execution"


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


SAVED_RECEIVER_DRIVER = Path(__file__).with_name("fixtures") / "run_saved_receiver.py"


class ServiceFixture:
    def setUp(self):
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


class RegistrationFixture(ServiceFixture):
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
