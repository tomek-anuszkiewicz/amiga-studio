"""Failure and boundary contracts for repository source inspection."""
import contextlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "check"))
import check_architecture as architecture


FPS_GAME_SOURCES = tuple(
    "tests/fps/runners/gui/" + name
    for name in ("session.rs", "browser.rs", "focus.rs", "progress.rs", "protocol.rs")
) + ("tests/fps/mixed_load_fps/window.rs", "tests/fps/floppy_fps/window.rs")
FPS_CARGO_TARGETS = (
    ("machine_loop", "example", "mixed_load_fps", "tests/fps/mixed_load_fps/benchmark/native/mixed_load_fps.rs"),
    ("machine_loop", "example", "mixed_load_fps_wasm", "tests/fps/mixed_load_fps/benchmark/browser/mixed_load_fps_wasm.rs"),
    ("gui", "test", "test_game_fps", "tests/fps/runners/gui/tests/test_game_fps.rs"),
    ("machine_loop", "test", "test_mixed_load_fps_loader", "tests/fps/mixed_load_fps/tests/test_mixed_load_fps_loader.rs"),
    ("machine_loop", "test", "test_sample", "tests/fps/floppy_fps/tests/test_sample.rs"),
)
FLOPPY_FPS_EXAMPLE_TARGETS = (
    ("machine_loop", "example", "floppy_fps", "tests/fps/floppy_fps/benchmark/native/windowless.rs"),
    ("machine_loop", "example", "floppy_fps_wasm", "tests/fps/floppy_fps/benchmark/browser/floppy_fps_wasm.rs"),
)
FPS_TEST_MODULES = (
    "tests/fps/runners/gui/tests/test_focus.rs",
    "tests/fps/runners/gui/tests/test_progress.rs",
    "tests/fps/runners/gui/tests/test_window.rs",
)
FPS_RUST_FILES = (*FPS_GAME_SOURCES, *(path for _, _, _, path in FPS_CARGO_TARGETS), *FPS_TEST_MODULES)
UNSELECTED_FPS_RUST_FILES = ("tests/fps/mixed_load_fps/benchmark/host.rs", "tests/fps/runners/gui/unselected.rs")


class ArchitectureContracts(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.write("ROADMAP.md", "")
        (self.root / "crates").mkdir()

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="")
        return path

    def check(self, name, passes, detail=""):
        result = unittest.TestResult()
        with patch.object(architecture, "REPO_ROOT", self.root):
            architecture.ArchitectureChecks(name).run(result)
        self.assertFalse(result.errors, result.errors)
        self.assertEqual(result.wasSuccessful(), passes, result.failures)
        if detail:
            self.assertIn(detail, result.failures[0][1])
        return result.failures[0][1] if result.failures else ""

    def dependency_workspace(self):
        self.write("Cargo.toml", '''[workspace]
resolver = "2"
members = ["crates/agnus", "crates/config", "crates/denise"]
[workspace.dependencies]
foundation = { package = "config", path = "crates/config" }
''')
        for name in ("agnus", "config", "denise"):
            self.write(f"crates/{name}/Cargo.toml", f'''[package]
name = "{name}"
version = "0.1.0"
edition = "2021"
''')
            self.write(f"crates/{name}/src/lib.rs", "")

    def test_workspace_dependency_rules_cover_aliases_kinds_and_inactive_targets(self):
        name = "test_workspace_crate_dependencies_follow_approved_rules"
        self.dependency_workspace()
        manifest = (self.root / "crates/agnus/Cargo.toml").read_text(encoding="utf-8")
        peer = '{ package = "denise", path = "../denise" }'
        optional_peer = '{ package = "denise", path = "../denise", optional = true }'
        rules = {"agnus": {"normal": {"config"}, "dev": {"denise"}}, "config": {}, "denise": {}}
        cases = (
            ("no dependencies", "", True, ""),
            ("inherited alias", "[dependencies]\nfoundation.workspace = true\n", True, ""),
            ("allowed test alias", f"[dev-dependencies]\nvideo = {peer}\n", True, ""),
            ("direct peer", '[dependencies]\ndenise = { path = "../denise" }\n', False, "agnus -> denise (normal"),
            ("renamed peer", f"[dependencies]\nvideo = {peer}\n", False, "agnus -> denise (normal"),
            ("optional peer", f"[dependencies]\nvideo = {optional_peer}\n", False, "agnus -> denise (normal"),
            ("inactive target", '[target.\'cfg(target_arch = "wasm32")\'.dependencies]\n'
             f"video = {peer}\n", False, 'cfg(target_arch = "wasm32")'),
            ("build peer", f"[build-dependencies]\nvideo = {peer}\n", False, "agnus -> denise (build"),
            ("unapproved test use", '[dev-dependencies]\nfoundation.workspace = true\n', False, "agnus -> config (dev"),
        )
        with patch.object(architecture, "APPROVED_CRATE_DEPENDENCIES", rules):
            for label, dependency, passes, detail in cases:
                with self.subTest(case=label):
                    self.write("crates/agnus/Cargo.toml", manifest + dependency)
                    self.check(name, passes, detail)

    def test_new_workspace_crate_requires_explicit_dependency_rules(self):
        name = "test_workspace_crate_dependencies_follow_approved_rules"
        self.dependency_workspace()
        with patch.object(architecture, "APPROVED_CRATE_DEPENDENCIES", {"agnus": {}, "config": {}}):
            self.check(name, False, "denise: No approved dependency rules")

    def test_cargo_metadata_failure_does_not_pass_dependency_check(self):
        self.write("Cargo.toml", "[workspace\n")
        self.check("test_workspace_crate_dependencies_follow_approved_rules", False, "Cargo metadata failed")

    def test_production_floppy_dependencies_preserve_gui_and_emulator_separation(self):
        self.write("Cargo.toml", '''[workspace]
resolver = "2"
members = ["crates/*"]
[workspace.dependencies]
codec = { package = "floppy_image", path = "crates/floppy_image" }
emulator = { package = "machine_loop", path = "crates/machine_loop" }
''')
        manifests = {
            name: f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
            for name in ("config", "debugger", "exchange", "floppy", "floppy_image", "gui", "machine_loop", "save_state")
        }
        for name in manifests:
            self.write(f"crates/{name}/src/lib.rs", "")
        production = {
            "exchange": '[dependencies]\nemulator.workspace = true\n',
            "floppy_image": '[dependencies]\nconfig = { path = "../config" }\n',
            "gui": '[dependencies]\nexchange = { path = "../exchange" }\ncodec.workspace = true\n',
            "machine_loop": '[dependencies]\nfloppy = { path = "../floppy" }\n',
            "save_state": '[dependencies]\nemulator.workspace = true\n',
        }
        development = {
            "floppy_image": '[dev-dependencies]\nemulator.workspace = true\n',
            "machine_loop": '[dev-dependencies]\ncodec.workspace = true\n',
        }
        for name, manifest in manifests.items():
            self.write(f"crates/{name}/Cargo.toml", manifest + production.get(name, "") + development.get(name, ""))
        check = "test_workspace_crate_dependencies_follow_approved_rules"
        self.check(check, True)

        for source, target, declaration, kind in (
            ("machine_loop", "floppy_image", '[target.\'cfg(target_arch = "wasm32")\'.dependencies]\n'
             'codec.workspace = true\n', 'normal, cfg(target_arch = "wasm32")'),
            ("machine_loop", "gui", 'gui = { path = "../gui" }\n', "normal, all targets"),
            ("gui", "machine_loop", 'emulator.workspace = true\n', "normal, all targets"),
            ("exchange", "floppy_image", 'codec.workspace = true\n', "normal, all targets"),
            ("save_state", "floppy_image", 'codec.workspace = true\n', "normal, all targets"),
            ("floppy_image", "floppy", 'floppy = { path = "../floppy" }\n', "normal, all targets"),
            ("debugger", "floppy_image", '[dev-dependencies]\ncodec.workspace = true\n', "dev, all targets"),
        ):
            with self.subTest(source=source, target=target):
                path = f"crates/{source}/Cargo.toml"
                ordinary = manifests[source] + production.get(source, "")
                self.write(path, ordinary + declaration)
                self.check(check, False, f"{source} -> {target} ({kind})")
                self.write(path, ordinary + development.get(source, ""))

    def test_source_line_limit_and_registered_exceptions(self):
        name = "test_file_size_limits"
        self.write("crates/example/src/example.rs", "line\r\n" * 800)
        path = self.write("crates/example/src/lines.rs", "first\r\nlast\r")
        self.assertEqual(architecture.read_lines(path), ["first", "last\r"])
        self.write("crates/example/tests/test_large.rs", "line\n" * 801)
        self.write("crates/cpu/src/dispatch_table.rs", "line\n" * 801)
        self.check(name, True)
        self.write("crates/example/src/example.rs", "line\n" * 801)
        self.check(name, False, "801 lines")

    def test_missing_and_stale_exceptions_fail_without_pruning(self):
        name = "test_no_stale_line_count_exceptions"
        for exception in architecture.LINE_COUNT_EXCEPTIONS:
            self.write("crates/cpu/src/" + exception, "line\n" * 801)
        self.check(name, True)
        path = self.write("crates/cpu/src/add.rs", "line\n" * 800)
        self.check(name, False, "exception is stale")
        path.unlink()
        self.check(name, False, "matches no production file")

    def test_runtime_calls_preserve_comment_handling_and_crate_scope(self):
        name = "test_zero_runtime_panics_or_unwraps"
        self.write("crates/cpu/src/cpu.rs", "// a.unwrap()\n/*\na.expect(\n*/\nvalue(); // b.unwrap()\n")
        self.write("crates/gui/src/gui.rs", "a.unwrap()\n")
        self.check(name, True)
        self.write("crates/cpu/src/cpu.rs", "/*\n*/ a.expect(\n")
        self.check(name, False, "cpu.rs:2")
        self.write("crates/cpu/src/cpu.rs", "a.unwrap()\n")
        self.check(name, False, "cpu.rs:1")

    def test_path_patterns_include_rust_tests(self):
        name = "test_no_external_hardcoded_paths"
        self.write("crates/example/tests/test_paths.rs", "relative/path\n")
        self.check(name, True)
        self.write("crates/example/tests/test_paths.rs", "/home/example\n")
        self.check(name, False, "test_paths.rs:1")

    def test_macros_skip_line_comments_but_cover_all_crates(self):
        name = "test_zero_user_defined_macros"
        self.write("crates/gui/tests/test_example.rs", "// macro_rules!\n")
        self.check(name, True)
        self.write("crates/gui/tests/test_example.rs", "macro_rules! example {}\n")
        self.check(name, False, "test_example.rs:1")

    def test_source_checks_cover_relocated_fps_rust_files(self):
        targets = (*FPS_RUST_FILES, "crates/gui/src/app.rs", "crates/gui/src/host_owner.rs")
        source = 'const PATH: &str = "/home/example";\nmacro_rules! example {}\nfn reset_cold() {}\n'
        for path in (*targets, *UNSELECTED_FPS_RUST_FILES):
            self.write(path, source)

        cases = (
            ("test_no_external_hardcoded_paths", 1, "forbidden external path pattern"),
            ("test_zero_user_defined_macros", 2, "macro_rules!"),
            ("test_zero_backward_compatibility_shims_and_stale_aliases", 3, "forbidden stale/legacy identifier"),
        )
        for name, line, detail in cases:
            with self.subTest(check=name):
                output = self.check(name, False, detail)
                for path in targets:
                    self.assertIn(f"{path}:{line}", output)
                for path in UNSELECTED_FPS_RUST_FILES:
                    self.assertNotIn(path, output)

    def test_relocated_game_sources_keep_production_checks(self):
        production = (*FPS_GAME_SOURCES, "crates/gui/src/app.rs", "crates/gui/src/host_owner.rs")
        test_or_benchmark = (*(path for _, _, _, path in FPS_CARGO_TARGETS), *FPS_TEST_MODULES)
        for path in (*production, *test_or_benchmark, *UNSELECTED_FPS_RUST_FILES):
            self.write(path, "#[test]\n" + "line\n" * 800)
        for name in ("test_file_size_limits", "test_zero_inline_tests_in_crates_src"):
            with self.subTest(check=name):
                output = self.check(name, False)
                for path in production:
                    self.assertIn(path, output)
                for path in (*test_or_benchmark, *UNSELECTED_FPS_RUST_FILES):
                    self.assertNotIn(path, output)

    def test_relocated_tests_count_as_external_test_suites(self):
        for crate, kind, _, path in FPS_CARGO_TARGETS:
            if kind != "test":
                continue
            self.write(f"crates/{crate}/Cargo.toml", "")
            self.write(path, "")
        name = "test_existing_external_test_suites_are_executable"
        output = self.check(name, False)
        for crate, kind, _, path in FPS_CARGO_TARGETS:
            if kind == "test":
                self.assertIn(f"crates/{crate} ->", output)
                self.write(path, "#[test]\nfn test_sample() {}\n")
        self.check(name, True)
        self.check("test_canonical_test_file_naming_convention", True)

    def test_required_fps_cargo_targets_preserve_names_paths_and_test_discovery(self):
        manifests = {}
        targets = (*FPS_CARGO_TARGETS, *FLOPPY_FPS_EXAMPLE_TARGETS)
        for crate, kind, name, path in targets:
            entries = manifests.get(crate, "")
            manifests[crate] = entries + f'[[{kind}]]\nname = "{name}"\npath = "../../{path}"\n'
            self.write(path, "#[test]\nfn test_sample() {}\n" if kind == "test" else "")
        for crate, entries in manifests.items():
            self.write(f"crates/{crate}/Cargo.toml", entries)
        check = "test_required_fps_cargo_targets"
        self.check(check, True)
        for crate, kind, name, path in targets:
            with self.subTest(target=name):
                manifest = f"crates/{crate}/Cargo.toml"
                self.write(manifest, manifests[crate].replace(path, f"crates/{crate}/tests/{name}.rs"))
                self.check(check, False, f"Expected one {kind} '{name}' at {path}")
                self.write(manifest, manifests[crate].replace(f'name = "{name}"', 'name = "renamed"'))
                self.check(check, False, f"Expected one {kind} '{name}' at {path}")
                self.write(manifest, manifests[crate])
                if kind == "test":
                    self.write(path, "")
                    self.check(check, False, f"{path}: At least one executable #[test]")
                    self.write(path, "#[test]\nfn test_sample() {}\n")
        gui_manifest = "crates/gui/Cargo.toml"
        for setting in ('harness = false', 'test = false', 'required-features = ["fps-benchmark"]'):
            with self.subTest(setting=setting):
                self.write(gui_manifest, manifests["gui"] + setting + "\n")
                self.check(check, False, "test_game_fps.rs: Test must run in the default Cargo test harness")
        self.write(gui_manifest, manifests["gui"])
        self.check(check, True)

    def test_module_paths_cover_relocated_fps_rust_files(self):
        self.module_workspace("gui")
        self.write("crates/gui/src/gui.rs",
                   '#[path = "../../../tests/fps/runners/gui/session.rs"]\nmod session;\n')
        for path in (*FPS_RUST_FILES, *UNSELECTED_FPS_RUST_FILES):
            self.write(path, '#[path = "payload_bits.rs"]\nmod wrong;\n')
            self.write(Path(path).with_name("payload_bits.rs"), "")
        name = "test_rust_module_paths"
        output = self.check(name, False)
        for path in FPS_RUST_FILES:
            self.assertIn(f"{path}:2:", output)
            self.write(path, '#[path = "payload_bits.rs"]\nmod payload_bits;\n')
        for path in UNSELECTED_FPS_RUST_FILES:
            self.assertNotIn(path, output)
        self.check(name, True)

    def test_const_handlers_scan_only_cpu_sources(self):
        name = "test_zero_const_generic_handlers"
        self.write("crates/gui/src/gui.rs", "fn example<const N: usize>() {}\n")
        self.write("crates/cpu/src/cpu.rs", "// fn example<const N: usize>() {}\n")
        self.check(name, True)
        self.write("crates/cpu/src/cpu.rs", "fn example<const N: usize>() {}\n")
        self.check(name, False, "cpu.rs:1")

    def test_inlining_preserves_two_line_attribute_window(self):
        name = "test_inlining_guidelines_compliance"
        setters = ("xnzvc", "nzvc", "nz_clear_vc", "z_only", "v_clear_c")
        state = "".join(f"#[inline(always)]\npub fn set_ccr_{setter}() {{}}\n" for setter in setters)
        self.write("crates/cpu/src/state.rs", state)
        self.write("crates/cpu/src/exception.rs", "#[inline(never)]\n// cold\npub fn trigger_example() {}\n")
        self.write("crates/cpu/src/instructions/add.rs", "#[inline(always)]\npub fn add_example() {}\n")
        self.check(name, True)
        self.write("crates/cpu/src/exception.rs", "#[inline(never)]\n// cold\n// too far\npub fn trigger_example() {}\n")
        self.check(name, False, "inline(never)")
        self.write("crates/cpu/src/exception.rs", "")
        self.write("crates/cpu/src/instructions/add.rs", "pub fn add_example() {}\n")
        self.check(name, False, "inline(always)")
        self.write("crates/cpu/src/instructions/add.rs", "")
        self.write("crates/cpu/src/state.rs", state.replace("set_ccr_z_only", "other"))
        self.check(name, False, "Could not find CCR setter")

    def test_instruction_directory_rejects_bundles_other_files_and_subdirectories(self):
        name = "test_flat_instruction_hierarchy_and_zero_subdirectories"
        self.write("crates/cpu/src/instructions/add.rs", "")
        self.check(name, True)
        for relative, detail in (("mul.rs", "Legacy bundled"), ("extra.txt", "Non-Rust"),
                                 ("nested/add.rs", "subdirectories")):
            path = self.write("crates/cpu/src/instructions/" + relative, "")
            self.check(name, False, detail)
            path.unlink()
            if path.parent.name == "nested":
                path.parent.rmdir()

    def test_idle_aliases_and_anonymous_six_line_windows(self):
        name = "test_idle_microstep_naming_and_prohibition_of_anonymous_idle_structs"
        path = "crates/cpu/src/instructions/add.rs"
        self.write(path, "// READ_WORD_FINISH\ncommon::ALU_IDLE\n")
        self.check(name, True)
        self.write(path, "READ_WORD_FINISH\n")
        self.check(name, False, "Uses legacy alias")
        self.write(path, "MicroStep {\nbus_fn: None,\nalu_fn: None,\nbase_clocks: 4,\n}\n")
        self.check(name, False, "common::ALU_IDLE_4CLK")

    def test_root_agents_md_size_limit_measures_utf8_bytes(self):
        name = "test_rule_files_size_limit_and_truncation_safety"
        self.write("AGENTS.md", "a" * 16_385)
        self.check(name, True)
        self.write("AGENTS.md", "a" * 24_576)
        self.check(name, True)
        utf8_at_limit = "a" * 24_574 + "£"
        self.write("AGENTS.md", utf8_at_limit)
        self.check(name, True)
        self.write("AGENTS.md", utf8_at_limit + "a")
        self.check(name, False, "AGENTS.md is 24577 bytes (exceeds 24576 byte ceiling)")

    def test_root_agents_md_size_limit_ignores_other_instruction_files(self):
        self.write("AGENTS.md", "")
        self.write("tools/example/AGENTS.md", "a" * 24_577)
        self.write(".agents/references/egui-best-practices.md", "a" * 24_577)
        self.write(".agents/rules/egui-best-practices.md", "a" * 24_577)
        self.check("test_rule_files_size_limit_and_truncation_safety", True)

    def test_design_links_decode_paths_ignore_external_links_and_keep_minimums(self):
        name = "test_obsidian_design_docs_links_integrity"
        directory = "Obsidian/Amiga/Design/"
        for number in range(25):
            folder = "Application/" if number >= 5 else ""
            link = "../Target%20Note.md#heading" if folder else "Target%20Note.md#heading"
            self.write(directory + folder + f"document{number}.md", f"[link]({link})\n" * 12)
        target = self.write(directory + "Target Note.md", "[external](https://example.com)\n[anchor](#heading)\n")
        self.check(name, True)
        target.unlink()
        self.check(name, False, "Broken link")
        self.write(directory + "Target Note.md", "")
        for path in (self.root / directory).rglob("document*.md"):
            path.write_text("", encoding="utf-8")
        self.check(name, False, "at least 300 links")

    def test_inline_tests_include_nested_sources_but_ignore_external_tests(self):
        name = "test_zero_inline_tests_in_crates_src"
        self.write("crates/example/tests/test_example.rs", "#[test]\n")
        self.write("crates/example/src/nested/example.rs", "// #[test]\n")
        self.check(name, True)
        self.write("crates/example/src/nested/example.rs", "#[cfg(test)]\n")
        self.check(name, False, "example.rs:1")

    def test_compatibility_checks_comments_identifiers_and_root_wrappers(self):
        name = "test_zero_backward_compatibility_shims_and_stale_aliases"
        path = "crates/example/src/example.rs"
        self.write(path, "pub mod micro {\npub use module::*;\n}\n")
        self.check(name, True)
        for text, detail in (("// Legacy Compatibility\n", "compatibility phrase"),
                             ("reset_cold();\n", "stale/legacy identifier"),
                             ("pub mod example {\npub use module::*;\n}\n", "wrapper module")):
            self.write(path, text)
            self.check(name, False, detail)

    def test_dummy_wrapper_check_keeps_the_crate_root_scope(self):
        name = "test_zero_backward_compatibility_shims_and_stale_aliases"
        self.module_workspace("machine_loop")
        manifest = self.root / "crates/machine_loop/Cargo.toml"
        example = "tests/fps/mixed_load_fps/benchmark/native/mixed_load_fps.rs"
        self.write("crates/machine_loop/Cargo.toml", manifest.read_text(encoding="utf-8") + f"""
[[example]]
name = "mixed_load_fps"
path = "../../{example}"
""")
        wrapper = "mod engine {}\npub mod example {\npub use crate::engine::*;\n}\n"
        self.write(example, wrapper + "fn main() {}\n")
        self.check(name, True)

        crate_root = "crates/machine_loop/src/machine_loop.rs"
        self.write(crate_root, wrapper)
        output = self.check(name, False, f"{crate_root}:2 -> Dummy compatibility wrapper module")
        self.assertNotIn(example, output)

    def test_existing_external_tests_need_executable_case(self):
        name = "test_existing_external_test_suites_are_executable"
        self.write("crates/example/Cargo.toml", "")
        self.check(name, True)
        self.write("crates/example/tests/test_example.rs", "")
        self.check(name, False, "At least one executable")
        self.write("crates/example/tests/test_example.rs", "#[test]\nfn test_example() {}\n")
        self.check(name, True)

    def test_named_roots_scan_owned_cargo_tools_and_manifest_paths(self):
        name = "test_named_crate_roots_and_zero_generic_lib_rs"
        self.write("crates/example/Cargo.toml", '[lib]\npath = "src/example.rs"\n')
        self.write("crates/example/src/example.rs", "")
        self.write("tools/vendor/src/lib.rs", "")
        self.check(name, True)
        self.write("tools/vendor/Cargo.toml", "")
        self.check(name, False, "Generic lib.rs")
        (self.root / "tools/vendor/Cargo.toml").unlink()
        self.write("crates/example/Cargo.toml", "[lib]\n")
        self.check(name, False, "Missing [lib] configuration")

    def test_named_roots_allow_harness_packages_but_require_core_libraries(self):
        name = "test_named_crate_roots_and_zero_generic_lib_rs"
        self.write("crates/harness/Cargo.toml", '[package]\nname = "harness"\n')
        self.check(name, False, "Missing expected crate root")
        self.write("crates/harness/tests/test_cpu.rs", "#[test]\nfn test_cpu() {}\n")
        self.check(name, True)
        self.write("crates/harness/Cargo.toml", '[lib]\npath = "missing.rs"\n')
        self.check(name, False, "Missing expected crate root")
        self.write("crates/harness/Cargo.toml", '[package]\nname = "harness"\n')
        self.write("crates/cpu/Cargo.toml", '[package]\nname = "cpu"\n')
        self.write("crates/cpu/tests/test_cpu.rs", "#[test]\nfn test_cpu() {}\n")
        self.check(name, False, "crates/cpu: Missing expected crate root")

    def module_workspace(self, *names):
        members = ", ".join(f'"crates/{name}"' for name in names)
        self.write("Cargo.toml", f'[workspace]\nresolver = "2"\nmembers = [{members}]\n')
        for name in names:
            self.write(f"crates/{name}/Cargo.toml", f"""[package]
name = "{name}"
version = "0.1.0"
edition = "2021"

[lib]
path = "src/{name}.rs"
""")
            self.write(f"crates/{name}/src/{name}.rs", "")

    def test_module_paths_accept_only_actual_ancestors(self):
        name = "test_rust_module_paths"
        self.module_workspace("agnus", "paula")
        self.write("crates/agnus/src/agnus.rs", 'mod blitter;\nmod sibling;\n'
                   '#[path = "agnus_line.rs"]\nmod line;\n')
        line = '#[path = "blitter_line.rs"]\n#[allow(dead_code)]\npub(crate) mod line;\n'
        self.write("crates/agnus/src/blitter.rs", line)
        self.write("crates/agnus/src/blitter_line.rs", "")
        self.write("crates/agnus/src/agnus_line.rs", "")
        self.write("crates/agnus/src/sibling.rs", "")

        self.write("crates/paula/src/paula.rs", "mod audio;\n")
        self.write("crates/paula/src/audio.rs", '#[path = "audio_output.rs"]\nmod output;\n')
        self.write("crates/paula/src/audio_output.rs", '#[path = "audio_tables.rs"]\nmod tables;\n')
        self.write("crates/paula/src/audio_tables.rs", "")
        self.check(name, True)

        self.write("crates/agnus/src/blitter.rs", "")
        self.write("crates/agnus/src/sibling.rs", line)
        output = self.check(name, False)
        self.assertEqual([line for line in output.splitlines() if line.startswith("crates/")], [
            """crates/agnus/src/sibling.rs:3: "blitter_line.rs" declares 'line', expected 'blitter_line'""",
        ])

        self.write("crates/agnus/src/sibling.rs", "")
        self.write("crates/paula/src/audio_output.rs", '#[path = "audio_output_tables.rs"]\nmod tables;\n')
        self.write("crates/paula/src/audio_output_tables.rs", "")
        output = self.check(name, False)
        self.assertEqual([line for line in output.splitlines() if line.startswith("crates/")], [
            """crates/paula/src/audio_output.rs:2: "audio_output_tables.rs" declares 'tables', expected 'output_tables'""",
        ])

    def test_module_paths_report_filename_based_names(self):
        name = "test_rust_module_paths"
        self.module_workspace("agnus", "machine_loop", "cpu_tests")
        self.write("crates/agnus/src/agnus.rs", "mod blitter;\n")
        self.write("crates/agnus/src/blitter_control.rs", "")
        self.write("crates/machine_loop/tests/test_audio_spectrum.rs",
                   '#[path = "audio_spectrum/attachment.rs"]\nmod attachment;\n')
        self.write("crates/machine_loop/tests/audio_spectrum/attachment.rs", "")
        self.write("crates/machine_loop/tests/programs/display/mixed_load_fps/host.rs", "")
        self.write("benchmarks/m68k/runner.rs", "")
        manifest = self.root / "crates/cpu_tests/Cargo.toml"
        self.write("crates/cpu_tests/Cargo.toml", manifest.read_text(encoding="utf-8") + """
[[bench]]
name = "bench_instructions"
path = "benches/bench_instructions/cli.rs"
""")
        cases = (
            ("crates/agnus/src/blitter.rs", "blitter_control.rs", "registers", "control"),
            ("crates/machine_loop/examples/mixed_load_fps.rs", "../tests/programs/display/mixed_load_fps/host.rs",
             "scene", "host"),
            ("crates/cpu_tests/benches/bench_instructions/cli.rs", "../../../../benchmarks/m68k/runner.rs",
             "asm_runner", "runner"),
        )
        for file, target, declared, _ in cases:
            self.write(file, f'#[path = "{target}"]\nmod {declared};\n')
        bench_directory = "crates/cpu_tests/benches/bench_instructions/"
        bench_cli = bench_directory + "cli.rs"
        bench_source = (self.root / bench_cli).read_text(encoding="utf-8")
        self.write(bench_cli, bench_source + '#[path = "bench_instructions_inventory.rs"]\nmod inventory;\n')
        self.write(bench_directory + "bench_instructions_inventory.rs", "")

        output = self.check(name, False)
        self.assertEqual([line for line in output.splitlines() if line.startswith("crates/")], [
            """crates/agnus/src/blitter.rs:2: "blitter_control.rs" declares 'registers', expected 'control'""",
            """crates/cpu_tests/benches/bench_instructions/cli.rs:2: "../../../../benchmarks/m68k/runner.rs" """
            "declares 'asm_runner', expected 'runner'",
            """crates/machine_loop/examples/mixed_load_fps.rs:2: "../tests/programs/display/mixed_load_fps/host.rs" """
            "declares 'scene', expected 'host'",
        ])
        for file, _, declared, expected in cases:
            source = (self.root / file).read_text(encoding="utf-8")
            self.write(file, source.replace(f"mod {declared};", f"mod {expected};"))
        self.check(name, True)

    def test_module_paths_skip_declarations_without_a_direct_file_path(self):
        self.module_workspace("agnus")
        self.write("crates/agnus/src/agnus.rs", """mod ordinary;
#[path = "legacy/mod.rs"]
mod legacy_name;
#[cfg_attr(any(), path = "conditional.rs")]
mod conditional_name;
/* /* nested */ #[path = "comment.rs"] mod fake; */
const TEXT: &str = r#"#[path = "string.rs"] mod fake;"#;
mod wrapper {
    #[path =
        "wrapper_actual.rs"]
    #[allow(dead_code)]
    pub(super) mod wrong;
}
""")
        self.write("crates/agnus/src/ordinary.rs", "")
        self.write("crates/agnus/src/legacy/mod.rs", "")
        self.write("crates/agnus/src/conditional_name.rs", "")
        self.write("crates/agnus/src/wrapper/wrapper_actual.rs", "")
        output = self.check("test_rust_module_paths", False)
        self.assertEqual([line for line in output.splitlines() if line.startswith("crates/")], [
            """crates/agnus/src/agnus.rs:12: "wrapper_actual.rs" declares 'wrong', expected 'actual'""",
        ])

    def test_test_file_names_apply_only_to_direct_rust_files(self):
        name = "test_canonical_test_file_naming_convention"
        self.write("crates/example/Cargo.toml", "")
        self.write("crates/example/tests/common/mod.rs", "")
        self.write("crates/example/tests/test_example.rs", "")
        self.check(name, True)
        self.write("crates/example/tests/example.rs", "")
        self.check(name, False, "test_ prefix")

    def test_modular_parity_keeps_all_required_files(self):
        name = "test_multi_module_crate_test_parity"
        for crate, files in architecture.REQUIRED_MULTI_MODULE_TESTS.items():
            for file in files:
                self.write(f"crates/{crate}/tests/{file}", "")
        self.check(name, True)
        (self.root / "crates/disassembler/tests/test_ea.rs").unlink()
        self.check(name, False, "crates/disassembler/tests/test_ea.rs")

    def test_filter_is_a_literal_substring_and_extra_arguments_fail(self):
        with patch.object(architecture, "REPO_ROOT", self.root), contextlib.redirect_stderr(io.StringIO()) as output:
            self.assertEqual(architecture.main(["zero_const"]), 0)
            self.assertIn("Ran 1 test", output.getvalue())
            output.seek(0)
            output.truncate()
            self.assertEqual(architecture.main(["*zero_const*"]), 0)
            self.assertIn("Ran 0 tests", output.getvalue())
            self.assertEqual(architecture.main(["one", "two"]), 2)


if __name__ == "__main__":
    unittest.main()
