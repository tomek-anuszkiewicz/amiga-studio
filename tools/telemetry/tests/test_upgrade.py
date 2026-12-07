"""Check capture service upgrades and recovery from interrupted changes."""

from pathlib import Path
import subprocess
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from capture_fixtures import CAPTURE, FLAT_FILES
from capture_scenarios import AT, START, ServiceFixture, UpgradeEngine

sys.path.insert(0, str(CAPTURE))
from common.deadline import Deadline
from common.registration import CaptureError, read_json, write_json
from compose_service import COLLECTOR_IMAGE, ComposeService, saved_settings
from registry import Project
from snapshots import PREVIOUS_LAYOUT_CONFIG, capture_data_paths
from upgrade import upgrade


class UpgradeTests(ServiceFixture, unittest.TestCase):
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

if __name__ == "__main__":
    unittest.main()
