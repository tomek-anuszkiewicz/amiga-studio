"""Check coverage counts with an offline workspace and the host Rust toolchain."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.artifacts.tests.test_verification_case_report import init_repository
from verifier_fixtures import copy_verifier_cli

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import coverage_run
from tools.artifacts.verification_case_report import CONTEXT
from execution import COMMAND_LOG


PRODUCTION = """\
#[inline(never)]
pub fn unit_value(value: u32) -> u32 {
    value + 1
}

#[inline(never)]
pub fn integration_value(value: u32) -> u32 {
    value + 2
}

#[inline(never)]
pub fn child_value(value: u32) -> u32 {
    value + 3
}

#[inline(always)]
pub fn shared_value(value: u32) -> u32 {
    if value == 0 { 10 } else { 20 }
}

#[inline(always)]
pub fn first_only(value: u32) -> u32 {
    if value == 0 { 30 } else { 40 }
}

#[inline(always)]
pub fn never_called(value: u32) -> u32 {
    if value == 0 { 50 } else { 60 }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_unit_value() {
        assert_eq!(super::unit_value(5), 6);
    }
}
"""


class OfflineCoverageTests(unittest.TestCase):
    def setUp(self):
        prefix = "coverage źródło 東京 %p " if sys.platform == "win32" else "coverage źródło 東京 "
        fixture = self.enterContext(tempfile.TemporaryDirectory(prefix=prefix))
        self.root = Path(fixture).resolve()
        init_repository(self.root)
        self.env = {name: value for name, value in os.environ.items() if name not in (*CONTEXT.values(), COMMAND_LOG)}
        self.env.update(CARGO_NET_OFFLINE="true", CARGO_TERM_COLOR="never", PYTHONIOENCODING="utf-8")
        copy_verifier_cli(self.root / "tools/verify", modules=(
            "cli", "commands", "coverage_attribution", "coverage_merge",
            "coverage_report", "coverage_run", "execution",
            "timing_report", "unused_dependencies", "verify",
        ))
        self.write(".config/nextest.toml", '[profile.default]\ntest-threads = 2\n')
        self.workspace("observed", "unchanged", "retired", "cpu_tests")
        self.package("observed", PRODUCTION)
        self.package("cpu_tests", 'compile_error!("The standard harness is outside ordinary coverage.");\n')
        self.write("crates/observed/src/bin/companion.rs", """\
fn main() {
    assert_eq!(observed::child_value(7), 10);
}
""")
        self.package("unchanged", """\
pub fn value() -> u32 {
    11
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_unchanged_value() {
        assert_eq!(super::value(), 11);
    }
}
""")
        self.package("retired", """\
pub fn retired_value() -> u32 {
    23
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_retired_value() {
        assert_eq!(super::retired_value(), 23);
    }
}
""")
        self.write_integration(2)
        self.write("crates/observed/tests/second_binary.rs", """\
#[test]
fn calls_the_shared_library_from_a_second_binary() {
    assert_eq!(observed::shared_value(1), 20);
}
""")
        self.coverage = self.root / ".agent/tmp/coverage"

    def write(self, location, source):
        path = self.root / location
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(source, encoding="utf-8", newline="\n")

    def workspace(self, *names):
        members = ", ".join(f'"crates/{name}"' for name in names)
        self.write("Cargo.toml", f'[workspace]\nresolver = "2"\nmembers = [{members}]\n')

    def package(self, name, source):
        self.write(f"crates/{name}/Cargo.toml", f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n')
        self.write(f"crates/{name}/src/lib.rs", source)

    def write_integration(self, calls):
        self.write("crates/observed/tests/integration_call.rs", f"""\
#[test]
fn reads_integration_and_companion_values() {{
    assert_eq!(observed::shared_value(0), 10);
    assert_eq!(observed::first_only(0), 30);
    for value in 0..{calls} {{
        assert_eq!(observed::integration_value(value), value + 2);
    }}
    let child = std::process::Command::new(env!("CARGO_BIN_EXE_companion"))
        .current_dir(std::env::current_dir().unwrap().join("tests"))
        .status()
        .unwrap();
    assert!(child.success());
}}
""")

    def command(self, *command):
        result = subprocess.run(command, cwd=self.root, env=self.env, capture_output=True,
                                text=True, encoding="utf-8", errors="replace", timeout=120)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result.stdout

    def run_coverage(self, *selection):
        previous = set(self.coverage.glob("run-*"))
        output = self.command(sys.executable, "-B", "tools/verify/verify.py",
                              "test", "coverage", *selection)
        self.assertNotIn("Case report command log is unavailable", output)
        run, = set(self.coverage.glob("run-*")) - previous
        self.assertIn(f"Coverage reports complete: {run}", output)
        for filename in ("coverage.json", "summary.json", "gaps.md"):
            self.assertTrue((run / filename).is_file(), output)
        self.assertTrue(list(run.rglob("*.profraw")), output)
        for name in ("llvm-profdata.stderr.log", "llvm-cov.stderr.log"):
            diagnostics = list((run / "exports").rglob(name))
            self.assertTrue(diagnostics, output)
            for diagnostic in diagnostics:
                self.assertEqual(diagnostic.read_text(encoding="utf-8").strip(), "", output)
        return run

    def production_counts(self, run):
        data = json.loads((run / "coverage.json").read_text(encoding="utf-8"))["data"]
        source = self.root / "crates/observed/src/lib.rs"
        entries = {line: [] for line, text in enumerate(PRODUCTION.splitlines(), start=1)
                   if text.startswith("pub fn ")}
        for entry in data:
            for function in entry["functions"]:
                region = function["regions"][0]
                file = Path(function["filenames"][region[5]]).resolve()
                if file == source and region[0] in entries:
                    entries[region[0]].append(function["count"])
        for line, counts in entries.items():
            self.assertTrue(counts, f"Missing coverage mapping for {source.name}:{line}")
        return tuple(sum(counts) for counts in entries.values())

    def assert_branch_regions(self, run):
        source = self.root / "crates/observed/src/lib.rs"
        detail = json.loads((run / "coverage.json").read_text(encoding="utf-8"))
        file, = (file for entry in detail["data"] for file in entry["files"]
                 if Path(file["filename"]).resolve() == source)
        for token, count in (("{ 10 }", 1), ("{ 20 }", 1), ("{ 30 }", 1), ("{ 40 }", 0)):
            line, = ((number, text) for number, text in enumerate(PRODUCTION.splitlines(), start=1)
                     if token in text)
            position = (line[0], line[1].index(token) + 3)
            segment = next(segment for segment in reversed(file["segments"])
                           if tuple(segment[:2]) <= position)
            self.assertTrue(segment[3], f"Missing coverage for {token}")
            self.assertFalse(segment[5], f"Coverage unexpectedly marks {token} as a gap region")
            self.assertEqual(segment[2], count, f"Incorrect count for {token}")

    def build_artifacts(self, run, target):
        messages = (run / "cargo-build.jsonl").read_text(encoding="utf-8").splitlines()
        artifacts = [entry for entry in map(json.loads, messages)
                     if entry.get("reason") == "compiler-artifact" and entry["target"]["name"] == target]
        self.assertTrue(artifacts, f"Cargo omitted the build result for {target}")
        return artifacts

    def assert_workspace_cases_ran_once(self, run):
        logs = [path.read_text(encoding="utf-8") for path in run.glob("*.log")]
        log, = (text for text in logs if f"{coverage_run.SCRIPT} test " in text.partition("\n")[0])
        cases = ("tests::reads_unit_value", "reads_integration_and_companion_values",
                 "calls_the_shared_library_from_a_second_binary", "tests::reads_unchanged_value")
        for case in cases:
            self.assertEqual(len(re.findall(rf"(?m)^\s*PASS\b[^\n]*\b{re.escape(case)}\s*$", log)), 1, log)

    def test_warm_workspace_counts_stay_current_when_an_integration_test_changes(self):
        # Retain actual instrumented binaries and counters from a package removed before workspace measurement.
        self.command("cargo", "generate-lockfile", "--offline")
        retired = self.run_coverage("crate", "retired")
        retired_inventory = json.loads((retired / "binaries.json").read_text(encoding="utf-8"))
        retired_binary, = (Path(binary["binary-path"]).resolve()
                           for binary in retired_inventory["rust-binaries"].values())
        retired_profiles = {path.relative_to(retired): path.read_bytes() for path in retired.rglob("*.profraw")}
        self.workspace("observed", "unchanged", "cpu_tests")
        self.command("cargo", "generate-lockfile", "--offline")

        cold = self.run_coverage("workspace")
        self.assertEqual(self.production_counts(cold), (1, 2, 1, 2, 1, 0))
        self.assertTrue(any(not item["fresh"] for item in self.build_artifacts(cold, "integration_call")))
        warm = self.run_coverage("workspace")
        self.assertEqual(self.production_counts(warm), (1, 2, 1, 2, 1, 0))
        self.assertTrue(all(item["fresh"] for item in self.build_artifacts(warm, "integration_call")))

        self.write_integration(3)
        edited = self.run_coverage("workspace")
        self.assertEqual(self.production_counts(edited), (1, 3, 1, 2, 1, 0))
        self.assertTrue(any(not item["fresh"] for item in self.build_artifacts(edited, "integration_call")))
        for attempt in (warm, edited):
            self.assertTrue(all(item["fresh"] for item in self.build_artifacts(attempt, "unchanged")))
        for attempt in (cold, warm, edited):
            self.assert_workspace_cases_ran_once(attempt)
            self.assert_branch_regions(attempt)
            objects = "\n".join(path.read_text(encoding="utf-8")
                                for path in (attempt / "exports").rglob("objects.rsp"))
            self.assertNotIn(retired_binary.as_posix(), objects)
            self.assertRegex(objects, r'/companion(?:\.exe)?"')
            profiles = [Path(profile) for path in (attempt / "exports").rglob("profiles.txt")
                        for profile in path.read_text(encoding="utf-8").splitlines()]
            self.assertCountEqual(profiles, attempt.rglob("*.profraw"))
            scope = json.loads((attempt / "summary.json").read_text(encoding="utf-8"))["verification_scope"]
            self.assertEqual(scope["test_packages"], ["observed", "unchanged"])
            self.assertTrue(scope["full_workspace"])
            self.assertEqual(Path(scope["build_target"]), self.root / coverage_run.TARGET)
            self.assertIsNone(scope["compilation_target"])
            self.assertNotIn("target_triple", scope)
        self.assertTrue(retired_binary.is_file())
        self.assertEqual({path.relative_to(retired): path.read_bytes() for path in retired.rglob("*.profraw")},
                         retired_profiles)
        self.assertEqual(self.production_counts(cold), (1, 2, 1, 2, 1, 0))


class WindowsProfileStagingTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.inputs = self.root / "run %p"
        self.inputs.mkdir()
        self.stage = self.root / "stage"
        self.stage.mkdir()
        self.command = ["cargo", "nextest", "run"]
        self.enterContext(patch.object(coverage_run.sys, "platform", "win32"))
        self.enterContext(patch.object(coverage_run, "windows_profile_stage", return_value=self.stage))

    def emit_profile(self, code, *, occupied=False):
        def nextest(command, *, cwd, env):
            self.assertEqual(command, self.command)
            self.assertEqual(cwd, self.root)
            self.assertEqual(env["LLVM_PROFILE_FILE"], str(self.stage / "%p-%m.profraw"))
            (self.stage / "current.profraw").write_bytes(b"current counters")
            if occupied:
                (self.inputs / "current.profraw").write_bytes(b"existing counters")
            return subprocess.CompletedProcess(command, code)

        return patch.object(coverage_run.subprocess, "run", side_effect=nextest)

    def test_failed_tests_keep_completed_profiles_in_run_directory(self):
        with self.emit_profile(42):
            self.assertEqual(coverage_run.run_nextest(self.command, self.root, self.inputs, {}), 42)
        self.assertEqual((self.inputs / "current.profraw").read_bytes(), b"current counters")
        self.assertFalse(self.stage.exists())

    def test_interruption_keeps_profiles_at_logged_stage(self):
        with self.emit_profile(130):
            self.assertEqual(coverage_run.run_nextest(self.command, self.root, self.inputs, {}), 130)
        self.assertEqual((self.stage / "current.profraw").read_bytes(), b"current counters")
        self.assertEqual(list(self.inputs.iterdir()), [])

    def test_transfer_failure_keeps_both_profiles(self):
        with self.emit_profile(0, occupied=True):
            with self.assertRaisesRegex(ValueError, "Nextest exited with code 0. Could not transfer all raw profiles"):
                coverage_run.run_nextest(self.command, self.root, self.inputs, {})
        self.assertEqual((self.inputs / "current.profraw").read_bytes(), b"existing counters")
        self.assertEqual((self.stage / "current.profraw").read_bytes(), b"current counters")


if __name__ == "__main__":
    unittest.main()
