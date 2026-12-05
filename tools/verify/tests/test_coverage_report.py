"""Coverage summaries identify the executed test scope and reject stale data."""
import contextlib
from datetime import datetime
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

from test_case_report import init_repository

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import coverage_report
import coverage_run
import verify
from cli import parse_args
from commands import select_coverage_commands


REPORTS = ("coverage.json", "summary.json", "gaps.md")


def write_json(path, document):
    path.write_text(json.dumps(document), encoding="utf-8")


def scope(root, packages, *, workspace=False):
    return {"test_packages": sorted(packages), "full_workspace": workspace,
            "source_files": "current production source in selected ordinary packages",
            "build_target": str(root / coverage_run.TARGET), "compilation_target": "fixture-target"}


def llvm_document(sources):
    summary = {name: {"count": 4, "covered": 3, "percent": 75}
               for name in ("lines", "functions", "regions")}
    files = [{"filename": str(source), "summary": summary,
              "segments": [[10, 1, 0, True, True, False], [10, 8, 0, False, False, False]]}
             for source in sources]
    functions = [{"name": "fixture", "filenames": [item["filename"]], "count": 0,
                  "regions": [[10, 1, 10, 8, 0, 0, 0, 0]]} for item in files]
    return {"data": [{"totals": summary, "files": files, "functions": functions}]}


class CoverageReportTests(unittest.TestCase):
    def test_summary_records_selected_packages_without_claiming_workspace_coverage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            run = root / ".agent/tmp/coverage/run-selected"
            run.mkdir(parents=True)
            report = run / "summary.json"
            source = root / "crates/gui/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text("fixture", encoding="utf-8")
            unselected = root / "crates/unselected/src/lib.rs"
            unselected.parent.mkdir(parents=True)
            unselected.write_text("fixture", encoding="utf-8")
            export = run / coverage_run.RAW_REPORT
            original = llvm_document([source, unselected, root / "crates/retired/src/lib.rs",
                                      source.parent / "deleted.rs"])
            write_json(export, original)
            expected_scope = scope(root, ("gui", "cpu"))
            write_json(run / coverage_run.SCOPE, expected_scope)
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {
                     root / "crates/gui": "gui", root / "crates/cpu": "cpu",
                     root / "crates/unselected": "unselected"})), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(coverage_report.main([
                    "--run-dir", str(run), "--package", "gui", "--package", "cpu"]), 0, output.getvalue())
            summary = json.loads(report.read_text(encoding="utf-8"))
            self.assertEqual(summary["verification_scope"], expected_scope)
            self.assertEqual(len(summary["data"][0]["files"]), 1)
            self.assertIn("Excluded 3", output.getvalue())
            self.assertIn("75.00% (3/4)", output.getvalue())
            for name in REPORTS:
                self.assertIn(str(run / name), output.getvalue())
            self.assertEqual(json.loads(export.read_text(encoding="utf-8")), original)
            scoped = json.loads((run / "coverage.json").read_text(encoding="utf-8"))["data"][0]
            self.assertEqual(len(scoped["functions"]), 1)
            self.assertEqual(scoped["functions"][0]["filenames"], [str(source)])
            self.assertIn("segments", scoped["files"][0])
            gaps = report.with_name("gaps.md").read_text(encoding="utf-8")
            self.assertIn("crates/gui/src/lib.rs", gaps)
            self.assertIn("10:1-10:8", gaps)
            self.assertIn("Function entries: 10:1", gaps)
            self.assertNotIn("unselected", gaps)
            self.assertNotIn("retired", gaps)
            self.assertIn("Scope: selected packages only.", gaps)
            self.assertIn("Build target: `fixture-target`", gaps)

    def test_saved_legacy_scope_does_not_repeat_an_ambiguous_triple_without_an_inventory(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            source = root / "crates/cpu/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.touch()
            initial = scope(root, ("cpu",))
            initial.pop("compilation_target")
            initial["target_triple"] = "fixture-private-host"
            metadata = root / coverage_run.SCOPE
            write_json(metadata, initial)
            write_json(root / coverage_run.RAW_REPORT, llvm_document([source]))
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {root / "crates/cpu": "cpu"})), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(coverage_report.main(["--run-dir", str(root), "--saved-scope"]), 0,
                                 output.getvalue())
            for name in REPORTS:
                self.assertNotIn("fixture-private-host", (root / name).read_text(encoding="utf-8"))
            self.assertIn("unreported in the saved scope", (root / "gaps.md").read_text(encoding="utf-8"))
            self.assertEqual(json.loads(metadata.read_text(encoding="utf-8")), initial)

    def test_missing_export_does_not_consume_earlier_coverage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            coverage = root / ".agent/tmp/coverage"
            earlier, current = (coverage / name for name in ("run-earlier", "run-current"))
            earlier.mkdir(parents=True)
            current.mkdir()
            source = root / "crates/gui/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.touch()
            for folder in (earlier, coverage):
                write_json(folder / coverage_run.RAW_REPORT, llvm_document([source]))
            write_json(current / coverage_run.SCOPE, scope(root, ("gui",)))
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {source.parents[1]: "gui"})), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(coverage_report.main(["--run-dir", str(current), "--package", "gui"]), 1)
            self.assertIn(f"{str(current / coverage_run.RAW_REPORT)!r}", output.getvalue())
            self.assertFalse(any((current / name).exists() for name in REPORTS))
            for folder in (earlier, coverage):
                self.assertEqual(json.loads((folder / coverage_run.RAW_REPORT).read_text(encoding="utf-8")),
                                 llvm_document([source]))

    def test_zero_count_spans_keep_partial_lines_and_skip_unmapped_or_gap_regions(self):
        segments = [[10, 1, 4, True, True, False],
                    [10, 9, 0, True, True, False],
                    [10, 12, 0, True, False, False],
                    [10, 16, 4, True, False, False],
                    [11, 1, 0, False, False, False],
                    [12, 1, 0, True, False, True],
                    [13, 1, 0, True, True, False],
                    [14, 1, 0, False, False, False]]
        self.assertEqual(coverage_report.uncovered_spans(segments),
                         [((10, 9), (10, 16)), ((13, 1), (14, 1))])

    def test_function_entries_combine_executed_and_unexecuted_instantiations(self):
        root = Path.cwd().resolve()
        filename = str(root / "example.rs")
        summary = {name: {"count": 2, "covered": 1} for name in ("lines", "functions", "regions")}
        functions = [{"name": name, "filenames": [filename], "count": count,
                      "regions": [[line, 1, line, 8, count, 0, 0, 0]]}
                     for name, count, line in (("generic_u8", 0, 10), ("generic_u16", 4, 10), ("unused", 0, 20))]
        document = {"verification_scope": scope(root, ("example",)),
                    "data": [{"files": [{"filename": filename, "summary": summary, "segments": []}],
                              "functions": functions}]}
        report = coverage_report.render_gaps(document, root)
        self.assertIn("Function entries: 20:1", report)
        self.assertNotIn("Function entries: 10:1", report)
        self.assertIn("Zero-count function-instance regions: 10:1-10:8, 20:1-20:8", report)
        self.assertIn("selected packages only", report)

    def test_summary_only_export_is_rejected_instead_of_claiming_no_gaps(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            run = root / ".agent/tmp/coverage/run-incomplete"
            run.mkdir(parents=True)
            write_json(run / coverage_run.RAW_REPORT, {"data": [{"files": []}]})
            write_json(run / coverage_run.SCOPE, scope(root, ("gui",), workspace=True))
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {root / "crates/gui": "gui"})), \
                 contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(coverage_report.main(["--run-dir", str(run)]), 1)
            self.assertFalse(any((run / name).exists() for name in REPORTS))

    def test_report_rejects_a_scope_that_does_not_match_the_requested_package(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            run = root / ".agent/tmp/coverage/run-wrong-scope"
            run.mkdir(parents=True)
            source = root / "crates/gui/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.touch()
            write_json(run / coverage_run.RAW_REPORT, llvm_document([source]))
            write_json(run / coverage_run.SCOPE, scope(root, ("cpu",)))
            packages = {source.parents[1]: "gui", root / "crates/cpu": "cpu"}
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], packages)), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                code = coverage_report.main(["--run-dir", str(run), "--package", "gui"])
            self.assertEqual(code, 1, output.getvalue())
            self.assertIn("does not match the requested test packages", output.getvalue())
            self.assertFalse(any((run / name).exists() for name in REPORTS))


class CoverageExportTests(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(directory).resolve() / "checkout with spaces żółć"
        self.inputs = self.root / ".agent/tmp/coverage/run-current"
        self.inputs.mkdir(parents=True)
        self.target = self.root / coverage_run.TARGET
        self.target.mkdir()
        self.report = self.inputs / coverage_run.RAW_REPORT
        self.packages = [{"id": "project", "name": "cpu"}, {"id": "harness", "name": "test_runner"}]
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


class RetainedCoverageTests(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(directory).resolve()
        init_repository(self.root)
        (self.root / ".gitignore").write_text("/.agent/tmp/\n", encoding="utf-8")
        self.coverage = self.root / ".agent/tmp/coverage"
        self.coverage.mkdir(parents=True)
        self.source = self.root / "crates/cpu/src/lib.rs"
        self.source.parent.mkdir(parents=True)
        self.source.touch()
        self.enterContext(patch.object(verify, "REPO_ROOT", self.root))
        self.enterContext(patch.object(coverage_report, "__file__",
                                      str(self.root / "tools/verify/coverage_report.py")))
        self.enterContext(patch.object(coverage_report, "workspace_packages",
                                      return_value=([], {self.source.parents[1]: "cpu"})))
        clock = self.enterContext(patch.object(verify, "datetime"))
        clock.now.return_value = datetime(2026, 11, 30, 16, 0, 0)

    def coverage_attempt(self, marker, *, failure=None):
        stages = []
        directories = set()

        def execute(command, overrides, **options):
            run = Path(command[command.index("--run-dir") + 1])
            self.assertEqual(run.parent, self.coverage)
            self.assertTrue(run.is_dir())
            self.assertEqual(options["log_dir"], run)
            directories.add(run)
            if command[1] == coverage_run.SCRIPT:
                stage = command[2]
                stages.append(stage)
                if stage == "test":
                    self.assertEqual(list(run.iterdir()), [])
                    (run / "current.profraw").write_bytes(marker)
                    code = 1 if failure == "test" else 0
                    return code, "fixture test result", 1.0
                self.assertEqual((run / "current.profraw").read_bytes(), marker)
                if failure == "interrupt":
                    raise KeyboardInterrupt
                write_json(run / coverage_run.SCOPE, scope(self.root, ("cpu",), workspace=True))
                write_json(run / coverage_run.RAW_REPORT, llvm_document([self.source]))
                return 0, "fixture export result", 1.0
            self.assertEqual(command[1], "tools/verify/coverage_report.py")
            stages.append("summary")
            if failure == "write":
                (run / "gaps.md").mkdir()
            code = coverage_report.main(command[2:])
            return code, "fixture summary result", 1.0

        _, args = parse_args(["test", "coverage", "workspace"])
        phases = [("Coverage", select_coverage_commands())]
        with patch.object(verify, "execute_command", side_effect=execute), \
             contextlib.redirect_stdout(io.StringIO()) as output:
            code = verify.execute_diagnostic(args, phases, None, time.perf_counter())
        run, = directories
        return code, output.getvalue(), run, stages

    def test_same_timestamp_reports_remain_readable_and_collector_selects_one_run(self):
        for name in REPORTS:
            (self.coverage / name).write_bytes(b"legacy shared report")
        attempts = []
        first_reports = {}
        for marker in (b"first counters", b"second counters"):
            code, output, run, stages = self.coverage_attempt(marker)
            self.assertEqual(code, 0, output)
            self.assertEqual(stages, ["test", "export", "summary"])
            self.assertTrue(run.name.startswith("run-2026-11-30_16-00-00-"), run.name)
            for name in REPORTS:
                self.assertIn(str(run / name), output)
                self.assertTrue((run / name).is_file(), name)
                if not attempts:
                    first_reports[name] = (run / name).read_bytes()
            attempts.append(run)
        first, second = attempts
        self.assertNotEqual(first, second)
        self.assertEqual((first / "current.profraw").read_bytes(), b"first counters")
        self.assertEqual((second / "current.profraw").read_bytes(), b"second counters")
        for name in REPORTS:
            self.assertEqual((first / name).read_bytes(), first_reports[name])
            self.assertEqual((self.coverage / name).read_bytes(), b"legacy shared report")

        destination = self.root / ".agent/task-archives/coverage-fixture/outputs"
        relative = second.relative_to(self.root)
        result = subprocess.run([sys.executable, "-B", str(TOOLS.parent / "artifacts/preserve.py"),
                                 "--worktree", str(self.root), "--destination", str(destination),
                                 "--include", relative.as_posix()],
                                cwd=self.root, capture_output=True, text=True, encoding="utf-8", timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        files = {entry["source"] for entry in json.loads(result.stdout)["files"]}
        self.assertEqual(files, {path.relative_to(self.root).as_posix() for path in second.iterdir()})
        self.assertEqual((destination / relative / "current.profraw").read_bytes(), b"second counters")
        self.assertFalse((destination / first.relative_to(self.root)).exists())

    def test_failed_or_interrupted_steps_keep_inputs_and_earlier_success(self):
        code, output, prior, _ = self.coverage_attempt(b"prior counters")
        self.assertEqual(code, 0, output)
        saved = {path.name: path.read_bytes() for path in prior.iterdir()}
        cases = [("test", 1, "failed", "All ordinary crate tests", ["test"]),
                 ("write", 1, "failed", "Ordinary crate coverage summary", ["test", "export", "summary"]),
                 ("interrupt", 130, "interrupted", "Export ordinary crate coverage", ["test", "export"])]
        attempts = {prior}
        for failure, expected_code, status, name, stages in cases:
            with self.subTest(failure=failure):
                code, output, run, actual_stages = self.coverage_attempt(b"new counters", failure=failure)
                self.assertEqual(code, expected_code, output)
                self.assertEqual(actual_stages, stages)
                self.assertIn(f"Coverage {status} at {name}", output)
                self.assertIn(str(run), output)
                self.assertNotIn("Coverage reports complete", output)
                self.assertEqual((run / "current.profraw").read_bytes(), b"new counters")
                self.assertEqual((run / coverage_run.RAW_REPORT).is_file(), failure == "write")
                self.assertEqual((run / "summary.json").is_file(), failure == "write")
                self.assertFalse((run / "gaps.md").is_file())
                if failure == "write":
                    self.assertIn("Cannot write coverage reports", output)
                self.assertEqual({path.name: path.read_bytes() for path in prior.iterdir()}, saved)
                self.assertNotIn(run, attempts)
                attempts.add(run)
        code, output, retry, _ = self.coverage_attempt(b"retry counters")
        self.assertEqual(code, 0, output)
        self.assertNotIn(retry, attempts)
        self.assertIn(f"Coverage reports complete: {retry}", output)
        self.assertEqual({path.name: path.read_bytes() for path in prior.iterdir()}, saved)


if __name__ == "__main__":
    unittest.main()
