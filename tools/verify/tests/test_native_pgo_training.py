"""Verify Native Final training against isolated compiler and workload fixtures."""

import contextlib
from hashlib import sha256
import io
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import component_performance
import native_pgo_training
from fps import execution, peak


NATIVE_FPS_IDS = (
    "MX-FPS-01", "MX-FPS-02", "FL-FPS-01", "FL-FPS-02", "FL-FPS-05", "FL-FPS-06", "FL-FPS-09", "FL-FPS-11",
    "FL-FPS-13",
)
COMPONENT_IDS = tuple(row["case_id"] for row in component_performance.inventory())
CASE_IDS = (*NATIVE_FPS_IDS, *COMPONENT_IDS)
TARGET = "x86_64-pc-windows-msvc"
SETTINGS = {"target": TARGET, "linker": "link.exe", "rustflags": ["-C", "link-arg=/STACK:8388608"],
            "compiler": {"release": "fixture release", "commit-hash": "fixture hash", "LLVM version": "fixture LLVM"}}
SOURCE = {"revision": "a" * 40, "worktree_sha256": "b" * 64}
PROFILE = b"fixture merged profile"
BUILDS = (
    ("machine_loop", "example", "mixed_load_fps", "release", (), ("final",), ()),
    ("gui", "bin", "amiga-studio", "release", ("fps-benchmark",), ("final", "fps-benchmark"), ()),
    ("machine_loop", "example", "floppy_fps", "release", (), ("final",), ()),
    ("cpu_tests", "bench", "bench_instructions", "bench", (), (), ("agnus/final",)),
    ("agnus", "bench", "bench_agnus", "bench", (), ("final",), ()),
    ("machine_loop", "bench", "bench_components", "bench", (), ("final",), ()),
    ("denise", "bench", "bench_denise", "bench", (), (), ()),
)


class NativeTrainingTests(unittest.TestCase):
    def run_fixture(self, directory, failure=None):
        root = directory.parent
        directory.mkdir()
        compiler = directory / "llvm-profdata"
        compiler.write_bytes(b"fixture LLVM tool")
        lockfile = root / "Cargo.lock"
        lockfile.write_bytes(b"fixture locked inputs")
        events = []
        self.events = events

        def prepare(component):
            def create(destination, cases, *, calibration, run_directory, training):
                self.assertEqual(destination, directory / ("component" if component else "fps"))
                self.assertTrue(calibration)
                self.assertEqual(run_directory, directory)
                ids = tuple(case if component else case.id for case in cases)
                self.assertEqual(ids, COMPONENT_IDS if component else NATIVE_FPS_IDS)
                artifacts = []
                for package, kind, name, profile, ordinary, _, _ in (BUILDS[3:] if component else BUILDS[:3]):
                    command = ["cargo", "bench" if component else "build", "--locked", "-p", package, f"--{kind}", name]
                    if ordinary:
                        command.extend(("--features", ",".join(ordinary)))
                    artifacts.append(training.build(package, kind, name, profile, ordinary, command)[2])

                def evidence(case):
                    case_id = case if component else case.id
                    if component:
                        _, name = component_performance.CASES[case_id]
                        index = [row[2] for row in BUILDS[3:]].index(name)
                    else:
                        index = 1 if case.group == "game" else 0 if case_id == "MX-FPS-01" else 2
                    return {"artifact": artifacts[index]}

                def run_case(case):
                    case_id = case if component else case.id
                    events.append(case_id)
                    operation = "--measure-peak" if component else "measure"
                    setup = Path(training.environment(case_id, "--prepare-peak")["LLVM_PROFILE_FILE"])
                    setup.with_name("ignored.profraw").write_bytes(b"setup counters")
                    if failure != "counters" or case_id != CASE_IDS[0]:
                        output = Path(training.environment(case_id, operation)["LLVM_PROFILE_FILE"])
                        output.with_name("test.profraw").write_bytes(case_id.encode())
                    return {"case_id": case_id, "inputs": evidence(case), "peak": {"fixture": True},
                            "verdict": "failed" if failure == "workload" else "measured", "functional_checks": "passed"}

                return SimpleNamespace(evidence_inputs=evidence, run_case=run_case)
            return create

        def process(command, *, cwd, env, stdout, stderr, **options):
            diagnostics = ""
            status = 0
            if command[0] == "cargo":
                build = next(row for row in BUILDS if f"--{row[1]}" in command and row[2] in command)
                package, kind, name, profile, ordinary, features, dependencies = build
                self.assertEqual(command[command.index("-p") + 1], package)
                self.assertEqual(command[command.index("--target") + 1], TARGET)
                self.assertIn("--locked", command)
                self.assertIn("-vv", command)
                requested = [command[index + 1] for index, value in enumerate(command) if value == "--features"]
                self.assertEqual(sorted(requested), sorted((*ordinary, *set(features).difference(ordinary), *dependencies)))
                output = directory / "target"
                self.assertEqual(env["CARGO_TARGET_DIR"], str(output))
                self.assertEqual(env["CARGO_BUILD_BUILD_DIR"], str(output))
                self.assertEqual(env[f"CARGO_PROFILE_{profile.upper()}_LTO"], "fat")
                self.assertEqual(env["RUSTC_WRAPPER"], "")
                flag = f"profile-generate={directory / 'default-raw'}"
                self.assertEqual(env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f"), [*SETTINGS["rustflags"], "-C", flag])
                binary = output / name
                output.mkdir(exist_ok=True)
                binary.write_bytes(name.encode())
                row = {"target": {"name": name, "kind": [kind]}, "features": list(features),
                       "reason": "compiler-artifact", "executable": str(binary), "profile": {"opt_level": "3"}}
                if dependencies:
                    agnus = {"target": {"name": "agnus"}, "reason": "compiler-artifact", "features": ["final"]}
                    stdout.write((json.dumps(agnus) + "\n").encode())
                stdout.write((json.dumps(row) + "\n").encode())
                diagnostics = f"Running `rustc --crate-name {name.replace('-', '_')} --emit=dep-info,link -C lto=fat -C {flag}`"
                events.append(f"build {name}")
            elif command[1] == "merge":
                self.assertEqual(command, [compiler, "merge", "--failure-mode=any", "--input-files",
                                           "profile-inputs.txt", "-o", "emulator.profdata"])
                raw = (cwd / command[4]).read_text(encoding="utf-8").splitlines()
                self.assertEqual(len(raw), 62)
                self.assertFalse(any("prepare-peak" in name for name in raw))
                self.assertEqual(tuple((cwd / name).read_bytes().decode() for name in raw), CASE_IDS)
                (cwd / command[-1]).write_bytes(PROFILE)
                events.append("merge")
            else:
                self.assertEqual(command, [compiler, "show", "emulator.profdata"])
                status = int(failure == "readback")
                events.append("show")
            return SimpleNamespace(returncode=status, stderr=diagnostics)

        with (patch.object(peak, "prepare", side_effect=prepare(False)),
              patch.dict(sys.modules, {"component_performance_peak": SimpleNamespace(prepare=prepare(True))}),
              patch.object(execution, "read_kickstart", return_value=b"synthetic prerequisite"),
              patch.object(peak, "game_desktop"),
              patch.object(native_pgo_training, "cargo_training_settings", return_value=(SETTINGS, compiler)),
              patch.object(native_pgo_training.subprocess, "run", side_effect=process),
              patch.object(native_pgo_training, "source_identity", return_value=SOURCE),
              patch.object(native_pgo_training, "sys", SimpleNamespace(platform="win32", stderr=io.StringIO())),
              contextlib.redirect_stderr(io.StringIO())):
            _, report = native_pgo_training.train(root, directory)
        self.assertEqual(json.loads((directory / "training.json").read_bytes()), report)
        return report, compiler, lockfile

    def test_merges_only_validated_measurement_counters_in_recipe_order(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        report, compiler, lockfile = self.run_fixture(root / "training")
        self.assertEqual(self.events, [*(f"build {row[2]}" for row in BUILDS), *CASE_IDS, "merge", "show"])
        self.assertEqual(report["recipe"], "full-native-62")
        self.assertEqual(report["counts"], {"engine": 6, "game": 3, "component": 53})
        self.assertEqual(report["source"], SOURCE)
        self.assertEqual(report["compiler"], SETTINGS["compiler"])
        lock_digest = sha256(lockfile.read_bytes()).hexdigest()
        self.assertEqual(report["cargo_lock_sha256"], lock_digest)
        self.assertEqual(report["llvm_profdata"], {"name": compiler.name, "sha256": sha256(compiler.read_bytes()).hexdigest()})
        self.assertEqual(report["profile"], {"path": "training/emulator.profdata", "size": len(PROFILE),
                                             "sha256": sha256(PROFILE).hexdigest()})
        self.assertEqual([row["case_id"] for row in report["cases"]], list(CASE_IDS))
        for row in report["cases"]:
            self.assertEqual(row["raw"][0]["sha256"], sha256(row["case_id"].encode()).hexdigest())
        for built, (package, kind, name, profile, _, features, dependencies) in zip(report["artifacts"], BUILDS, strict=True):
            self.assertEqual(built["sha256"], sha256(name.encode()).hexdigest())
            self.assertEqual(built["cargo_lock_sha256"], lock_digest)
            self.assertEqual(built["profile"], {"opt_level": "3"})
            self.assertEqual(built["lto"], "fat")
            self.assertEqual(built["dependency_features"], list(dependencies))
            self.assertEqual(built["pgo"], {"mode": "profile-generate", "profile_sha256": None,
                                           "settings": {**SETTINGS, "lto": "fat", "artifact": {
                                               "package": package, "kind": kind, "name": name,
                                               "cargo_profile": profile, "features": list(features),
                                           }}})

    def test_rejects_failed_workloads_missing_counters_and_unreadable_profile(self):
        for failure, reason, merge in (("workload", "did not validate", False),
                                       ("counters", "complete set of LLVM counters", False),
                                       ("readback", "could not read the merged profile", True)):
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as temporary:
                location = Path(temporary) / "training"
                with self.assertRaisesRegex(ValueError, reason):
                    self.run_fixture(location, failure)
                record = json.loads((location / "training.json").read_bytes())
                self.assertEqual(record["status"], "failed")
                self.assertNotIn("profile", record)
                self.assertEqual("merge" in self.events, merge)
