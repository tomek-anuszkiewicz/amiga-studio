"""Check coverage collection, export and Windows profile staging."""

import contextlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from coverage_fixtures import REPORTS, scope, write_json

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coverage_run


class CoverageExportTests(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(directory).resolve() / "checkout with spaces żółć"
        self.inputs = self.root / ".agent/tmp/coverage/run-current"
        self.inputs.mkdir(parents=True)
        self.target = self.root / coverage_run.TARGET
        self.target.mkdir()
        self.report = self.inputs / coverage_run.RAW_REPORT
        self.packages = [{"id": "project", "name": "cpu"}, {"id": "harness", "name": "cpu_tests"}]
        self.inventory = {
            "rust-binaries": {},
            "rust-build-meta": {"target-directory": str(self.target), "build-directory": str(self.target),
                                "non-test-binaries": {},
                                "platforms": {"host": {"platform": {"triple": "fixture-host"},
                                                       "libdir": {"status": "available",
                                                                  "path": str(self.root / "toolchain/lib")}},
                                              "targets": []}},
        }
        legacy = scope(self.root, ("cpu",))
        legacy.pop("compilation_target")
        legacy["target_triple"] = "fixture-host"
        write_json(self.inputs / coverage_run.SCOPE, legacy)

    def select_binaries(self, tests, *, auxiliary=(), unselected=()):
        self.inventory["rust-binaries"] = {path.stem: {"binary-path": str(path), "package-id": "project"}
                                          for path in tests}
        self.inventory["rust-build-meta"]["non-test-binaries"] = {"project": list(auxiliary),
                                                                  "harness": list(unselected)}
        write_json(self.inputs / "binaries.json", self.inventory)

    def test_export_uses_short_llvm_commands_and_only_current_paths(self):
        binary = self.target / "test-current.exe"
        profiles = [self.inputs / f"{number:03d}-{'profile-name-' * 7}.profraw" for number in range(260)]
        child = self.target / "companion tool.exe"
        child_profile = self.inputs / "child.profraw"
        library = self.target / "compiled library.dll"
        import_library = self.target / "import library.lib"
        symbols = self.target / "debug info.pdb"
        excluded = self.target / "unselected.exe"
        stale = self.inputs.with_name("run-earlier") / "earlier.profraw"
        stale.parent.mkdir()
        for path in (binary, *profiles, child, child_profile, library, import_library, symbols, excluded, stale):
            path.touch()
        self.target.joinpath("stale.profraw").touch()
        self.target.joinpath("stale.exe").touch()
        self.select_binaries([binary], auxiliary=[
            {"path": child.name, "kind": "bin-exe"}, {"path": library.name, "kind": "dylib"},
            {"path": import_library.name, "kind": "dylib"}, {"path": symbols.name, "kind": "dylib"}],
            unselected=[{"path": excluded.name, "kind": "bin-exe"}])

        expected_profiles = {binary: profiles, child: [child_profile], library: []}
        exported = {}

        def llvm(command, *, cwd, stdout, **options):
            self.assertEqual(cwd, self.root)
            self.assertFalse(options.get("shell", False))
            self.assertLess(len(subprocess.list2cmdline(command)), 1000)
            if command[0:2] == ["profdata", "merge"]:
                manifest = Path(command[command.index("-f") + 1])
                self.assertEqual(manifest.name, "profiles.txt")
                entries = manifest.read_text(encoding="utf-8").splitlines()
                if len(entries) > 1:
                    self.assertGreater(len(subprocess.list2cmdline(entries)), 32767)
                    self.assertCountEqual(entries, [str(profile) for profile in profiles])
                else:
                    self.assertEqual(entries, [str(child_profile)])
                self.assertIn("-sparse", command)
                Path(command[command.index("-o") + 1]).write_bytes(b"merged fixture")
                return subprocess.CompletedProcess(command, 0, stderr="")

            self.assertEqual(command[:3], ["cov", "export", "-format=text"])
            response, = (Path(argument[1:]) for argument in command if argument.startswith("@"))
            self.assertEqual(response.name, "objects.rsp")
            entries = response.read_text(encoding="utf-8").splitlines()
            entry, = entries
            selected = Path(entry.removeprefix('-object "').removesuffix('"'))
            self.assertIn(selected, expected_profiles)
            manifest = response.with_name("profiles.txt")
            if expected_profiles[selected]:
                self.assertCountEqual(manifest.read_text(encoding="utf-8").splitlines(),
                                      [str(path) for path in expected_profiles[selected]])
            exported[selected] = response.parent / coverage_run.RAW_REPORT
            ignored = command[command.index("-ignore-filename-regex") + 1]
            self.assertIsNone(re.search(ignored, str(self.root / "crates/cpu/src/lib.rs")))
            self.assertIsNotNone(re.search(ignored, str(self.root / "crates/cpu/tests/test_cpu.rs")))
            self.assertIsNotNone(re.search(ignored, str(self.root / "crates/cpu/src/cpu_tests.rs")))
            stdout.write(b'{"data": []}')
            return subprocess.CompletedProcess(command, 0, stderr="")

        with patch.object(sys, "platform", "win32"), \
             patch.object(coverage_run, "workspace_packages", return_value=(self.packages, {})), \
             patch.object(coverage_run, "llvm_tools", return_value=("profdata", "cov")), \
             patch.object(coverage_run, "attribute_profiles", return_value=expected_profiles) as attribute, \
             patch.object(coverage_run, "merge_reports",
                          side_effect=lambda paths, target: write_json(target, {"data": []})) as merge, \
             patch.object(coverage_run.subprocess, "run", side_effect=llvm) as launch:
            self.assertEqual(coverage_run.export(self.root, self.inputs), 0)
        self.assertCountEqual(attribute.call_args.args[-2], expected_profiles)
        self.assertCountEqual(attribute.call_args.args[-1], [*profiles, child_profile])
        self.assertCountEqual(exported, expected_profiles)
        self.assertCountEqual(merge.call_args.args[0], exported.values())
        self.assertEqual(launch.call_count, 5)
        self.assertEqual(json.loads(self.report.read_text(encoding="utf-8")), {"data": []})
        for path in (binary, child):
            self.assertEqual(exported[path].with_name("coverage.profdata").read_bytes(), b"merged fixture")
        self.assertFalse(any((self.inputs / name).exists() for name in REPORTS))

    def test_missing_current_inputs_fail_before_llvm_launches(self):
        binary = self.target / "coverage_fixture"
        self.select_binaries([binary])
        stale = self.inputs.with_name("run-earlier")
        stale.mkdir()
        (stale / "earlier.profraw").touch()
        with patch.object(coverage_run, "workspace_packages", return_value=(self.packages, {})), \
             patch.object(coverage_run, "llvm_tools", return_value=("profdata", "cov")), \
             patch.object(coverage_run.subprocess, "run") as launch:
            with self.assertRaisesRegex(ValueError, "missing object"):
                coverage_run.export(self.root, self.inputs)
            binary.touch()
            with self.assertRaisesRegex(ValueError, "no raw coverage profiles"):
                coverage_run.export(self.root, self.inputs)
        launch.assert_not_called()
        self.assertFalse(self.report.exists())

    def test_zero_exit_mapping_warning_keeps_inputs_but_fails_export(self):
        binary = self.target / "coverage_fixture"
        binary.touch()
        self.select_binaries([binary])
        (self.inputs / "current.profraw").write_bytes(b"raw fixture")
        earlier = self.inputs.with_name("run-earlier")
        earlier.mkdir()
        for name in REPORTS:
            (earlier / name).write_bytes(f"Earlier {name}".encode("utf-8"))
        diagnostic = "warning: 312 functions have mismatched data\n"

        def llvm(command, *, stdout, **options):
            if command[1] == "merge":
                Path(command[command.index("-o") + 1]).write_bytes(b"merged fixture")
                return subprocess.CompletedProcess(command, 0, stderr="")
            stdout.write(b'{"data": []}')
            return subprocess.CompletedProcess(command, 0, stderr=diagnostic)

        with patch.object(coverage_run, "workspace_packages", return_value=(self.packages, {})), \
             patch.object(coverage_run, "llvm_tools", return_value=("profdata", "cov")), \
             patch.object(coverage_run, "attribute_profiles",
                          return_value={binary: [self.inputs / "current.profraw"]}), \
             patch.object(coverage_run.subprocess, "run", side_effect=llvm) as launch, \
             contextlib.redirect_stderr(io.StringIO()) as errors:
            with self.assertRaisesRegex(ValueError, "did not complete without diagnostics"):
                coverage_run.export(self.root, self.inputs)
        self.assertIn(diagnostic.strip(), errors.getvalue())
        self.assertEqual(launch.call_count, 2)
        for name in ("binaries.json", "current.profraw"):
            self.assertTrue((self.inputs / name).is_file(), name)
        log, = (self.inputs / "exports").rglob("llvm-cov.stderr.log")
        self.assertEqual(log.read_text(encoding="utf-8"), diagnostic)
        for name in ("coverage.profdata", "profiles.txt", "objects.rsp"):
            self.assertTrue(log.with_name(name).is_file(), name)
        self.assertFalse(any((self.inputs / name).exists() for name in REPORTS))
        for name in REPORTS:
            self.assertEqual((earlier / name).read_bytes(), f"Earlier {name}".encode("utf-8"))

    def test_llvm_tools_use_host_toolchain_names_on_windows_and_other_platforms(self):
        build = self.inventory["rust-build-meta"]
        tool_directory = self.root / "toolchain/bin"
        for platform, extension in (("win32", ".exe"), ("linux", ""), ("darwin", "")):
            with self.subTest(platform=platform), patch.object(sys, "platform", platform), \
                 patch.dict(os.environ, {}, clear=True):
                self.assertEqual(coverage_run.llvm_tools(build), [
                    str(tool_directory / f"llvm-profdata{extension}"), str(tool_directory / f"llvm-cov{extension}")])

    def test_nextest_runs_the_same_binaries_inventory_that_was_collected(self):
        setup = {"CARGO_LLVM_COV": "1", "RUSTC_WRAPPER": r"D:\Coverage Tools\cargo-llvm-cov.exe"}
        settings = "".join(f'$env:{key}="' + "".join(f"`u{{{ord(char):x}}}" for char in value) + '"\n'
                           for key, value in setup.items())
        binary = self.target / "coverage_fixture"
        binary.touch()
        self.select_binaries([binary])
        (self.inputs / "binaries.json").unlink()
        (self.inputs / coverage_run.SCOPE).unlink()
        artifact = {"reason": "compiler-artifact", "fresh": True, "package_id": "project"}
        build = self.inventory["rust-build-meta"]
        build["target-platforms"] = [{"triple": "fixture-host"}]
        build["platforms"]["host"]["platform"]["target-features"] = ["fixture-private-feature"]
        stream = json.dumps(artifact) + "\n" + json.dumps(self.inventory) + "\n"
        tools = self.fixture_llvm_tools(self.root / "toolchain/bin")

        def invoke(command, **_):
            if command[:3] == ["cargo", "llvm-cov", "show-env"]:
                return subprocess.CompletedProcess(command, 0, stdout=settings)
            if command[:3] == ["cargo", "nextest", "list"]:
                return subprocess.CompletedProcess(command, 0, stdout=stream)
            self.assertEqual(command[:4], ["cargo", "nextest", "run", "--binaries-metadata"])
            with open(command[4], "rb") as inventory_stream:
                self.assertEqual(json.load(inventory_stream), self.inventory)
            return subprocess.CompletedProcess(command, 42)

        with patch.object(coverage_run, "windows_profile_path", return_value=True), \
             patch.dict(os.environ, {}, clear=True), \
             patch.object(coverage_run, "workspace_packages", return_value=(self.packages, {})), \
             patch.object(coverage_run.subprocess, "run", side_effect=invoke) as launch:
            self.assertEqual(coverage_run.run_tests(self.root, self.inputs, ["-p", "cpu"]), 42)
        show_env, collect, run = launch.call_args_list
        self.assertEqual(show_env.args[0], ["cargo", "llvm-cov", "show-env", "--pwsh"])
        self.assertEqual(show_env.kwargs["env"]["CARGO_BUILD_BUILD_DIR"], str(self.target))
        self.assertEqual(collect.args[0][:7], ["cargo", "nextest", "list", "--list-type", "binaries-only",
                                             "--message-format", "json"])
        self.assertEqual(collect.args[0][-2:], ["-p", "cpu"])
        self.assertIn("--cargo-message-format", collect.args[0])
        saved = self.inputs / "binaries.json"
        metadata = self.inputs / coverage_run.SCOPE
        for path in (saved, metadata):
            content = path.read_text(encoding="utf-8")
            for private_value in ("fixture-host", "fixture-private-feature", "toolchain"):
                self.assertNotIn(private_value, content)
        retained = json.loads(saved.read_text(encoding="utf-8"))
        self.assertEqual(retained["rust-binaries"], self.inventory["rust-binaries"])
        self.assertEqual(retained["rust-build-meta"]["non-test-binaries"], build["non-test-binaries"])
        self.assertIsNone(json.loads(metadata.read_text(encoding="utf-8"))["compilation_target"])
        self.assertEqual(set(retained["llvm-tools-sha256"]), {tool for tool in coverage_run.LLVM_TOOLS.values()})
        with patch.dict(os.environ, tools, clear=True):
            self.assertEqual(coverage_run.export_tools(self.root, retained), list(tools.values()))
        self.assertEqual(json.loads((self.inputs / "cargo-build.jsonl").read_text(encoding="utf-8")), artifact)
        self.assertNotEqual(run.args[0][4], str(saved))
        self.assertEqual(run.args[0][-7:], [".config/nextest.toml", "--profile", "default", "--retries", "0",
                                          "--no-tests", "fail"])
        self.assertIn("--no-fail-fast", run.args[0])
        self.assertEqual(collect.kwargs["env"]["RUSTC_WRAPPER"], setup["RUSTC_WRAPPER"])
        self.assertNotIn(str(self.inputs), collect.kwargs["env"].get("LLVM_PROFILE_FILE", ""))
        self.assertEqual(run.kwargs["env"]["RUSTC_WRAPPER"], setup["RUSTC_WRAPPER"])
        self.assertEqual(run.kwargs["env"]["LLVM_PROFILE_FILE"], str(self.inputs / "%p-%m.profraw"))

    def fixture_llvm_tools(self, directory):
        directory.mkdir(parents=True)
        suffix = ".exe" if os.name == "nt" else ""
        paths = {key: directory / (tool + suffix) for key, tool in coverage_run.LLVM_TOOLS.items()}
        for tool in paths.values():
            tool.write_bytes(tool.name.encode("utf-8"))
        return {key: str(path) for key, path in paths.items()}

    def test_export_rejects_a_toolchain_change_while_retaining_inputs(self):
        tools = self.fixture_llvm_tools(self.root / "toolchain/bin")
        fixture_output = str(self.root / "toolchain/lib") + "\n"
        with patch.dict(os.environ, {}, clear=True), \
             patch.object(coverage_run.subprocess, "run",
                          return_value=subprocess.CompletedProcess([], 0, stdout=fixture_output)) as probe:
            _, identities = coverage_run.llvm_commands(self.root, os.environ, build=self.inventory["rust-build-meta"])
            inventory = {"llvm-tools-sha256": identities}
            self.assertEqual(coverage_run.export_tools(self.root, inventory), list(tools.values()))
            self.assertEqual(probe.call_args.args[0], ["rustc", "--print", "target-libdir"])
            Path(tools["LLVM_OBJDUMP"]).write_bytes(b"other LLVM release")
            with self.assertRaisesRegex(ValueError, "same LLVM tools"):
                coverage_run.export_tools(self.root, inventory)

    def test_inventory_stream_closes_if_nextest_exits_before_reading(self):
        with coverage_run.nextest_inventory(self.inputs, self.inventory):
            pass
        self.assertEqual(list(self.inputs.iterdir()), [self.inputs / coverage_run.SCOPE])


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
