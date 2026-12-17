"""Check command selection for the verifier's public routes."""

import contextlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import commands as selection
from cli import parse_args
from commands import select_phases
from verification_profile_fixtures import (
    FPS_COMMAND, NATIVE_CASES, PYTHON_GROUPS,
    coverage_inventory, milestone_inventory, selected,
)


class SelectionTests(unittest.TestCase):
    def test_focused_rust_preserves_suite_and_case_without_completion(self):
        commands = selected('test rust crate cpu_tests suite test_singlestep case test_sub')
        self.assertEqual(len(commands), 1)
        self.assertEqual(commands[0][1], [sys.executable, 'tools/verify/run_singlestep.py', '--profile', 'test', '--case', 'test_sub'])
        self.assertEqual(commands[0][2], {})

    def test_focused_singlestep_keeps_the_group_selector_when_forwarding_tool_options(self):
        command, = selected('test rust crate cpu_tests suite test_singlestep case test_add_b '
                            '--exact -- --release -- --nocapture')
        self.assertEqual(command, ('Focused SingleStepTests',
                                  [sys.executable, 'tools/verify/run_singlestep.py', '--profile', 'test',
                                   '--case', 'test_add_b', '--exact', '--', '--release', '--', '--nocapture'], {}))

    def test_exact_selection_targets_one_named_rust_test_or_singlestep_group(self):
        rust = selected('test rust crate cpu suite test_add case test_add_b --exact')
        self.assertEqual(rust[0][1][-2:], ['test_add_b', '--exact'])
        silicon = selected('test runner singlestep case test_add_b full --exact')
        self.assertEqual(silicon[0][1][-3:], ['--case', 'test_add_b', '--exact'])
        self.assertEqual(silicon[0][2], {})

    def test_exact_without_supported_case_is_rejected(self):
        for sentence in ('test rust unit --exact', 'test rust crate cpu --exact', 'test rust crate cpu case test_add_b --exact', 'test python directory tools/verify/tests case test_cli --exact', 'test runner standard --exact', 'test runner singlestep --exact', 'commit --exact'):
            with self.subTest(sentence=sentence), self.assertRaises(ValueError):
                selected(sentence)

    def test_performance_reuse_requires_performance_only_and_a_results_directory(self):
        for options, message in (
            (["--reuse-performance", "prior.json"], "requires commit --performance-only"),
            (["--ordinary-only", "--results-dir", "results", "--reuse-performance", "prior.json"],
             "requires commit --performance-only"),
            (["--performance-only", "--reuse-performance", "prior.json"], "require --results-dir"),
        ):
            with (self.subTest(options=options), contextlib.redirect_stderr(io.StringIO()) as errors,
                  self.assertRaises(SystemExit) as exit):
                parse_args(["commit", *options])
            self.assertEqual(exit.exception.code, 2)
            self.assertIn(message, errors.getvalue())
        _, args = parse_args(["commit", "--performance-only", "--reuse-performance", "prior.json",
                              "--results-dir", "shared results"])
        self.assertTrue(args.performance_only)
        self.assertEqual(args.results_dir, "shared results")
        self.assertEqual(args.reuse_performance, "prior.json")

    def test_cpu_tests_build_compiles_test_and_benchmark_targets_without_execution(self):
        commands = selected('runner build')
        self.assertEqual(len(commands), 1)
        self.assertEqual(commands[0][1], ['cargo', 'nextest', 'list', '--list-type', 'binaries-only',
                                          '--config-file', '.config/nextest.toml',
                                          '--release', '-p', 'cpu_tests', '--tests', '--benches'])

    def test_python_selection_preserves_directory_file_and_case(self):
        suites = PYTHON_GROUPS
        repo = Path(__file__).resolve().parents[3]
        batch = selected('test python')
        self.assertEqual([name for name, _, _ in batch], [name for name, _ in suites])
        for (name, directory), automatic in zip(suites, batch, strict=True):
            for target in (directory, str(repo / directory)):
                with self.subTest(name=name, target=target):
                    if name == 'Book review contracts':
                        runner = [sys.executable, 'tools/bootstrap/book-to-markdown/run_tests.py']
                    else:
                        runner = [sys.executable, 'tools/verify/run_tests.py', '-s', target, '-q']
                    focused, = selected(['test', 'python', 'directory', target,
                                         'file', 'test_*.py', 'case', 'trial'])
                    self.assertEqual(focused, ('Python contracts', [*runner, '-p', 'test_*.py', '-k', 'trial'], {}))
                    if target == directory:
                        self.assertEqual(automatic, (name, runner, {}))

        defaults = {name: command for name, command, _ in selected('test python changed', ['tools/verify/run_tests.py'])}
        self.assertEqual(defaults['Verification CLI contracts'], [sys.executable, 'tools/verify/run_tests.py', '-s', 'tools/verify/tests', '-q'])
        self.assertEqual(set(defaults), {'Verification CLI contracts', 'Workflow capture contracts'})
        capture = 'Workflow capture contracts'
        runner = [sys.executable, 'tools/verify/run_tests.py', '-s', 'tools/telemetry/tests', '-q']
        self.assertEqual(defaults[capture], runner)

    def test_focused_python_keeps_unregistered_directories_on_standard_discovery(self):
        with tempfile.TemporaryDirectory(prefix='unregistered python suite ') as directory:
            command, = selected(['test', 'python', 'directory', directory,
                                 'file', 'test_sample.py', 'case', 'test_sample'])
            self.assertEqual(command, ('Python contracts', [sys.executable, 'tools/test_launchers/run_python_unit_tests.py',
                              'discover', '-s', directory, '-q', '-p', 'test_sample.py', '-k', 'test_sample'], {}))

    def test_default_python_selection_skips_unrelated_changes(self):
        for changes in ([], ['crates/cpu/src/state.rs'], ['docs/testing.md'], ['tools/bootstrap/conversion-old/client.py']):
            self.assertEqual(selected('test python changed', changes), [])

    def test_default_python_selection_covers_owned_code_and_shared_dependencies(self):
        parallel_suites = {'Verification CLI contracts', 'Workflow capture contracts'}
        cases = (('tools/bootstrap/ensure_qdrant.ps1', {'Bootstrap contracts'}), ('tools/bootstrap/bootstrap_graphify.ps1', {'Bootstrap contracts'}), ('tools/graphify/refresh.py', {'Graphify contracts'}), ('tools/graphify/query.py', {'Graphify contracts'}), ('tools/graphify/read.py', {'Graphify contracts'}), ('tools/graphify/tests/test_refresh_graph_inputs.py', {'Graphify contracts'}), ('tools/bootstrap/tests/test_bootstrap_contract.py', {'Bootstrap contracts'}), ('tools/bootstrap/html-to-markdown/pipeline.py', {'Conversion contracts', 'HTML conversion contracts'}), ('tools/bootstrap/conversion/client.py', {'Conversion contracts', 'HTML conversion contracts', 'PDF conversion contracts', 'Book review contracts'}), ('tools/bootstrap/pdf-to-markdown/pipeline.py', {'Conversion contracts', 'PDF conversion contracts', 'Book review contracts'}), ('tools/bootstrap/book-to-markdown/review/model.py', {'Book review contracts'}), ('tools/amiga-rag-mcp-server/server.py', {'RAG MCP contracts'}), ('.codex/config.toml', {'RAG MCP contracts'}), ('tools/artifacts/report_artifact_disk_usage.py', {'Artifact report contracts'}), ('tools/artifacts/tests/test_report_artifact_disk_usage.py', {'Artifact report contracts'}), ('tools/telemetry/records.py', {'Workflow capture contracts'}), ('tools/telemetry/tests/test_records.py', {'Workflow capture contracts'}), ('tools/verify/tests/git_fixtures.py', parallel_suites | {'Application and repository contracts'}), ('tools/artifacts/verification_case_report.py', parallel_suites | {'Artifact report contracts', 'Test launcher contracts'}),
                 ('tools/verify/tests/fixtures/repositories.zip',
                  {'Verification CLI contracts', 'Application and repository contracts'}),
                 ('tools/repository.py', parallel_suites | {'Application and repository contracts'}),
                 ('tools/verify/commands.py', {'Verification CLI contracts'}),
                 ('tools/web.py', {'Verification CLI contracts', 'Application and repository contracts',
                                   'FPS contracts'}))
        for path, expected in cases:
            with self.subTest(path=path):
                self.assertEqual({item[0] for item in selected('test python changed', [path])}, expected)

    def test_changed_python_selects_contracts_at_their_new_locations(self):
        for path, suites in (
            ('tools/verify/verify.py', ('Verification CLI contracts',)),
            ('tools/verify/tests/coverage_fixtures.py', ('Artifact report contracts', 'Verification CLI contracts')),
            ('tests/media/test_floppy_copy_media.py', ('Floppy media contracts',)),
            ('tests/e2e/vigilante/test_vigilante_checkpoint_validation.py', ('Vigilante checkpoint contracts', 'Floppy media contracts')),
            ('tests/e2e/vigilante/test_vigilante_title_and_ram.py', ('Vigilante checkpoint contracts', 'Floppy media contracts')),
            ('tests/e2e/floppy_copy_media.py', ('Vigilante checkpoint contracts', 'Floppy media contracts')),
            ('tests/apps/manifest.json', ('Verification CLI contracts', 'Vigilante checkpoint contracts',
                                          'Floppy media contracts')),
            ('tests/kickstarts/kickstart_copy.py', ('Kickstart copy contracts', 'Vigilante checkpoint contracts',
                                                    'Floppy media contracts')),
            ('tests/kickstarts/rom_checksum_fixture.py', ('Worktree contracts', 'Kickstart copy contracts',
                                                        'Vigilante checkpoint contracts', 'Floppy media contracts')),
            ('tests/fps/mixed_load_fps/native/engine.py', ('FPS contracts',)),
            ('tests/fps/mixed_load_fps/suite.py', ('FPS contracts',)),
            ('tools/skills/check_roadmap.py', ('Verification CLI contracts', 'Roadmap checker contracts')),
            ('tools/verify/audit_semantic_sync.py', ('Verification CLI contracts',)),
            ('tools/scripts/audit_vault.py', ('Verification CLI contracts', 'Design vault contracts')),
            ('tools/worktree/test/test_worktree.py', ('Worktree contracts',)),
            ('tools/tests/test_repository.py', ('Application and repository contracts',)),
            ('tools/tests/test_app.py', ('Application and repository contracts',)),
            ('tools/tests/test_web.py', ('Application and repository contracts',)),
            ('tests/browser_demo/library/Disk Patrol/game.json', ('Application and repository contracts',)),
        ):
            with self.subTest(path=path):
                self.assertEqual(tuple(name for name, _, _ in selected('test python changed', [path])), suites)

    def test_default_python_selects_consumers_of_root_ignore_rules(self):
        changes = ['.gitignore']
        consumers = {'Verification CLI contracts', 'Workflow capture contracts',
                     'Application and repository contracts'}
        self.assertEqual({name for name, _, _ in selected('test python changed', changes)}, consumers)

    def test_full_group_selection_has_no_vector_count_override(self):
        default, = selected('test cpu singlestep case test_add_b')
        explicit, = selected('test cpu singlestep case test_add_b full')
        self.assertEqual(default, explicit)
        self.assertEqual(default[2], {})
        self.assertEqual(default[1][-1], 'test_add_b')

    def test_commit_selects_one_full_singlestep_even_for_cpu_changes(self):
        for changes in ([], ['crates/cpu/src/cpu.rs'], ['Cargo.toml'], ['crates/cpu/tests/test_cpu_bus_cycles.rs'], ['docs/testing.md']):
            commands = selected('commit', changes)
            full, = (job for job in commands if 'tools/verify/run_singlestep.py' in job[1])
            self.assertEqual(full[0], 'Full SingleStepTests')
            self.assertEqual(full[2], {})

    def test_commit_checks_obsidian_frontmatter_without_git_change_selection(self):
        for changes in ([], ['tools/verify/commands.py']):
            commands = selected('commit', changes)
            self.assertTrue(any((item[1][-1] == 'tools/verify/check/check_obsidian_frontmatter.py' for item in commands)))

    def test_commit_always_builds_the_browser_application_and_checks_floppy_public_apis(self):
        web = [
            ('WebAssembly build', [sys.executable, 'tools/app.py', 'browser', 'build'], {}),
            ('Floppy media public API', [sys.executable, 'tools/verify/check/check_floppy_image_api.py'], {}),
        ]
        self.assertEqual(selected('check web'), web)
        self.assertEqual(selected('check architecture'), [
            ('Architecture Rules', [sys.executable, 'tools/verify/check/check_architecture.py'], {}),
        ])
        for command in ('commit', 'commit --no-coverage'):
            for changes in ([], ['docs/testing.md'], ['crates/gui/src/app.rs'], ['Cargo.toml'], ['tools/web.py']):
                with self.subTest(command=command, changes=changes):
                    commands = selected(command, changes)
                    self.assertEqual([item for item in commands if item[0] in {job[0] for job in web}], web)
        for item in web:
            self.assertIn(item, selected('check all'))

    def test_standard_harness_keeps_explicit_ordinary_targets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            tests = root / 'crates/cpu_tests/tests'
            tests.mkdir(parents=True)
            for target in ('test_singlestep', 'test_reports'):
                (tests / f'{target}.rs').touch()
            with patch.object(selection, 'REPO_ROOT', root):
                commands = selection.harness_commands(['standard'])
            self.assertEqual(commands[0][1], ['cargo', 'nextest', 'run', '--profile', 'default', '--retries', '0',
                                              '--no-tests', 'fail', '--config-file', '.config/nextest.toml',
                                              '--no-fail-fast', '-p', 'cpu_tests', '--test', 'test_reports'])

    def test_explicit_full_vector_selectors_are_equivalent(self):
        explicit, = selected('test runner singlestep full')
        self.assertEqual(explicit[2], {})
        self.assertEqual(selected('test runner silicon')[0][1:], explicit[1:])

    def test_diagnostic_tiers_preserve_stock_cargo_package_order(self):
        scopes = (
            ('unit', 'Tier 1 ordinary crate tests', (
                'agnus', 'cia', 'config', 'denise', 'disassembler', 'floppy', 'frame_builder',
                'game_ports', 'keyboard', 'cpu', 'paula', 'physical_memory', 'rtc')),
            ('integration', 'Tier 2 integration tests', ('memory_bus', 'machine_loop', 'debugger', 'gui')),
        )
        expected = []
        for tier, label, packages in scopes:
            selectors = [arg for package in packages for arg in ('-p', package)]
            pair = [
                (label, ['cargo', 'nextest', 'run', '--profile', 'default', '--retries', '0',
                         '--no-tests', 'pass', '--config-file', '.config/nextest.toml', *selectors], {}),
                (f'{label} doctests', ['cargo', 'test', '--doc', *selectors], {}),
            ]
            self.assertEqual(selected(f'test rust {tier}'), pair)
            expected.extend(pair)
        for sentence in ('test rust', 'test rust all'):
            self.assertEqual(selected(sentence), expected)

    def test_focused_native_only_flags_keep_cargo_semantics(self):
        for options in ('-- --benches', '-- --bench custom', '-- --all-targets', '-- -- --format pretty'):
            with self.subTest(options=options):
                command, = selected(f'test rust crate cpu {options}')
                self.assertEqual(command[1], ['cargo', 'test', '-p', 'cpu', *options.split()[1:]])

    def test_legacy_mixed_load_fps_uses_the_shared_check_route(self):
        for group in ('all', 'engine', 'game'):
            with self.subTest(group=group):
                command, = selected(f'test fps mixed_load_fps {group}')
                self.assertEqual(command[1], [*FPS_COMMAND, 'mixed_load_fps', '-' if group == 'all' else group, 'both'])
        with self.assertRaisesRegex(ValueError, '--exact requires a focused Rust or SingleStep case'):
            selected('test fps mixed_load_fps all --exact')

    def test_milestone_retains_separate_scope(self):
        for host in ('linux', 'win32'):
            with self.subTest(host=host), patch.object(sys, 'platform', host):
                expected = [(name, command, {}) for _, name, command in milestone_inventory()]
                for changes in ([], ['crates/cpu/src/cpu.rs'], ['docs/testing.md'],
                                ['tools/bootstrap/conversion/client.py']):
                    self.assertEqual(selected('milestone', changes), expected)

    def test_legacy_native_floppy_selection_uses_the_shared_check_route(self):
        for form, selector in (('floppy_fps all', '-'), ('FL-FPS-13 engine --platform native', 'FL-FPS-13')):
            command, = selected(f'test fps {form}')
            self.assertEqual(command[1], [*FPS_COMMAND, 'floppy_fps', selector, 'native'])

    def test_slow_native_cases_are_outside_routine_and_fast_selectors(self):
        with patch.object(sys, 'platform', 'win32'):
            for profile in ('commit', 'test rust all', 'test rust workspace',
                            'test rust crate gui', 'test runner standard'):
                with self.subTest(profile=profile):
                    commands = selected(profile)
                    self.assertTrue(commands)
                    for _, command, _ in commands:
                        for _, target, case in NATIVE_CASES:
                            self.assertNotIn(target, command)
                            self.assertNotIn(case, command)
                        self.assertNotIn('vigilante_capture', command)
                        self.assertNotIn('native-app-tests', command)
                        self.assertNotIn('--ignored', command)

    def test_development_coverage_reuses_pipeline_without_completion_gates(self):
        for platform in ('linux', 'win32'):
            for sentence, package in (('test coverage crate cpu', 'cpu'), ('test coverage workspace', None)):
                with self.subTest(platform=platform, sentence=sentence), patch.object(sys, 'platform', platform):
                    self.assertEqual(selected(sentence), [(name, command, {})
                                                          for _, name, command in coverage_inventory(package)])

    def test_coverage_rejects_unknown_packages_harness_and_partial_test_filters(self):
        for sentence in ('test coverage crate unknown_package', 'test coverage crate cpu_tests', 'test coverage crate cpu suite test_add', 'test coverage workspace --exact'):
            with self.subTest(sentence=sentence), self.assertRaises(ValueError):
                selected(sentence)

    def test_focused_architecture_filter_does_not_select_other_checks(self):
        commands = selected('check architecture case test_file_size_limits')
        self.assertEqual(len(commands), 1)
        self.assertEqual(commands[0][1][:-1], [sys.executable, 'tools/verify/check/check_architecture.py'])
        self.assertEqual(commands[0][1][-1], 'test_file_size_limits')

    def test_explicit_language_and_all_keep_the_scanner(self):
        scanner = [sys.executable, 'tools/verify/check/check_english.py']
        plain = ('Strict English Policy', scanner, {})
        self.assertEqual(selected('check english'), [plain])
        self.assertEqual(selected('check english files docs/testing.md AGENTS.md'), [('Strict English Policy', scanner + ['--', 'docs/testing.md', 'AGENTS.md'], {})])
        self.assertEqual(selected(['check', 'english', 'files', '--', '--removals']),
                         [('Strict English Policy', scanner + ['--', '--removals'], {})])
        proposal = '.agent/tmp/removal proposal.json'
        self.assertEqual(selected(['check', 'english', 'removals', proposal]),
                         [('Strict English Policy', scanner + ['--removals', proposal], {})])
        all_checks = selected('check all')
        self.assertEqual([name for name, _, _ in all_checks], ['Strict English Policy', 'Obsidian Frontmatter', 'Formatting', 'Clippy Invariants', 'WebAssembly build', 'Floppy media public API', 'Architecture Rules', 'Hardware Quality', 'Code Quality'])
        self.assertEqual([command for _, command, _ in all_checks if scanner[1] in command], [scanner])

    def test_settings_can_follow_subcommands_without_eating_runner_arguments(self):
        _, args = parse_args(['runner', 'bench', '--log-level', 'full', '--plan', 'case', 'add/add_w_d1_d0'])
        self.assertTrue(args.plan)
        self.assertEqual(args.log_level, 'full')
        command = select_phases(args, set())[0][1][0][1]
        self.assertEqual(command[1:3], ['tools/verify/cpu_performance_tests.py', 'measure'])
        self.assertEqual(command[-2:], ['case', 'add/add_w_d1_d0'])

    def test_benchmark_selects_cpu_performance_tests(self):
        self.assertEqual(selected('runner bench case add/add_w_d1_d0')[0][1][1:], ['tools/verify/cpu_performance_tests.py', 'measure', 'case', 'add/add_w_d1_d0'])
        self.assertEqual(selected('runner analyze full_run')[0][1][1:], ['tools/verify/cpu_performance_tests.py', 'analyze', 'full_run'])
        self.assertEqual(selected('runner bench cases selected.txt')[0][1][1:], ['tools/verify/cpu_performance_tests.py', 'measure', 'cases', 'selected.txt'])
        self.assertEqual(selected('runner refresh filtered_run')[0][1][1:], ['tools/verify/cpu_performance_tests.py', 'refresh', 'filtered_run'])

    def test_gui_keeps_its_separate_native_options(self):
        self.assertEqual(selected('runner gui -- --frames 10')[0][1][-2:], ['--frames', '10'])

    def test_invalid_sentences_are_rejected(self):
        for sentence in ('test rust suite missing', 'test rust crate cpu crate gui', 'test python directory missing', 'test runner dma', 'test runner harness', 'test runner dma sample 50', 'test runner singlestep sample 0', 'test runner singlestep sample 50 full', 'check english case name', 'runner bench -- --quick', 'runner bench measure retry', 'runner bench duration-ms 0', 'runner bench series 0', 'runner bench case add/add_w_d1_d0 mnemonic ADD', 'runner bench measure filter ADD', 'runner bench measure unroll 500', 'runner bench measure passes 9', 'runner bench measure output reports', 'runner bench measure pin off', 'runner bench unroll'):
            with self.subTest(sentence=sentence), self.assertRaises(ValueError):
                selected(sentence)
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            parse_args(['milestone', 'dma'])

    def test_removals_requires_exactly_one_proposal_path(self):
        for extra in ([], [' '], ['proposal.json', 'other.json']):
            with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, 'removals PATH'):
                selected(['check', 'english', 'removals', *extra])

    def test_selection_tests_tool_code_but_skips_vocabulary_docs_and_generated_data(self):
        routes = {
            "tools/verify/verify.py": True,
            "tools/verify/check/check_english.json": True,
            "tools/web.py": True,
            "tools/verify/check/english_words/software.txt": False,
            "crates/cpu/src/cpu.rs": False,
            "tools/verify/README.md": False,
            "tests/test-runtime-report.md": False,
            ".agent/tmp/verification/diagnostics/attempt/test-runtime-report.md": False,
            "tools/worktree/worktree.ps1": True,
            "tools/graphify_query.py": True,
            "tools/scripts/audit_vault.py": True,
        }
        for path, expected in routes.items():
            with self.subTest(path=path):
                names = {name for name, _, _ in selection.python_commands(changes={path})}
                self.assertEqual("Verification CLI contracts" in names, expected)

    def test_bench_fps_and_test_fps_select_the_same_jobs(self):
        results = Path("fps-diagnostic-results")
        for words in (
            ["mixed_load_fps", "engine"],
            ["floppy_fps", "game", "--platform", "browser"],
            ["FL-FPS-13", "engine", "--platform", "native"],
            ["all", "all", "--platform", "all"],
        ):
            with self.subTest(words=words):
                _, bench = parse_args(["runner", "bench", "fps", *words, "--plan"])
                _, test = parse_args(["test", "fps", *words, "--plan"])
                self.assertEqual(select_phases(bench, results_dir=results),
                                 select_phases(test, results_dir=results))


if __name__ == "__main__":
    unittest.main()
