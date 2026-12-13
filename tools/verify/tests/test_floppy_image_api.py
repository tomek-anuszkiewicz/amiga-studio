"""Verify that compiler probes detect public exposure of an internal machine type."""

from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "check"))
from check_floppy_image_api import Consumer, ProbeFailure, production_selection


BASE = """
use machine_loop::MountedDisk;
pub struct NeutralTrack;
pub struct DetachedDisk { pub track: NeutralTrack }
pub fn returned() -> NeutralTrack { NeutralTrack }
pub fn nested() -> DetachedDisk { DetachedDisk { track: NeutralTrack } }
pub fn valid() -> bool { let _ = MountedDisk; true }
"""
POSITIVE = "fn neutral() { assert!(facade::valid()); let _ = facade::returned(); let _ = facade::nested().track; }\n"


class ApiProbeContracts(unittest.TestCase):
    def test_denials_detect_named_and_inferred_mounted_disk_access(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        candidate = root / "candidate"
        facade = candidate / "facade"
        emulator = candidate / "machine_loop"
        for package in (facade, emulator):
            (package / "src").mkdir(parents=True)
            (package / "Cargo.toml").write_text(
                f'[package]\nname = "{package.name}"\nversion = "0.1.0"\nedition = "2021"\n', encoding="utf-8")
        manifest = facade / "Cargo.toml"
        manifest.write_text(manifest.read_text(encoding="utf-8") +
                            '[dependencies]\nmachine_loop = { path = "../machine_loop" }\n', encoding="utf-8")
        (emulator / "src/lib.rs").write_text(
            "pub struct MountedDisk; impl MountedDisk { pub fn into_tracks(self) {} }\n", encoding="utf-8")
        (candidate / "Cargo.toml").write_text('[workspace]\nresolver = "2"\nmembers = ["facade", "machine_loop"]\n',
                                              encoding="utf-8")
        source = facade / "src/lib.rs"
        source.write_text(BASE, encoding="utf-8")
        selection = production_selection({}, wasm=False)
        result = selection.run(candidate, ["generate-lockfile", "--offline"], "fixture lockfile")
        self.assertEqual(result.returncode, 0)
        consumer = Consumer(selection, root / "consumer", "facade", facade, root / "target")
        consumer.prepare(candidate)
        for label, probe, code, leaky in (
            ("named export", "use [[facade::machine_loop]];", "E0432",
             BASE + "pub use machine_loop;\n"),
            ("inferred return", "fn probe() { facade::returned().[[into_tracks]](); }", "E0599",
             BASE.replace("-> NeutralTrack { NeutralTrack }", "-> MountedDisk { MountedDisk }")),
            ("nested field", "fn probe() { facade::nested().track.[[into_tracks]](); }", "E0599",
             BASE.replace("pub track: NeutralTrack", "pub track: MountedDisk")
                 .replace("track: NeutralTrack } }", "track: MountedDisk } }")),
        ):
            with self.subTest(case=label):
                source.write_text(BASE, encoding="utf-8")
                consumer.check(label, POSITIVE)
                consumer.check(label, POSITIVE + probe, code)
                # This known leak must compile the identical expression.
                source.write_text(leaky, encoding="utf-8")
                consumer.check(label, POSITIVE)
                with self.assertRaisesRegex(ProbeFailure, "Forbidden expression compiled"):
                    consumer.check(label, POSITIVE + probe, code)
        source.write_text(BASE, encoding="utf-8")
        consumer.check("positive", POSITIVE)
        with self.assertRaisesRegex(ProbeFailure, "did not identify the marked expression"):
            consumer.check("unrelated failure", POSITIVE +
                           "fn wrong() { facade::returned().missing(); }\n"
                           "fn marked() { let _ = [[42]]; }", "E0599")
        with self.assertRaisesRegex(ProbeFailure, "Rust error codes E0599, E0599"):
            consumer.check("extra failure", POSITIVE +
                           "fn wrong() { facade::returned().missing(); }\n"
                           "fn marked() { facade::returned().[[into_tracks]](); }", "E0599")


if __name__ == "__main__":
    unittest.main()
