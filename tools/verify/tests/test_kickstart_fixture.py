"""Fixed firmware must pass the manifest checks before it reaches a guest."""

from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock

from kickstart_fixtures import ALTERED_ROM, EXPECTED_DIGEST, MATCHING_ROM, ROM_PATH, write_manifest


REPOSITORY = Path(__file__).resolve().parents[3]
CHECKER = "tools/verify/kickstart_fixture.py"
APP_MEDIA = "tests/apps/media.py"
BOOT_DISK = "tests/apps/x-copy-1.2-19881001.adf"
WORKBENCH_DISK = "tests/apps/workbench-1.3.adf"
ADF_BYTES = 901120


class KickstartFixtureTests(unittest.TestCase):
    def setUp(self):
        temporary = self.enterContext(tempfile.TemporaryDirectory())
        self.checkout = Path(temporary) / "checkout"
        self.rom = self.checkout / ROM_PATH
        write_manifest(self.checkout)
        self.rom.write_bytes(MATCHING_ROM)
        for name in (CHECKER, APP_MEDIA, "tests/apps/app_disk_fixture.py"):
            path = self.checkout / name
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(REPOSITORY / name, path)

    def prepare(self, args, launch, *, isolated=False):
        options = ["-E", "-S", "-X", "utf8"] if isolated else []
        result = subprocess.run([sys.executable, *options, *args], cwd=self.checkout,
                                capture_output=True, encoding="utf-8", timeout=30)
        if result.returncode == 0:
            launch()
        return result

    def install_disks(self, images):
        manifest = {}
        for name, data in images.items():
            path = self.checkout / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            manifest[name] = {"bytes": len(data), "sha256": sha256(data).hexdigest()}
        (self.checkout / "tests/apps/manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
        return manifest

    def test_desktop_preserves_verified_rom_and_disk_inputs(self):
        boot = bytes(ADF_BYTES)
        manifest = self.install_disks({BOOT_DISK: boot})
        output = self.checkout / "desktop"
        launch = Mock(side_effect=lambda: self.assertEqual((output / "kickstart.rom").read_bytes(), MATCHING_ROM))
        result = self.prepare([APP_MEDIA, "prepare", "xcopy-ndos", str(output)], launch, isolated=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        launch.assert_called_once()
        self.assertIn(EXPECTED_DIGEST, result.stdout)
        self.assertEqual((output / "boot.adf").read_bytes(), boot)
        self.assertIn(f"Fixed input {BOOT_DISK}: {ADF_BYTES} bytes, SHA-256 {manifest[BOOT_DISK]['sha256']}",
                      result.stdout)
        self.assertIn("X-Copy target differs from source in 1760/1760 sectors", result.stdout)

        source = (output / "source.adf").read_bytes()
        target = (output / "target.adf").read_bytes()
        self.assertEqual((len(source), len(target)), (ADF_BYTES, ADF_BYTES))
        self.assertEqual((output / "source-before.adf").read_bytes(), source)
        self.assertEqual((output / "target-before.adf").read_bytes(), target)
        self.assertFalse(source.startswith(b"DOS"))
        self.assertEqual(sha256(source).hexdigest(), "904eb440f1834448dfc6feb06672f8d30f95e4d8cb46ddfd3fd8d8d0ed1f3cca")
        sectors = {source[offset:offset + 512] for offset in range(0, ADF_BYTES, 512)}
        self.assertEqual(len(sectors), 1760)
        self.assertNotIn(bytes(512), sectors)
        for offset in range(0, ADF_BYTES, 512):
            self.assertNotEqual(source[offset:offset + 512], target[offset:offset + 512], offset // 512)

        library = output / "library"
        managed = library / "xcopy-ndos" / "disks"
        managed.mkdir(parents=True)
        (library / "kickstarts").mkdir()
        shutil.copyfile(output / "kickstart.rom", library / "kickstarts/kickstart.rom")
        shutil.copyfile(output / "boot.adf", managed / "boot.adf")
        shutil.copyfile(output / "source.adf", managed / "source.adf")
        (managed / "target.adf").write_bytes(source)
        verify = [APP_MEDIA, "verify", "xcopy-ndos", str(output)]
        result = self.prepare(verify, Mock(), isolated=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"Matched target-before.adf and target.adf: {ADF_BYTES} bytes", result.stdout)
        for name in ("source.adf", "target.adf"):
            self.assertIn(f"Matched source-before.adf and library/xcopy-ndos/disks/{name}: "
                          f"{ADF_BYTES} bytes", result.stdout)

        for disk, original, offset in (
            (output / "target.adf", target, 0),
            (managed / "source.adf", source, 0),
            (managed / "target.adf", source, ADF_BYTES - 1),
        ):
            changed = bytearray(original)
            changed[offset] ^= 0xff
            disk.write_bytes(changed)
        result = self.prepare(verify, Mock(), isolated=True)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("target-before.adf vs target.adf: first difference at byte offset 0", result.stderr)
        self.assertIn("source-before.adf vs library/xcopy-ndos/disks/source.adf: first difference at byte offset 0, "
                      "sector 0, cylinder 0, side 0, track sector 0 (expected 0xc3, got 0x3c)", result.stderr)
        self.assertIn("source-before.adf vs library/xcopy-ndos/disks/target.adf: first difference at byte offset 901119, "
                      f"sector 1759, cylinder 79, side 1, track sector 10 "
                      f"(expected 0x{source[-1]:02x}, got 0x{source[-1] ^ 0xff:02x})", result.stderr)

    def test_desktop_disk_and_dependency_failures_do_not_publish_boot_inputs(self):
        self.install_disks({BOOT_DISK: bytes(ADF_BYTES), WORKBENCH_DISK: bytes(ADF_BYTES)})
        (self.checkout / BOOT_DISK).write_bytes(b"X" + bytes(ADF_BYTES - 1))
        (self.checkout / WORKBENCH_DISK).unlink()
        cases = (
            ("wrong-digest", "xcopy-ndos", f"{BOOT_DISK}: SHA-256 check failed."),
            ("missing-media", "workbench", f"{WORKBENCH_DISK}: presence check failed."),
            ("missing-dependency", "workbench", "Missing amitools==0.9.1"),
        )
        for scenario, case, diagnostic in cases:
            with self.subTest(scenario=scenario):
                if scenario == "missing-dependency":
                    (self.checkout / WORKBENCH_DISK).write_bytes(bytes(ADF_BYTES))
                output = self.checkout / scenario
                launch = Mock()
                result = self.prepare([APP_MEDIA, "prepare", case, str(output)], launch, isolated=True)
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn(diagnostic, result.stderr)
                self.assertIn(diagnostic, (output / "prepare.txt").read_text(encoding="utf-8"))
                launch.assert_not_called()
                self.assertEqual({file.name for file in output.iterdir()}, {"prepare.txt"})

    def test_desktop_rejects_altered_rom_before_any_case_can_boot(self):
        self.rom.write_bytes(ALTERED_ROM)
        for case in ("workbench", "xcopy-ndos"):
            with self.subTest(case=case):
                output = self.checkout / case
                launch = Mock()
                result = self.prepare([APP_MEDIA, "prepare", case, str(output)], launch)
                self.assert_checksum_failure(result)
                launch.assert_not_called()
                self.assertEqual({file.name for file in output.iterdir()}, {"prepare.txt"})

    def test_reference_preparation_supplies_only_the_verified_copy(self):
        output = self.checkout / "reference.rom"
        launch = Mock(side_effect=lambda: self.assertEqual(output.read_bytes(), MATCHING_ROM))
        result = self.prepare([CHECKER, str(output)], launch)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(EXPECTED_DIGEST, result.stdout)
        launch.assert_called_once()

        self.rom.write_bytes(ALTERED_ROM)
        rejected = self.checkout / "rejected.rom"
        launch.reset_mock()
        result = self.prepare([CHECKER, str(rejected)], launch)
        self.assert_checksum_failure(result)
        self.assertFalse(rejected.exists())
        self.assertEqual(output.read_bytes(), MATCHING_ROM)
        launch.assert_not_called()

    def assert_checksum_failure(self, result):
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("SHA-256 checksum failed", result.stderr)
        self.assertIn(ROM_PATH.as_posix(), result.stderr)
        self.assertIn("tests/kickstarts/manifest.json", result.stderr)
