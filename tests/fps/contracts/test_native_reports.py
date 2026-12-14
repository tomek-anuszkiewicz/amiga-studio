"""Focused process and case adapter contracts for the reporting launchers."""

import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from textwrap import dedent
import unittest
from unittest.mock import patch

import contracts
from fps import execution
from fps.mixed_load_fps.native import engine
from contracts.fixtures import copy_verifier
from tools.artifacts.verification_case_report import CONTEXT
from tools.artifacts.tests.test_verification_case_report import TASK_CONTEXT, init_repository


class NativeReportsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        init_repository(self.root)
        self.env = {key: value for key, value in os.environ.items() if key not in CONTEXT.values()}
        self.env.update(TASK_CONTEXT)

    def prepare_mixed_load_fps_worker(self):
        verifier = copy_verifier(self.root)

        # The fixture Cargo executable uses Python to run the local "build" file.
        # Cargo's reported executable then runs "bench" in the same checkout.
        fake_bin = self.root / "bin"
        fake_bin.mkdir()
        python = Path(sys.executable).resolve()
        cargo = fake_bin / ("cargo.exe" if os.name == "nt" else "cargo")
        shutil.copy2(python, cargo)
        store = self.root / "tools/native_profiles"
        store.mkdir()
        profile = b"fixture compiler profile"
        profile_sha256 = hashlib.sha256(profile).hexdigest()
        (store / f"{profile_sha256}.profdata.gz").write_bytes(gzip.compress(profile))
        (store / "manifest.json").write_text(json.dumps({"schema": 1, "profiles": [{
            "format": "gzip", "size": len(profile), "sha256": profile_sha256, "qualified_builds": [{
                "target": "fixture-target", "compiler": {
                    "release": "fixture release", "commit-hash": "fixture hash", "LLVM version": "fixture LLVM",
                }, "rustflags": ["-C", "fixture-stack"], "linker": None,
                "artifact": {"package": "machine_loop", "kind": "example", "name": "mixed_load_fps",
                             "cargo_profile": "release", "features": []},
            }],
        }]}), encoding="utf-8")
        (self.root / "Cargo.lock").write_text("fixture Cargo lock", encoding="utf-8")
        (self.root / "check").write_text(dedent("""\
            import json
            from pathlib import Path
            import sys
            output = Path(sys.argv[sys.argv.index("--target-dir") + 1])
            output.mkdir()
            for name, value in {
                "compiler": "release: fixture release\\ncommit-hash: fixture hash\\nLLVM version: fixture LLVM",
                "TARGET": "fixture-target", "CARGO_ENCODED_RUSTFLAGS": "-C\\x1ffixture-stack", "RUSTC_LINKER": "",
            }.items():
                (output / name).write_text(value, encoding="utf-8")
            print(json.dumps({"reason": "build-script-executed", "out_dir": str(output)}))
            """), encoding="utf-8")
        (self.root / "build").write_text(dedent("""\
            import json
            import os
            from pathlib import Path
            import sys
            assert sys.argv[1:] == ["--locked", "--release", "-p", "machine_loop",
                                    "--example", "mixed_load_fps", "--message-format=json",
                                    "--target", "fixture-target"]
            options = os.environ["CARGO_ENCODED_RUSTFLAGS"].split("\\x1f")
            assert options[:3] == ["-C", "fixture-stack", "-C"]
            profile = Path(options[3].removeprefix("profile-use="))
            assert profile.read_bytes() == b"fixture compiler profile"
            print(json.dumps({"reason": "compiler-artifact",
                              "target": {"name": "mixed_load_fps", "kind": ["example"]},
                              "features": [],
                              "executable": os.environ["FIXTURE_NATIVE_PYTHON"]}))
            """), encoding="utf-8")
        (self.root / "bench").write_text(dedent("""\
            import json
            import os
            import sys
            assert sys.argv[1:] == json.loads(os.environ.get("FIXTURE_NATIVE_ARGS", "[]"))
            if "--help" in sys.argv[1:]:
                print("Usage: synthetic mixed_load_fps bench")
                sys.exit(0)
            code = int(os.environ.get("FIXTURE_NATIVE_EXIT", 0))
            if code:
                print("Error: synthetic native failure")
                sys.exit(code)
            print("series=1 fields=120 seconds=1.5 ms_per_field=12.5 fields_per_second=80")
            print(json.dumps({"mode": "bench", "series_seconds": [1.5]}, indent=2))
            """), encoding="utf-8")
        (self.root / "audit").write_text(dedent("""\
            import json
            import os
            import sys
            assert sys.argv[1:] == json.loads(os.environ["FIXTURE_NATIVE_ARGS"])
            print("Completed synthetic audit")
            print(json.dumps({"mode": "audit", "series_seconds": []}, indent=2))
            """), encoding="utf-8")
        (self.root / "peak").write_text(dedent("""\
            import json
            import os
            import sys
            code = int(os.environ.get("FIXTURE_NATIVE_EXIT", 0))
            if code:
                print("Error: synthetic native failure")
                sys.exit(code)
            print(json.dumps({"mode": "peak", "field_boundaries_ns": [[80, 0], [81, 24_000_000_000]]}))
            """), encoding="utf-8")
        env = {key: value for key, value in self.env.items() if not key.upper().startswith("PYTHON")}
        env.update(PATH=os.pathsep.join((str(fake_bin), str(python.parent), env.get("PATH", ""))),
                   PYTHONHOME=sys.base_prefix, FIXTURE_NATIVE_PYTHON=sys.executable)
        return [sys.executable, "-B", str(verifier), "--_native-mixed-load-fps"], env

    def test_native_mixed_load_fps_entry_and_fps_caller_keep_results_and_exit_status(self):
        command, env = self.prepare_mixed_load_fps_worker()
        forwarded = ["--output", str(self.root / "sample output"), "--fields", "120",
                     "--warmup", "32", "--series", "1", "--ntsc"]
        passing = subprocess.run([*command, *forwarded], cwd=self.root,
                                 env=env | {"FIXTURE_NATIVE_ARGS": json.dumps(forwarded)}, capture_output=True,
                                 encoding="utf-8", timeout=15)
        self.assertEqual(passing.returncode, 0, passing.stderr + passing.stdout)
        self.assertNotIn("Mixed Load FPS executable SHA-256", passing.stdout)
        [location] = [line.removeprefix("[REPORT] ") for line in passing.stdout.splitlines()
                      if line.startswith("[REPORT] ")]
        location = Path(location)
        rows = [json.loads(line) for line in location.with_suffix(".jsonl").read_text(
            encoding="utf-8").splitlines()]
        self.assertEqual(rows[0]["producer"], "Mixed Load FPS benchmark")
        self.assertEqual(rows[0]["argv"], [sys.executable, *command[2:], *forwarded])
        [case] = [row for row in rows if row["event"] == "case_finished"]
        metrics = {"mode": "bench", "series_seconds": [1.5]}
        self.assertEqual((case["suite"], case["id"], case["outcome"], case["native"]),
                         ("machine_loop", "mixed_load_fps", "passed", metrics))
        self.assertEqual(case["build"]["pgo"]["mode"], "profile-use")
        self.assertEqual(case["build"]["pgo"]["profile_sha256"],
                         hashlib.sha256(b"fixture compiler profile").hexdigest())
        self.assertEqual(case["build"]["sha256"], execution.sha256(Path(sys.executable)))
        self.assertEqual(case["displayed_series"][0]["fields_per_second"], 80.0)
        native_output = ("series=1 fields=120 seconds=1.5 ms_per_field=12.5 fields_per_second=80\n"
                         + json.dumps(metrics, indent=2) + "\n")
        self.assertEqual(passing.stdout, f"[REPORT] {location}\n{native_output}")
        [execution_log] = [row["artifact"] for row in rows if row["event"] == "execution_log"]
        self.assertEqual(case["artifact"], execution_log)
        self.assertEqual(Path(execution_log).name, "mixed-load-fps-execution.log")
        self.assertEqual((location.parent / execution_log).read_text(encoding="utf-8"), native_output)
        [build_log] = [row["artifact"] for row in rows if row["event"] == "build_log"]
        self.assertEqual(json.loads((location.parent / build_log).read_text(encoding="utf-8")), {
            "reason": "compiler-artifact",
            "target": {"name": "mixed_load_fps", "kind": ["example"]},
            "features": [],
            "executable": sys.executable,
        })
        self.assertEqual((rows[-1]["exit_code"], rows[-1]["evidence"]), (0, "recorded"))

        for key in CONTEXT.values():
            env.pop(key, None)
        with (patch.object(execution, "REPO_ROOT", self.root),
              patch.dict(os.environ, env, clear=True)):
            self.assertEqual(engine.build_example(), (Path(sys.executable).resolve(), case["build"]))
            self.assertEqual(engine.measure(Path(sys.executable)), {
                "mode": "peak", "field_boundaries_ns": [[80, 0], [81, 24_000_000_000]],
            })
        env["FIXTURE_NATIVE_EXIT"] = "23"
        failed = subprocess.run(command, cwd=self.root, env=env, capture_output=True,
                                encoding="utf-8", timeout=15)
        self.assertEqual(failed.returncode, 23, failed.stderr + failed.stdout)
        self.assertIn("Error: synthetic native failure", failed.stdout)
        self.assertNotIn("[REPORT]", failed.stdout)
        with (patch.object(execution, "REPO_ROOT", self.root),
              patch.dict(os.environ, env, clear=True)):
            with self.assertRaisesRegex(RuntimeError, r"(?s)exited 23.*synthetic native failure"):
                engine.measure(Path(sys.executable))
        self.assertEqual(len(list(location.parent.glob("*.jsonl"))), 1)

    def test_native_mixed_load_fps_audit_uses_the_same_profiled_build(self):
        command, env = self.prepare_mixed_load_fps_worker()
        options = ["--fields", "32"]
        passing = subprocess.run([*command, "audit", *options], cwd=self.root,
                                 env=env | {"FIXTURE_NATIVE_ARGS": json.dumps(options)},
                                 capture_output=True, encoding="utf-8", timeout=15)
        self.assertEqual(passing.returncode, 0, passing.stderr + passing.stdout)
        [location] = [line.removeprefix("[REPORT] ") for line in passing.stdout.splitlines()
                      if line.startswith("[REPORT] ")]
        rows = [json.loads(line) for line in Path(location).with_suffix(".jsonl").read_text(
            encoding="utf-8").splitlines()]
        [case] = [row for row in rows if row["event"] == "case_finished"]
        self.assertEqual(case["native"], {"mode": "audit", "series_seconds": []})
        self.assertEqual(case["build"]["pgo"]["mode"], "profile-use")

    def test_native_mixed_load_fps_worker_forwards_help_without_recording_a_measurement(self):
        command, env = self.prepare_mixed_load_fps_worker()
        forwarded = ["--ntsc", "--help"]
        attempt = subprocess.run([*command, *forwarded], cwd=self.root,
                                 env=env | {"FIXTURE_NATIVE_ARGS": json.dumps(forwarded)}, capture_output=True,
                                 encoding="utf-8", timeout=15)
        self.assertEqual(attempt.returncode, 0, attempt.stderr + attempt.stdout)
        [location] = [Path(line.removeprefix("[REPORT] ")) for line in attempt.stdout.splitlines()
                      if line.startswith("[REPORT] ")]
        native_output = "Usage: synthetic mixed_load_fps bench\n"
        self.assertEqual(attempt.stdout, f"[REPORT] {location}\n{native_output}")
        rows = [json.loads(line) for line in location.with_suffix(".jsonl").read_text(
            encoding="utf-8").splitlines()]
        self.assertEqual(rows[0]["argv"], [sys.executable, *command[2:], *forwarded])
        self.assertFalse({"case_selected", "case_started", "case_finished", "counts"}.intersection(
            row["event"] for row in rows))
        [execution_log] = [row["artifact"] for row in rows if row["event"] == "execution_log"]
        self.assertEqual((location.parent / execution_log).read_text(encoding="utf-8"), native_output)
        self.assertEqual((rows[-1]["exit_code"], rows[-1]["evidence"]), (0, "recorded"))
