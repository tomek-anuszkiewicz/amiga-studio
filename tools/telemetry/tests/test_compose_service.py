"""Check capture service configuration, installation and recovery."""

import json
import os
from pathlib import Path
import subprocess
from types import SimpleNamespace
import sys
import unittest
from unittest.mock import patch

from capture_fixtures import CAPTURE
from capture_scenarios import AT, ServiceFixture

sys.path.insert(0, str(CAPTURE))
from common.deadline import Deadline
from common.registration import CaptureError
from compose_service import (
    CONFIG_LABEL, LABEL, PROJECT_LABEL, ComposeService, copy_runtime_file, rename_without_overwrite, saved_settings,
)


NEW_SNAPSHOT = (
    "collector/collector.yaml", "common/__init__.py", "common/archive.py", "common/control.py",
    "common/deadline.py", "common/otlp.py", "common/registration.py", "common/rollouts.py", "compose.yaml",
    "receiver/__init__.py", "receiver/admission.py", "receiver/project.py", "receiver/receiver.py",
    "receiver/registration.py", "receiver/rollouts.py",
)


def fake_git(cwd, *args):
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, check=True)


class ComposeInstallationTests(ServiceFixture, unittest.TestCase):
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


class ComposeContractTests(unittest.TestCase):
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

if __name__ == "__main__":
    unittest.main()
