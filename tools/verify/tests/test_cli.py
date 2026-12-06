"""Behavioral contracts for focused selection and completion verification."""
from concurrent.futures import ThreadPoolExecutor
import contextlib
from hashlib import sha256
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from git_fixtures import restore_repository
from kickstart_fixtures import ALTERED_ROM, MATCHING_ROM, ROM_PATH, write_manifest
from verifier_fixtures import copy_verifier_cli
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from cli import parse_args
from commands import select_phases
import verify
import commands as selection
import execution
from fps.mixed_load_fps import suite as fps
from repository import git
from timing_report import REPORT_NAME
import timing_report
from test_case_report import ignore_archive


MILESTONE_PYTHON_GROUPS = (
    ('Bootstrap contracts', 'tools/bootstrap/tests'),
    ('Graphify contracts', 'tools/graphify/tests'),
    ('Conversion contracts', 'tools/bootstrap/conversion/tests'),
    ('HTML conversion contracts', 'tools/bootstrap/html-to-markdown/tests'),
    ('PDF conversion contracts', 'tools/bootstrap/pdf-to-markdown/tests'),
    ('Book review contracts', 'tools/bootstrap/book-to-markdown/tests'),
    ('RAG MCP contracts', 'tools/amiga-rag-mcp-server/tests'),
)
COMMIT_PYTHON_GROUPS = (
    ('Artifact report contracts', 'tools/artifacts/tests'),
    ('Verification CLI contracts', 'tools/verify/tests'),
    ('Workflow capture contracts', 'tools/telemetry/tests'),
)
PYTHON_GROUPS = (*MILESTONE_PYTHON_GROUPS, *COMMIT_PYTHON_GROUPS)
FULL_SINGLESTEP_GROUP = 'Full SingleStepTests'
FULL_SINGLESTEP_ENV = {'SINGLESTEP_FULL': '1', 'SINGLESTEP_LIMIT': 'all'}
FPS_GROUP = 'Mixed Load FPS'
FPS_COMMAND = [sys.executable, 'tools/verify/verify.py', '--_mixed-load-fps']
ENGINE_FPS_GROUP = f'{FPS_GROUP} (engine)'
ENGINE_FPS_COMMAND = [*FPS_COMMAND, 'engine']
GAME_FPS_GROUP = f'{FPS_GROUP} (game)'
GAME_FPS_COMMAND = [*FPS_COMMAND, 'game']
FLOPPY_FPS_COMMAND = [sys.executable, 'tools/verify/verify.py', '--_floppy-fps']
COMMIT_FLOPPY_GROUP = 'Floppy FPS (commit)'
MILESTONE_FLOPPY_GROUP = 'Floppy FPS (milestone)'
COMPONENT_PERFORMANCE_GROUP = 'Component performance'
COMPONENT_PERFORMANCE_COMMAND = [sys.executable, 'tools/verify/component_performance_gate.py',
                                 '--reference', 'benchmarks/component_performance_reference.json',
                                 '--case', 'cpu/rle_roundtrip']
WEB_BUILD_GROUP = 'WebAssembly build'
WEB_BUILD_COMMAND = [sys.executable, 'tools/web.py', 'build']
BROWSER_OBSERVATION_BUILD = 'Browser observation build'
BROWSER_OBSERVATION_COMMAND = [sys.executable, 'crates/gui/tests/browser_test_support.py', 'build']
BROWSER_COMMANDS = (
    ('Browser disk write-back', [sys.executable, 'crates/gui/tests/browser_disk_write_back.py']),
    ('Browser worker runtime', [sys.executable, 'crates/gui/tests/browser_worker_runtime.py']),
)
DESKTOP_CASES = (
    ('APP-01 Workbench', 'test_desktop_floppy_apps', 'workbench'),
    ('APP-02 X-Copy DOSCOPY with Verify', 'test_desktop_floppy_apps', 'xcopy_ndos'),
    ('EXT-06 Vigilante', 'test_vigilante', 'vigilante'),
)
STANDARD_TARGETS = ('test_benchmark_workloads', 'test_singlestep_mutations',
                    'test_singlestep_overrides', 'test_transactions')
COMMIT_FORMS = ((), ('--no-coverage',))
COVERAGE_LAUNCHER = 'tools/verify/coverage_run.py'
ORDINARY_TEST_GROUP = 'All ordinary crate tests'
ORDINARY_NEXTEST_COMMAND = ['cargo', 'nextest', 'run', '--no-fail-fast', '--workspace', '--exclude',
                            'test_runner', '--config-file', '.config/nextest.toml', '--profile', 'default',
                            '--retries', '0', '--no-tests', 'fail']


def desktop_command(target, case):
    return ['cargo', 'test', '--release', '--locked', '-p', 'gui',
            '--features', 'desktop-app-tests', '--test', target,
            '--', '--ignored', '--nocapture', '--exact', case]


def python_inventory(suites):
    groups = []
    for name, directory in suites:
        command = [sys.executable, 'tools/verify/run_tests.py', '-s', directory, '-q']
        if name == 'Book review contracts':
            command = [sys.executable, 'tools/bootstrap/book-to-markdown/run_tests.py']
        groups.append(('Verification', name, command))
    return groups


def coverage_inventory(package=None, run_directory=None):
    scope = ['-p', package] if package else ['--workspace', '--exclude', 'test_runner']
    report_scope = ['--package', package] if package else []
    directory = ['--run-dir', str(run_directory)] if run_directory is not None else []
    return [
        ('Coverage', 'Ordinary crate tests' if package else ORDINARY_TEST_GROUP,
         [sys.executable, COVERAGE_LAUNCHER, 'test', *scope, *directory]),
        ('Coverage', 'Export ordinary crate coverage', [sys.executable, COVERAGE_LAUNCHER, 'export', *directory]),
        ('Coverage', 'Ordinary crate coverage summary',
         [sys.executable, 'tools/verify/coverage_report.py', *report_scope, *directory]),
    ]


def commit_inventory(*, ordinary=False, run_directory=None, results=None):
    python = sys.executable
    checks = 'tools/verify/check'
    rust_tests = ([('Rust tests', ORDINARY_TEST_GROUP, ORDINARY_NEXTEST_COMMAND)] if ordinary
                  else coverage_inventory(run_directory=run_directory))
    fps = ENGINE_FPS_COMMAND
    floppy = [*FLOPPY_FPS_COMMAND, 'commit']
    component = COMPONENT_PERFORMANCE_COMMAND
    if results is not None:
        fps = [*fps, str(results)]
        floppy += [str(results)]
        component = [*component, '--results-parent', str(results / 'component-performance')]
    return [
        ('Preflight', 'Obsidian Frontmatter', [python, f'{checks}/check_obsidian_frontmatter.py']),
        ('Preflight', 'Formatting', ['cargo', 'fmt', '--all', '--', '--check']),
        ('Preflight', 'Architecture Rules', [python, f'{checks}/check_architecture.py']),
        ('Preflight', 'Hardware Quality', [python, f'{checks}/audit_hardware_quality.py']),
        ('Preflight', 'Code Quality', [python, f'{checks}/audit_code_quality.py']),
        ('Build checks', 'Clippy Invariants', [python, f'{checks}/check_clippy_policy.py']),
        ('Build checks', WEB_BUILD_GROUP, WEB_BUILD_COMMAND),
        *rust_tests,
        ('Verification', 'All standard harness tests',
         ['cargo', 'test', '--no-fail-fast', '-p', 'test_runner',
          '--test', 'test_benchmark_workloads', '--test', 'test_singlestep_mutations',
          '--test', 'test_singlestep_overrides', '--test', 'test_transactions', '--', '--quiet']),
        *python_inventory(COMMIT_PYTHON_GROUPS),
        ('Performance', ENGINE_FPS_GROUP, fps),
        ('Performance', COMMIT_FLOPPY_GROUP, floppy),
        ('Performance', COMPONENT_PERFORMANCE_GROUP, component),
    ]


def milestone_inventory(results=None):
    sweep = [sys.executable, 'tools/verify/unused_public_workspace.py']
    fps = GAME_FPS_COMMAND
    floppy = [*FLOPPY_FPS_COMMAND, 'milestone']
    if results is not None:
        sweep += ['--results-dir', str(results)]
        fps = [*fps, str(results)]
        floppy += [str(results)]
    desktop = [
        ('Windows desktop applications', name, desktop_command(target, case))
        for name, target, case in DESKTOP_CASES
    ] if sys.platform == 'win32' else []
    return [
        ('Preflight', 'Workspace unused public Rust functions', sweep),
        ('Verification', FULL_SINGLESTEP_GROUP,
         [sys.executable, 'tools/verify/run_singlestep.py', '--profile', 'verification']),
        *python_inventory(MILESTONE_PYTHON_GROUPS),
        *desktop,
        ('Build checks', WEB_BUILD_GROUP, WEB_BUILD_COMMAND),
        ('Build checks', BROWSER_OBSERVATION_BUILD, BROWSER_OBSERVATION_COMMAND),
        *(('Browser integration', name, command) for name, command in BROWSER_COMMANDS),
        ('Performance', GAME_FPS_GROUP, fps),
        ('Performance', MILESTONE_FLOPPY_GROUP, floppy),
    ]


def selected(sentence, changes=()):
    _, args = parse_args(sentence.split() if isinstance(sentence, str) else sentence)
    return [item for _, commands in select_phases(args, set(changes)) for item in commands]

class SelectionTests(unittest.TestCase):

    def test_startup_help_shows_nested_command_tree_without_selecting_work(self):
        for argv in ([], ['--help']):
            with self.subTest(argv=argv), contextlib.redirect_stdout(io.StringIO()) as output:
                if argv:
                    with self.assertRaises(SystemExit) as exit_result:
                        parse_args(argv)
                    self.assertEqual(exit_result.exception.code, 0)
                else:
                    _, args = parse_args(argv)
                    self.assertIsNone(args)
            help_text = output.getvalue()
            for command in ('commit [--no-coverage]', 'milestone [singlestep]', 'verify.py test fps', 'crate NAME [suite NAME] [case FILTER]', 'python [directory PATH [file PATTERN] [case FILTER]]', 'singlestep [case FILTER] [profile test|verification|release] [full|sample N]', 'architecture [case FILTER]', 'english [files PATH... | removals PATH]', 'analyze RUN_DIRECTORY',
                            'check unused dependencies\n', 'check unused dependencies crate cpu\n',
                            'check unused public crate cpu\n'):
                self.assertIn(command, help_text)
            help_text = ' '.join(help_text.split())
            self.assertIn('Artifact report, Verification CLI and Workflow capture contracts', help_text)
            self.assertIn('Bootstrap, Graphify, Conversion, HTML conversion, PDF conversion, Book review '
                          'and RAG MCP contracts', help_text)

    def test_no_coverage_option_belongs_to_commit(self):
        with contextlib.redirect_stdout(io.StringIO()) as output, self.assertRaises(SystemExit) as status:
            parse_args(['commit', '--help'])
        self.assertEqual(status.exception.code, 0)
        self.assertIn('--no-coverage', output.getvalue())
        for sentence in ('milestone', 'test coverage workspace', 'test rust workspace', 'check all'):
            with (self.subTest(sentence=sentence), contextlib.redirect_stderr(io.StringIO()) as diagnostics,
                  self.assertRaises(SystemExit) as status):
                parse_args([*sentence.split(), '--no-coverage'])
            self.assertEqual(status.exception.code, 2)
            self.assertIn('unrecognized arguments: --no-coverage', diagnostics.getvalue())

    def test_focused_rust_preserves_suite_and_case_without_completion(self):
        commands = selected('test rust crate test_runner suite test_singlestep case test_sub')
        self.assertEqual(len(commands), 1)
        self.assertEqual(commands[0][1], [sys.executable, 'tools/verify/run_singlestep.py', '--profile', 'test', '--case', 'test_sub'])
        self.assertEqual(commands[0][2], {})

    def test_exact_selection_targets_one_named_rust_test_or_singlestep_group(self):
        rust = selected('test rust crate cpu suite test_add case test_add_b --exact')
        self.assertEqual(rust[0][1][-2:], ['test_add_b', '--exact'])
        silicon = selected('test runner singlestep case test_add_b sample 5 --exact')
        self.assertEqual(silicon[0][1][-3:], ['--case', 'test_add_b', '--exact'])
        self.assertEqual(silicon[0][2], {'SINGLESTEP_FULL': '0', 'SINGLESTEP_LIMIT': '5'})

    def test_exact_without_supported_case_is_rejected(self):
        for sentence in ('test rust unit --exact', 'test rust crate cpu --exact', 'test rust crate cpu case test_add_b --exact', 'test python directory tools/verify/tests case test_cli --exact', 'test runner standard --exact', 'test runner singlestep --exact', 'commit --exact'):
            with self.subTest(sentence=sentence), self.assertRaises(ValueError):
                selected(sentence)

    def test_runner_build_compiles_test_and_benchmark_targets_without_execution(self):
        commands = selected('runner build')
        self.assertEqual(len(commands), 1)
        self.assertEqual(commands[0][1], ['cargo', 'test', '--release', '--no-run', '-p', 'test_runner', '--tests', '--benches'])

    def test_python_selection_preserves_directory_file_and_case(self):
        suites = PYTHON_GROUPS
        repo = Path(__file__).resolve().parents[3]
        owning_changes = [f'{directory}/test_trial.py' for _, directory in suites]
        batch = selected('test python', reversed(owning_changes))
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

        defaults = {name: command for name, command, _ in selected('test python', ['tools/verify/run_tests.py'])}
        self.assertEqual(defaults['Verification CLI contracts'], [sys.executable, 'tools/verify/run_tests.py', '-s', 'tools/verify/tests', '-q'])
        self.assertEqual(set(defaults), {'Verification CLI contracts', 'Workflow capture contracts'})
        capture = 'Workflow capture contracts'
        runner = [sys.executable, 'tools/verify/run_tests.py', '-s', 'tools/telemetry/tests', '-q']
        self.assertEqual(defaults[capture], runner)


    def test_focused_python_keeps_unregistered_directories_on_standard_discovery(self):
        with tempfile.TemporaryDirectory(prefix='unregistered python suite ') as directory:
            command, = selected(['test', 'python', 'directory', directory,
                                 'file', 'test_sample.py', 'case', 'test_sample'])
            self.assertEqual(command, ('Python contracts', [sys.executable, 'tools/verify/run_unittest.py',
                              'discover', '-s', directory, '-q', '-p', 'test_sample.py', '-k', 'test_sample'], {}))

    def test_default_python_selection_skips_unrelated_changes(self):
        for changes in ([], ['crates/cpu/src/state.rs'], ['docs/testing.md'], ['tools/bootstrap/conversion-old/client.py']):
            self.assertEqual(selected('test python', changes), [])

    def test_default_python_selection_covers_owned_code_and_shared_dependencies(self):
        parallel_suites = {'Verification CLI contracts', 'Workflow capture contracts'}
        cases = (('tools/bootstrap/ensure_qdrant.ps1', {'Bootstrap contracts'}), ('tools/bootstrap/bootstrap_graphify.ps1', {'Bootstrap contracts'}), ('tools/graphify/refresh.py', {'Graphify contracts'}), ('tools/graphify/query.py', {'Graphify contracts'}), ('tools/graphify/read.py', {'Graphify contracts'}), ('tools/graphify/tests/test_graph_refresh.py', {'Graphify contracts'}), ('tools/bootstrap/tests/test_bootstrap_contract.py', {'Bootstrap contracts'}), ('tools/bootstrap/html-to-markdown/pipeline.py', {'Conversion contracts', 'HTML conversion contracts'}), ('tools/bootstrap/conversion/client.py', {'Conversion contracts', 'HTML conversion contracts', 'PDF conversion contracts', 'Book review contracts'}), ('tools/bootstrap/pdf-to-markdown/pipeline.py', {'Conversion contracts', 'PDF conversion contracts', 'Book review contracts'}), ('tools/bootstrap/book-to-markdown/review/model.py', {'Book review contracts'}), ('tools/amiga-rag-mcp-server/server.py', {'RAG MCP contracts'}), ('.codex/config.toml', {'RAG MCP contracts'}), ('tools/artifacts/report.py', {'Artifact report contracts'}), ('tools/artifacts/tests/test_report.py', {'Artifact report contracts'}), ('tools/telemetry/records.py', {'Workflow capture contracts'}), ('tools/telemetry/tests/test_records.py', {'Workflow capture contracts'}), ('tools/verify/tests/git_fixtures.py', parallel_suites), ('tools/verify/case_report.py', parallel_suites), ('tools/verify/repository.py', parallel_suites), ('tools/verify/commands.py', {'Verification CLI contracts'}), ('tools/web.py', {'Verification CLI contracts'}))
        for path, expected in cases:
            with self.subTest(path=path):
                self.assertEqual({item[0] for item in selected('test python', [path])}, expected)

    def test_default_python_selects_moved_diagnostic_and_skill_helpers(self):
        for path in ('tools/verify/verify.py', 'tools/verify/fps/mixed_load_fps/native/windowless.py',
                     'tools/verify/fps/mixed_load_fps/suite.py',
                     'tools/skills/check_roadmap.py', 'tools/skills/audit_semantic_sync.py'):
            with self.subTest(path=path):
                self.assertEqual([name for name, _, _ in selected('test python', [path])],
                                 ['Verification CLI contracts'])

    def test_default_python_selects_both_consumers_of_root_ignore_rules(self):
        changes = ['.gitignore']
        consumers = {'Verification CLI contracts', 'Workflow capture contracts'}
        self.assertEqual({name for name, _, _ in selected('test python', changes)}, consumers)

    def test_full_and_sampled_silicon_runs_override_inherited_selection(self):
        commands = selected('test runner singlestep case test_add_b sample 500')
        self.assertEqual(commands[0][2], {'SINGLESTEP_FULL': '0', 'SINGLESTEP_LIMIT': '500'})
        self.assertEqual(commands[0][1][-1], 'test_add_b')
        self.assertEqual(selected('test runner singlestep')[0][2], {'SINGLESTEP_FULL': '1', 'SINGLESTEP_LIMIT': 'all'})

    def test_commit_excludes_full_singlestep_even_for_cpu_changes(self):
        for changes in ([], ['crates/cpu/src/cpu.rs'], ['Cargo.toml'], ['crates/cpu/tests/test_cck_bus.rs'], ['docs/testing.md']):
            commands = selected('commit', changes)
            self.assertFalse(any(('tools/verify/run_singlestep.py' in item[1] for item in commands)))

    def test_commit_checks_obsidian_frontmatter_without_git_change_selection(self):
        for changes in ([], ['tools/verify/commands.py']):
            commands = selected('commit', changes)
            self.assertTrue(any((item[1][-1] == 'tools/verify/check/check_obsidian_frontmatter.py' for item in commands)))

    def test_commit_always_builds_the_browser_application(self):
        web = selected('check web')
        self.assertEqual(len(web), 1)
        self.assertEqual(web[0][0], 'WebAssembly build')
        self.assertEqual(web[0][1], [sys.executable, 'tools/web.py', 'build'])
        for changes in ([], ['docs/testing.md'], ['crates/gui/src/app.rs'], ['Cargo.toml'], ['tools/web.py']):
            with self.subTest(changes=changes):
                commands = selected('commit', changes)
                self.assertEqual([item for item in commands if item[0] == 'WebAssembly build'], web)
        self.assertIn(web[0], selected('check all'))

    def test_standard_harness_keeps_explicit_ordinary_targets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            tests = root / 'crates/test_runner/tests'
            tests.mkdir(parents=True)
            for target in ('test_singlestep', 'test_reports'):
                (tests / f'{target}.rs').touch()
            with patch.object(selection, 'REPO_ROOT', root):
                commands = selection.harness_commands(['standard'])
            self.assertEqual(commands[0][1], ['cargo', 'test', '--no-fail-fast', '-p', 'test_runner',
                                              '--test', 'test_reports', '--', '--quiet'])

    def test_explicit_singlestep_runs_once_alongside_automatic_selection(self):
        commands = selected('milestone singlestep', ['crates/cpu/src/cpu.rs'])
        self.assertEqual(sum(('tools/verify/run_singlestep.py' in item[1] for item in commands)), 1)
        self.assertEqual(selected('test runner silicon')[0][1:], selected('test runner singlestep')[0][1:])

    def test_ordinary_cpu_wait_tests_remain_in_normal_selection(self):
        changes = ['crates/cpu/tests/test_cck_bus.rs']
        unit, = selected('test rust unit', changes)
        self.assertEqual(unit[0], 'Tier 1 ordinary crate tests')
        self.assertEqual(unit[1][:2], ['cargo', 'test'])
        self.assertEqual(unit[1][unit[1].index('cpu') - 1], '-p')


    def test_mixed_load_fps_keeps_the_suite_report_routes(self):
        self.assertEqual(selected('test fps mixed_load_fps all'), [(FPS_GROUP, [*FPS_COMMAND, 'all'], {})])
        self.assertEqual(selected('test fps mixed_load_fps engine'), [(ENGINE_FPS_GROUP, ENGINE_FPS_COMMAND, {})])
        self.assertEqual(selected('test fps mixed_load_fps game'), [(GAME_FPS_GROUP, GAME_FPS_COMMAND, {})])
        with self.assertRaisesRegex(ValueError, '--exact requires a focused Rust or SingleStep case'):
            selected('test fps mixed_load_fps all --exact')

    def test_fps_requires_a_target_and_group_in_that_order(self):
        for arguments in ('', 'engine', 'mixed_scenes', 'floppy_fps', 'all', 'MX-FPS-02',
                          'mixed_load_fps MX-FPS-02', 'floppy FL-FPS-06', 'case MX-FPS-02',
                          'mixed_load_fps engine --platform desktop'):
            with self.subTest(arguments=arguments), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    parse_args(['test', 'fps', *arguments.split()])

    def test_milestone_retains_separate_scope(self):
        for host in ('linux', 'win32'):
            for profile in ('milestone', 'milestone singlestep'):
                with self.subTest(host=host, profile=profile), patch.object(sys, 'platform', host):
                    expected = [(name, command, FULL_SINGLESTEP_ENV if name == FULL_SINGLESTEP_GROUP else {})
                                for _, name, command in milestone_inventory()]
                    for changes in ([], ['crates/cpu/src/cpu.rs'], ['docs/testing.md'],
                                    ['tools/bootstrap/conversion/client.py']):
                        self.assertEqual(selected(profile, changes), expected)

    def test_native_floppy_fps_keeps_the_suite_and_case_report_routes(self):
        self.assertEqual(selected('test fps floppy_fps all'), [('Floppy FPS', [*FLOPPY_FPS_COMMAND, 'all'], {})])
        self.assertEqual(selected('test fps FL-FPS-13 engine --platform native'),
                         [('Floppy FPS (FL-FPS-13)', [*FLOPPY_FPS_COMMAND, 'FL-FPS-13'], {})])

    def test_slow_desktop_cases_are_outside_routine_and_fast_selectors(self):
        with patch.object(sys, 'platform', 'win32'):
            for profile in ('commit', 'test rust all', 'test rust workspace',
                            'test rust crate gui', 'test runner standard'):
                with self.subTest(profile=profile):
                    commands = selected(profile)
                    self.assertTrue(commands)
                    for _, command, _ in commands:
                        for _, target, case in DESKTOP_CASES:
                            self.assertNotIn(target, command)
                            self.assertNotIn(case, command)
                        self.assertNotIn('vigilante_capture', command)
                        self.assertNotIn('desktop-app-tests', command)
                        self.assertNotIn('--ignored', command)

    def test_development_coverage_reuses_pipeline_without_completion_gates(self):
        for platform in ('linux', 'win32'):
            for sentence, package in (('test coverage crate cpu', 'cpu'), ('test coverage workspace', None)):
                with self.subTest(platform=platform, sentence=sentence), patch.object(sys, 'platform', platform):
                    self.assertEqual(selected(sentence), [(name, command, {})
                                                          for _, name, command in coverage_inventory(package)])

    def test_coverage_rejects_unknown_packages_harness_and_partial_test_filters(self):
        for sentence in ('test coverage crate unknown_package', 'test coverage crate test_runner', 'test coverage crate cpu suite test_add', 'test coverage workspace --exact'):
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
        self.assertEqual([name for name, _, _ in all_checks], ['Strict English Policy', 'Obsidian Frontmatter', 'Formatting', 'Clippy Invariants', 'WebAssembly build', 'Architecture Rules', 'Hardware Quality', 'Code Quality'])
        self.assertEqual([command for _, command, _ in all_checks if scanner[1] in command], [scanner])

    def test_settings_can_follow_subcommands_without_eating_runner_arguments(self):
        _, args = parse_args(['runner', 'bench', '--log-level', 'full', '--plan', 'case', 'add/add_w_d1_d0'])
        self.assertTrue(args.plan)
        self.assertEqual(args.log_level, 'full')
        command = select_phases(args, set())[0][1][0][1]
        self.assertEqual(command[1:3], ['tools/verify/cpu_performance_tests.py', 'measure'])
        self.assertEqual(command[-2:], ['case', 'add/add_w_d1_d0'])

    def test_report_output_is_visible_by_default_and_can_be_overridden(self):
        self.assertEqual(parse_args(['runner', 'analyze', 'fixture.csv'])[1].log_level, 'full')
        self.assertEqual(parse_args(['runner', 'analyze', 'fixture.csv', '--log-level', 'error'])[1].log_level, 'error')
        self.assertEqual(parse_args(['commit'])[1].log_level, 'warn')

    def test_benchmark_selects_cpu_performance_tests(self):
        self.assertEqual(selected('runner bench case add/add_w_d1_d0')[0][1][1:], ['tools/verify/cpu_performance_tests.py', 'measure', 'case', 'add/add_w_d1_d0'])
        self.assertEqual(selected('runner analyze full_run')[0][1][1:], ['tools/verify/cpu_performance_tests.py', 'analyze', 'full_run'])
        self.assertEqual(selected('runner bench cases selected.txt')[0][1][1:], ['tools/verify/cpu_performance_tests.py', 'measure', 'cases', 'selected.txt'])
        self.assertEqual(selected('runner refresh filtered_run')[0][1][1:], ['tools/verify/cpu_performance_tests.py', 'refresh', 'filtered_run'])

    def test_refresh_allows_intended_current_snapshot_change(self):
        with tempfile.TemporaryDirectory() as temporary, patch.object(verify, 'REPO_ROOT', Path(temporary)), patch.object(verify, 'execute_command', return_value=(0, 'refreshed', 0.1)), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(verify.main(['runner', 'refresh', 'filtered_run']), 0)

    def test_gui_keeps_its_separate_native_options(self):
        self.assertEqual(selected('runner gui -- --frames 10')[0][1][-2:], ['--frames', '10'])

    def test_invalid_sentences_are_rejected(self):
        for sentence in ('test rust suite missing', 'test rust crate cpu crate gui', 'test python directory missing', 'test runner dma', 'test runner harness', 'test runner dma sample 50', 'milestone dma', 'test runner singlestep sample 0', 'test runner singlestep sample 50 full', 'milestone singlestep singlestep', 'check english case name', 'runner bench -- --quick', 'runner bench measure retry', 'runner bench duration-ms 0', 'runner bench series 0', 'runner bench case add/add_w_d1_d0 mnemonic ADD', 'runner bench measure filter ADD', 'runner bench measure unroll 500', 'runner bench measure passes 9', 'runner bench measure output reports', 'runner bench measure pin off', 'runner bench unroll'):
            with self.subTest(sentence=sentence), self.assertRaises(ValueError):
                selected(sentence)

    def test_removals_requires_exactly_one_proposal_path(self):
        for extra in ([], [' '], ['proposal.json', 'other.json']):
            with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, 'removals PATH'):
                selected(['check', 'english', 'removals', *extra])

class CommandExecutionTests(unittest.TestCase):

    def test_exact_rust_run_rejects_zero_matching_tests(self):
        for count, expected in ((0, 1), (1, 0)):
            process = unittest.mock.MagicMock()
            process.__enter__.return_value = process
            process.stdout = [f"running {count} test{('s' if count != 1 else '')}\n"]
            process.wait.return_value = 0
            with self.subTest(count=count), tempfile.TemporaryDirectory() as temporary, patch.object(execution.subprocess, 'Popen', return_value=process), contextlib.redirect_stdout(io.StringIO()):
                code, _, _ = execution.run_cmd(['cargo', 'test', '--', 'case', '--exact'], log_dir=temporary)
            self.assertEqual(code, expected)

class ExecutionTests(unittest.TestCase):

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        restore_repository('empty', self.root)
        ignore_archive(self.root)
        self.enterContext(patch.object(verify, 'REPO_ROOT', self.root))

    def english_scanner_path(self):
        scanner = self.root / 'tools/verify/check/check_english.py'
        scanner.parent.mkdir(parents=True, exist_ok=True)
        return scanner

    def test_unused_dispatch_and_previews_use_only_the_selected_command(self):
        results = self.root / 'reported'
        forms = (
            ([], ['cargo', 'check', '--workspace']),
            (['crate', 'cpu'], ['cargo', 'check', '-p', 'cpu']),
            (None, [sys.executable, 'tools/verify/unused_public.py', 'cpu', '--results-dir',
                    str(results)]),
        )
        for package, command in forms:
            words = ['public', 'crate', 'cpu'] if package is None else ['dependencies', *package]
            arguments = ['check', 'unused', *words, '--results-dir', str(results)]
            with self.subTest(words=words), \
                 patch.object(selection, 'workspace_packages', return_value=([], {self.root: 'cpu'})), \
                 patch.object(verify, 'execute_command', return_value=(0, 'ok', 0)) as execute, \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(verify.main([*arguments, '--plan']), 0)
                execute.assert_not_called()
                self.assertFalse(results.exists())
                self.assertIn(subprocess.list2cmdline(command), output.getvalue())
                self.assertEqual(verify.main(arguments), 0)
                execute.assert_called_once()
                self.assertEqual(execute.call_args.args[0], command)
                self.assertEqual(execute.call_args.kwargs.get('check_unused', False), package is not None)
                self.assertEqual(execute.call_args.kwargs['log_dir'], results / 'verify')

    def test_invalid_unused_selectors_stop_before_preview_or_dispatch(self):
        invalid = [[], ['stray'], ['public']]
        for mode in ('dependencies', 'public'):
            invalid.extend([mode, *words] for words in (
                ['crate'], ['crate', ''], ['crate', 'missing'], ['crate', 'cpu@0.1.0'],
                ['crate', 'cpu', 'crate', 'cpu'], ['crate', 'cpu', 'other'],
                ['crate', 'cpu', 'file', 'crates/cpu/src/cpu.rs'], ['crate', 'cpu', 'line', '12'],
            ))
        for words in invalid:
            unknown = bool(words and words[-1] in ('missing', 'cpu@0.1.0'))
            for options in ([], ['--plan']):
                with self.subTest(words=words, options=options), \
                     patch.object(selection, 'workspace_packages', return_value=([], {self.root: 'cpu'})) as packages, \
                     patch.object(verify, 'execute_command') as execute, \
                     contextlib.redirect_stderr(io.StringIO()) as diagnostics, \
                     self.assertRaises(SystemExit) as status:
                    verify.main(['check', 'unused', *words, *options])
                self.assertEqual(status.exception.code, 2)
                execute.assert_not_called()
                self.assertEqual(packages.call_count, int(unknown))
                expected = 'Unknown workspace package' if unknown else 'Use check unused dependencies'
                self.assertIn(expected, diagnostics.getvalue())

    def test_english_requires_a_readable_report_from_its_child(self):
        scanner = self.english_scanner_path()
        path = self.root / '.agent/tmp/english/example.json'
        path.parent.mkdir(parents=True)
        marker = '[INFO] English scan report: .agent/tmp/english/example.json | scope=repository'
        valid = {'scope': 'repository', 'requested_files': [], 'target_count': 0,
                 'scanned_count': 0, 'complete': True, 'exit_code': 0, 'findings': []}
        for label, content, markers, args in (
            ('unannounced', json.dumps(valid), [], []),
            ('missing', None, [marker], []),
            ('malformed', '{', [marker], []),
            ('wrong status', json.dumps({**valid, 'exit_code': 1}), [marker], []),
            ('incomplete success', json.dumps({**valid, 'complete': False}), [marker], []),
            ('missing finding fields', json.dumps({**valid, 'findings': [{'kind': 'unused_entry_candidate'}]}), [marker], []),
            ('multiple', json.dumps(valid), [marker, marker], []),
            ('failed removal with success status', json.dumps({**valid, 'validation': {'accepted': False}}),
             [marker], ['removals', 'proposal.json']),
        ):
            with self.subTest(label=label):
                if content is None:
                    path.unlink(missing_ok=True)
                else:
                    path.write_text(content, encoding='utf-8')
                scanner.write_text(''.join(f'print({line!r})\n' for line in markers), encoding='utf-8')
                with patch.object(execution, 'REPO_ROOT', self.root), contextlib.redirect_stdout(io.StringIO()) as output:
                    self.assertEqual(verify.main(['check', 'english', *args]), 2, output.getvalue())
                self.assertIn('Cannot use English scan report:', output.getvalue())
                self.assertIn('(scanner exit code 0)', output.getvalue())
                self.assertNotIn(marker, output.getvalue())

    def test_check_all_keeps_aggregate_failure_and_runs_other_checks(self):
        scanner = self.english_scanner_path()
        report = self.root / '.agent/tmp/english/example.json'
        report.parent.mkdir(parents=True)
        report.write_text(json.dumps({'scope': 'repository', 'requested_files': [], 'target_count': 0,
                                      'scanned_count': 0, 'complete': False, 'exit_code': 2,
                                      'findings': [{'kind': 'scan_error', 'phase': 'configuration',
                                                    'diagnostic': 'Malformed configuration'}]}), encoding='utf-8')
        marker = '[INFO] English scan report: .agent/tmp/english/example.json | scope=repository'
        scanner.write_text(f'print({marker!r})\nraise SystemExit(2)\n', encoding='utf-8')
        next_command = ('Next quality check', [sys.executable, '-c', 'print("[INFO] Other check ran.")'], {})
        with patch.object(execution, 'REPO_ROOT', self.root), \
             patch.object(selection, 'select_quality_commands', return_value=[next_command]), \
             contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(verify.main(['check', 'all']), 1, output.getvalue())
        self.assertIn('command exited with code 2', output.getvalue())
        self.assertIn(marker, output.getvalue())
        self.assertIn('[INFO] Other check ran.', output.getvalue())
        self.assertIn('[FAIL] check verification', output.getvalue())

    def test_english_cli_publishes_unique_reports_with_native_status(self):
        scanner = self.english_scanner_path()
        scripts = Path(verify.__file__).parent
        copy_verifier_cli(scanner.parents[1])
        shutil.copyfile(scripts / 'check/check_english.py', scanner)
        source = self.root / 'notes with spaces.md'
        source.write_text('These are words.\n', encoding='utf-8')
        config = scanner.with_suffix('.json')
        scope = {'word_lists': [], 'file_words': {source.name: ['words']},
                 'always_excluded_directories': [], 'excluded_directories': ['.agent'],
                 'excluded_directory_names': [], 'excluded_files': [], 'text_extensions': ['.md'],
                 'text_filenames': []}
        config.write_text(json.dumps(scope), encoding='utf-8')
        baseline_config = config.read_bytes()
        proposal = self.root / '.agent/tmp/removal proposal.json'
        proposal.parent.mkdir(parents=True)
        proposal.write_text(json.dumps([{'type': 'file_word', 'path': config.relative_to(self.root).as_posix(),
                                        'owner': source.name, 'position': 0, 'spelling': 'words', 'term': 'words'}]),
                            encoding='utf-8')
        environment = {**os.environ, 'AMIGA_TEST_TASK_ID': 'english-cli-fixture',
                       'AMIGA_TEST_EXECUTION_ID': 'english-cli-fixture', 'AMIGA_TEST_PARENT_INVOCATION_ID': ''}
        command = [sys.executable, 'tools/verify/verify.py', 'check', 'english']

        def run(*args):
            return subprocess.run([*command, *args], cwd=self.root, env=environment,
                                  capture_output=True, encoding='utf-8', timeout=60)

        def read_report(result, code, kinds, complete=True):
            self.assertEqual(result.returncode, code, result.stdout + result.stderr)
            reports = [line for line in result.stdout.splitlines() if line.startswith('[INFO] English scan report: ')]
            self.assertEqual(len(reports), 1, result.stdout)
            locator = reports[0].removeprefix('[INFO] English scan report: ').split(' | ')[0]
            report = json.loads((self.root / locator).read_text(encoding='utf-8'))
            self.assertEqual(report['exit_code'], code)
            self.assertEqual(report['complete'], complete)
            self.assertCountEqual([finding['kind'] for finding in report['findings']], kinds)
            return locator, report

        with ThreadPoolExecutor(max_workers=2) as workers:
            concurrent = workers.submit(run, 'files', str(source))
            first = run('files', './' + source.name)
            second = concurrent.result()
        first_locator, first_report = read_report(first, 0, ['unused_entry_candidate'])
        second_locator, _ = read_report(second, 0, ['unused_entry_candidate'])
        self.assertNotEqual(first_locator, second_locator)
        self.assertEqual(first_report['requested_files'], [source.name])
        report_logs = (self.root / '.agent/task-archives/english-cli-fixture/english-cli-fixture/test-runs').glob('*/command-1.log')
        self.assertTrue(any(first_locator in log.read_text(encoding='utf-8') for log in report_logs))

        _, validation = read_report(run('removals', str(proposal)), 0, ['unused_entry_candidate'])
        self.assertIs(validation['validation']['accepted'], True)
        self.assertEqual(config.read_bytes(), baseline_config)
        unknown = 'wrong' * 8
        source.write_text(f'These are words. {unknown}.\n', encoding='utf-8')
        _, with_unknown = read_report(run('files', source.name), 1, ['unknown_word', 'unused_entry_candidate'])
        finding, = (item for item in with_unknown['findings'] if item['kind'] == 'unknown_word')
        self.assertEqual((finding['word'], finding['path'], finding['line']), (unknown, source.name, 1))
        unreadable = self.root / 'unreadable.md'
        unreadable.write_bytes(bytes([255]))
        _, incomplete = read_report(run('files', source.name, unreadable.name), 2,
                                    ['unknown_word', 'unused_entry_candidate', 'scan_error'], complete=False)
        self.assertEqual((incomplete['target_count'], incomplete['scanned_count']), (2, 1))
        config.write_text('{', encoding='utf-8')
        read_report(run('files', source.name), 2, ['scan_error'], complete=False)

    def test_milestone_executes_each_advertised_group_once(self):
        self.prepare_profile_checkout()
        native = verify.execute_command
        for host in ('linux', 'win32'):
            for arguments in (['milestone'], ['milestone', 'singlestep']):
                with self.subTest(host=host, arguments=arguments), patch.object(sys, 'platform', host):
                    results = self.root / '.agent/tmp/profile-test' / f'{host}-{len(arguments)}'
                    reports = results / 'singlestep'
                    groups = milestone_inventory(results)
                    environment = {**FULL_SINGLESTEP_ENV, 'SINGLESTEP_RESULTS_DIR': str(reports)}

                    def substitute(command, overrides, **options):
                        if host == 'linux' and 'tools/verify/run_singlestep.py' in command:
                            child = """
import os
from pathlib import Path

out = Path(os.environ['SINGLESTEP_RESULTS_DIR'])
out.mkdir(parents=True)
for name in ('run.json', 'timing.json', 'summary.json', 'execution.log'):
    (out / name).write_text('{}', encoding='utf-8')
"""
                            return native([sys.executable, '-c', child], overrides, **options)
                        return 0, 'ok', 0.25

                    with (patch.object(verify, 'execute_command', side_effect=substitute) as execute,
                          patch.object(verify, 'collect_changes', side_effect=AssertionError('Milestone read changed paths')),
                          patch.object(execution, 'REPO_ROOT', self.root),
                          patch.object(subprocess, 'check_output', return_value='rustc 1.99.0') as compiler_probe,
                          patch('urllib.request.urlopen') as release_probe,
                          contextlib.redirect_stdout(io.StringIO()) as output):
                        release_probe.return_value.__enter__.return_value.read.return_value = (
                            b'[pkg.rust]\nversion = "1.100.0"\n')
                        self.assertEqual(verify.main([*arguments, '--results-dir', str(results)]), 0,
                                         output.getvalue())
                    compiler_probe.assert_not_called()
                    release_probe.assert_not_called()
                    self.assertNotIn('Stable update', output.getvalue())
                    self.assertEqual([call.args for call in execute.call_args_list], [
                        (command, environment if name == FULL_SINGLESTEP_GROUP else {})
                        for _, name, command in groups
                    ])
                    self.assert_profile_report(output.getvalue(), groups)

    def test_milestone_preview_leaves_all_checks_and_media_preparation_unexecuted(self):
        self.prepare_profile_checkout()
        results = self.root / 'reported'
        source = 'tools/bootstrap/conversion/client.py'
        (self.root / source).write_text('baseline\n', encoding='utf-8')
        git(self.root, 'add', '.')
        git(self.root, 'commit', '--quiet', '-m', 'Add integrated fixture changes')
        environment = {**FULL_SINGLESTEP_ENV, 'SINGLESTEP_RESULTS_DIR': str(results / 'singlestep')}
        for changed in (False, True):
            if changed:
                (self.root / source).write_text('edited\n', encoding='utf-8')
            status = git(self.root, 'status', '--porcelain', '--untracked-files=all')
            self.assertEqual(status.replace(b'\r\n', b'\n'), f' M {source}\n'.encode() if changed else b'')
            for host in ('linux', 'win32'):
                for arguments in (['milestone'], ['milestone', 'singlestep']):
                    with (self.subTest(changed=changed, host=host, arguments=arguments),
                          patch.object(sys, 'platform', host),
                          patch.object(verify, 'collect_changes', side_effect=AssertionError('Milestone read changed paths')),
                          patch.object(verify, 'execute_command') as execute,
                          contextlib.redirect_stdout(io.StringIO()) as output):
                        expected = ['[PLAN] Preview only; no checks or tests will run.',
                                    f"[PLAN] Verifier logs: {results / 'verify'}"]
                        for phase, name, command in milestone_inventory(results):
                            if name == WEB_BUILD_GROUP and host != 'win32':
                                expected.append('  [SKIP] The three desktop floppy cases run only on Windows.')
                            expected.extend((f'  {phase}: {name}', '    ' + subprocess.list2cmdline(command)))
                            if name == FULL_SINGLESTEP_GROUP:
                                expected.append(f'    Environment: {environment}')
                        self.assertEqual(verify.main([*arguments, '--results-dir', str(results), '--plan']), 0)
                        self.assertEqual(output.getvalue().splitlines(), expected)
                    execute.assert_not_called()
                    self.assertFalse(results.exists())
                    self.assertFalse((self.root / '.agent').exists())

    def test_failed_milestone_scan_prevents_all_later_checks(self):
        self.prepare_profile_checkout()
        with (patch.object(sys, 'platform', 'win32'),
              patch.object(verify, 'execute_command', return_value=(1, 'scan failed', 0.25)) as execute,
              contextlib.redirect_stdout(io.StringIO()) as output):
            groups = milestone_inventory()
            self.assertEqual(verify.main(['milestone']), 1)
        execute.assert_called_once()
        self.assertIn('tools/verify/unused_public_workspace.py', execute.call_args.args[0])
        self.assert_profile_report(output.getvalue(), groups,
                                   failed=('Workspace unused public Rust functions',),
                                   missing=[name for _, name, _ in groups[1:]])

    def test_milestone_requires_current_build_browser_suites_and_game_fps(self):
        self.prepare_profile_checkout()
        stale_index = self.root / '.agent/tmp/web-dist/index.html'
        stale_index.parent.mkdir(parents=True)
        stale_index.write_text('Previous browser distribution', encoding='utf-8')

        with patch.object(sys, 'platform', 'linux'):
            groups = milestone_inventory()
            build_index = next(index for index, (_, name, _) in enumerate(groups) if name == WEB_BUILD_GROUP)
            for index, (phase, failing_name, failing_command) in enumerate(groups[build_index:], build_index):
                with self.subTest(failing_name=failing_name):
                    def substitute(command, overrides, **options):
                        return int(command == failing_command), 'child result', 0.25

                    with (patch.object(verify, 'execute_command', side_effect=substitute) as execute,
                          contextlib.redirect_stdout(io.StringIO()) as output):
                        self.assertEqual(verify.main(['milestone']), 1, output.getvalue())
                    stop = index + 1 if phase == 'Build checks' else len(groups)
                    self.assertEqual([call.args[0] for call in execute.call_args_list],
                                     [command for _, _, command in groups[:stop]])
                    self.assert_profile_report(output.getvalue(), groups, failed=(failing_name,),
                                               missing=[name for _, name, _ in groups[stop:]])

    def test_milestone_reports_desktop_outcomes_and_runs_independent_cases(self):
        self.prepare_profile_checkout()
        cases = (
            ('workbench', 'tests/apps/workbench-1.3.adf: presence check failed.', True),
            ('xcopy_ndos', 'tests/apps/x-copy-1.2-19881001.adf: SHA-256 check failed.', True),
            ('workbench', 'Missing amitools==0.9.1', True),
            ('workbench', 'thread panicked: expected Workbench copy output', False),
            ('workbench', '--exact selected 0 tests; expected one.', False),
            ('vigilante', 'Vigilante reference fixture reference/manifest.json: file not found', False),
            ('vigilante', 'DMA record 1: expected read 0, $001000 = $4489. Got read 0, $001000 = $0000.', False),
            ('vigilante', '--exact selected 0 tests; expected one.', False),
            (None, None, False),
        )
        native = verify.execute_command
        for index, (failed, issue, fixture_failure) in enumerate(cases):
            with self.subTest(issue=issue):
                observed = []

                def substitute(command, overrides, **options):
                    observed.append(command)
                    if command[:2] != ['cargo', 'test']:
                        return 0, 'ok', 0.25
                    case = command[-1]
                    process = unittest.mock.MagicMock()
                    process.__enter__.return_value = process
                    if case == failed and issue.startswith('--exact'):
                        process.stdout = ['running 0 tests\n']
                        process.wait.return_value = 0
                    else:
                        process.stdout = ['running 1 test\n']
                        if case == 'vigilante':
                            if case != failed or not issue.startswith('Vigilante reference fixture'):
                                process.stdout += ['[INFO] Vigilante evidence directory: vigilante-evidence\n',
                                                   '[INFO] EXT-06 native cold boot elapsed 2.00s\n']
                        else:
                            process.stdout += [f'[INFO] Evidence directory: {case}-evidence\n']
                        if case == failed:
                            if fixture_failure:
                                process.stdout += [f'FAILED. Fixture preparation failed for {case}. '
                                                   f'Guest checks did not run. {issue}\n']
                            elif case == 'vigilante':
                                process.stdout += [f"thread 'vigilante' panicked at test_vigilante.rs:\n{issue}\n"]
                            else:
                                process.stdout += [f'{issue}\n']
                            process.wait.return_value = 101
                        else:
                            if case != 'vigilante':
                                process.stdout += [f'[INFO] Desktop floppy case {case} passed after 2.00s\n']
                            process.wait.return_value = 0
                    with patch.object(execution.subprocess, 'Popen', return_value=process):
                        return native(command, overrides, **options)

                result = f'profile-{index}'
                with (patch.object(sys, 'platform', 'win32'),
                      patch.object(verify, 'execute_command', side_effect=substitute),
                      contextlib.redirect_stdout(io.StringIO()) as output):
                    self.assertEqual(verify.main(['milestone', '--results-dir', result]), int(failed is not None))
                self.assertEqual([command for command in observed if command[:2] == ['cargo', 'test']],
                                 [desktop_command(target, case) for _, target, case in DESKTOP_CASES])
                expected_tail = [
                    WEB_BUILD_COMMAND, BROWSER_OBSERVATION_COMMAND, *(command for _, command in BROWSER_COMMANDS),
                    [*GAME_FPS_COMMAND, str(self.root / result)],
                    [*FLOPPY_FPS_COMMAND, 'milestone', str(self.root / result)],
                ]
                self.assertEqual(observed[-len(expected_tail):], expected_tail)
                text = output.getvalue()
                report = self.read_diagnostic_report(text)
                for name, _, case in DESKTOP_CASES:
                    self.assertIn(f"[{'FAIL' if case == failed else 'PASS'}] {name} (", text)
                    self.assertRegex(report, rf"\| {re.escape(name)} \| .* \| "
                                             rf"{'failed' if case == failed else 'executed'} \| \d+\.\d{{3}} \|")
                    if case == 'vigilante':
                        booted = case != failed or issue.startswith('DMA record')
                        self.assertEqual('Vigilante evidence directory: vigilante-evidence' in text, booted)
                        self.assertEqual('EXT-06 native cold boot elapsed 2.00s' in text, booted)
                    elif case != failed:
                        self.assertIn(f'Evidence directory: {case}-evidence', text)
                        self.assertIn(f'Desktop floppy case {case} passed after 2.00s', text)
                if failed == 'vigilante' and not issue.startswith('--exact'):
                    logs = (self.root / result / 'verify').glob('cargo-*.log')
                    vigilante_logs = [log for log in (path.read_text(encoding='utf-8') for path in logs)
                                      if '--exact vigilante\n' in log]
                    self.assertEqual(len(vigilante_logs), 1)
                    self.assertIn(issue, vigilante_logs[0])
                elif issue:
                    self.assertIn(issue, text)
                self.assertEqual('Guest checks did not run.' in text, fixture_failure)

    def test_plan_shows_isolated_logs_and_singlestep_reports_without_writing(self):
        with patch.object(verify, 'execute_command') as execute, contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(verify.main(['test', 'runner', 'singlestep', 'case', 'test_add_b', '--exact', '--results-dir', '.agent/tmp/experiments/add', '--plan']), 0)
        execute.assert_not_called()
        self.assertIn(f"[PLAN] Verifier logs: {self.root / '.agent/tmp/experiments/add/verify'}", output.getvalue())
        self.assertIn('SINGLESTEP_RESULTS_DIR', output.getvalue())
        self.assertIn(repr(str(self.root / '.agent/tmp/experiments/add/singlestep')), output.getvalue())
        self.assertFalse((self.root / '.agent/tmp/verification/diagnostics').exists())

    def test_results_directory_reaches_execution_and_singlestep_environment(self):
        with patch.object(verify, 'execute_command', return_value=(0, 'ok', 0)) as execute, contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(verify.main(['test', 'runner', 'singlestep', 'case', 'test_add_b', '--results-dir', '.agent/tmp/experiments/add']), 0)
        self.assertEqual(execute.call_args.kwargs['log_dir'], self.root / '.agent/tmp/experiments/add/verify')
        self.assertEqual(execute.call_args.args[1]['SINGLESTEP_RESULTS_DIR'], str(self.root / '.agent/tmp/experiments/add/singlestep'))

    def test_diagnostic_reports_are_unique_and_external_logs_keep_their_route(self):
        diagnostics = self.root / '.agent/tmp/verification/diagnostics'
        with tempfile.TemporaryDirectory() as temporary, patch.object(verify, 'execute_command', side_effect=[(0, 'ok', 1), (1, 'failed', 2)]) as execute, contextlib.redirect_stdout(io.StringIO()) as output:
            external = Path(temporary)
            args = ['test', 'runner', 'singlestep', 'case', 'test_add_b', '--results-dir', str(external)]
            self.assertEqual(verify.main(args), 0, output.getvalue())
            first, = diagnostics.glob('*/test-runtime-report.md')
            first_bytes = first.read_bytes()
            self.assertEqual(verify.main(args), 1, output.getvalue())
            second, = set(diagnostics.glob('*/test-runtime-report.md')) - {first}
            self.assertEqual(first.read_bytes(), first_bytes)
            self.assertIn('executed', first_bytes.decode('utf-8'))
            failure = second.read_text(encoding='utf-8')
            self.assertIn('run_singlestep.py --profile verification --case test_add_b | failed | 2.000 |', failure)
            self.assertNotIn('| Stability |', failure)
            self.assertNotIn('Source or index changed', output.getvalue())
            self.assertIn(str(first), output.getvalue())
            self.assertIn(str(second), output.getvalue())
            for call in execute.call_args_list:
                self.assertEqual(call.kwargs['log_dir'], external / 'verify')
                self.assertEqual(call.args[1]['SINGLESTEP_RESULTS_DIR'], str(external / 'singlestep'))
            self.assertEqual(list(external.rglob('test-runtime-report.md')), [])

    def read_diagnostic_report(self, output):
        diagnostics = self.root / '.agent/tmp/verification/diagnostics'
        report, = (path for path in diagnostics.glob(f'*/{REPORT_NAME}') if str(path) in output)
        content = report.read_bytes()
        self.assertIn(f'[TIMING] Report SHA-256: {sha256(content).hexdigest()}', output)
        return content.decode('utf-8')

    def prepare_profile_checkout(self):
        for _, directory in PYTHON_GROUPS:
            (self.root / directory).mkdir(parents=True, exist_ok=True)
        harness = self.root / 'crates/test_runner/tests'
        harness.mkdir(parents=True)
        for target in (*STANDARD_TARGETS, 'test_singlestep'):
            (harness / f'{target}.rs').touch()
        self.enterContext(patch.object(selection, 'REPO_ROOT', self.root))
        return harness

    def assert_profile_report(self, output, inventory, *, failed=(), missing=()):
        report = self.read_diagnostic_report(output)
        rows = [line.split(' | ')[:4] for line in report.splitlines()
                if line.startswith('| ') and not line.startswith(('| Phase |', '| ---'))]
        self.assertEqual([(phase[2:], name, status) for phase, name, _, status in rows], [
            (phase, name, 'failed' if name in failed else 'missing' if name in missing else 'executed')
            for phase, name, _ in inventory
        ])
        return report

    def assert_commit_report(self, output, *, failed=(), missing=()):
        return self.assert_profile_report(output, commit_inventory(), failed=failed, missing=missing)

    def test_commit_preview_has_fixed_inventory_in_every_git_state(self):
        self.prepare_profile_checkout()
        documentation = 'docs/testing.md'
        rust = 'crates/cpu/src/lib.rs'
        tool = 'tools/bootstrap/conversion/client.py'
        vocabulary = 'tools/verify/check/english_words/software.txt'
        for relative in (documentation, rust, vocabulary):
            path = self.root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text('baseline\n', encoding='utf-8')
        git(self.root, 'add', '.')
        git(self.root, 'commit', '--quiet', '-m', 'Add integrated fixture changes')
        states = (
            ('clean after integration', {}, b''),
            ('unstaged documentation', {documentation: 'edited'}, f' M {documentation}\n'.encode()),
            ('staged Rust', {rust: 'edited'}, f'M  {rust}\n'.encode()),
            ('untracked tool input', {tool: 'new'}, f'?? {tool}\n'.encode()),
            ('unstaged Rust and tool', {rust: 'edited', tool: 'new'}, f' M {rust}\n?? {tool}\n'.encode()),
            ('pending vocabulary and documentation', {documentation: 'edited', vocabulary: 'edited'},
             f' M {documentation}\n M {vocabulary}\n'.encode()),
        )
        for state, edits, status in states:
            with self.subTest(state=state):
                for relative, contents in edits.items():
                    (self.root / relative).write_text(contents + '\n', encoding='utf-8')
                if state == 'staged Rust':
                    git(self.root, 'add', '--', rust)
                observed = git(self.root, 'status', '--porcelain', '--untracked-files=all')
                self.assertEqual(observed.replace(b'\r\n', b'\n'), status)
                for flags in COMMIT_FORMS:
                    expected = ['[PLAN] Preview only; no checks or tests will run.']
                    for phase, name, command in commit_inventory(ordinary=bool(flags),
                                                                  run_directory='<coverage-run-dir>'):
                        if phase == 'Coverage' and name == ORDINARY_TEST_GROUP:
                            expected.append('[PLAN] Coverage artifacts: a fresh run directory under .agent/tmp/coverage/')
                        expected.extend((f'  {phase}: {name}', '    ' + subprocess.list2cmdline(command)))
                    with (self.subTest(flags=flags),
                          patch.object(verify, 'collect_changes', side_effect=AssertionError('Commit read changed paths')),
                          patch.object(verify, 'execute_command') as execute,
                          contextlib.redirect_stdout(io.StringIO()) as output):
                        self.assertEqual(verify.main(['commit', *flags, '--plan']), 0)
                    execute.assert_not_called()
                    self.assertEqual(output.getvalue().splitlines(), expected)
                    self.assertFalse((self.root / '.agent').exists())
                if tool in edits:
                    (self.root / tool).unlink()
                git(self.root, 'restore', '--source=HEAD', '--staged', '--worktree', '--',
                    documentation, rust, vocabulary)

    def test_commit_executes_each_advertised_group_once(self):
        self.prepare_profile_checkout()
        source = self.root / 'crates/cpu/src/lib.rs'
        source.parent.mkdir(parents=True, exist_ok=True)
        source.write_text('pub fn value() -> u8 { 1 }\n', encoding='utf-8')
        git(self.root, 'add', '.')
        git(self.root, 'commit', '--quiet', '-m', 'Add fixed profile fixtures')
        coverage = self.root / '.agent/tmp/coverage'
        for pending in (False, True):
            if pending:
                source.write_text('pub fn value() -> u8 { 2 }\n', encoding='utf-8')
            self.assertEqual(bool(git(self.root, 'status', '--porcelain', '--untracked-files=no')), pending)
            results = self.root / 'commit-results' if pending else None
            options = ['--results-dir', str(results)] if results is not None else []
            for flags in COMMIT_FORMS:
                before = set(coverage.glob('*'))
                with (self.subTest(pending=pending, flags=flags),
                      patch.object(verify, 'collect_changes', side_effect=AssertionError('Commit read changed paths')),
                      patch.object(verify, 'execute_command', return_value=(0, 'ok', 0.25)) as execute,
                      contextlib.redirect_stdout(io.StringIO()) as output):
                    self.assertEqual(verify.main(['commit', *flags, *options]), 0, output.getvalue())
                new_runs = set(coverage.glob('*')) - before
                if flags:
                    self.assertEqual(new_runs, set())
                    self.assertNotIn('WITH coverage instrumentation', output.getvalue())
                    groups = commit_inventory(ordinary=True, results=results)
                else:
                    run_directory, = new_runs
                    self.assertTrue(run_directory.is_dir())
                    groups = commit_inventory(run_directory=run_directory, results=results)
                self.assertEqual([call.args[0] for call in execute.call_args_list],
                                 [command for _, _, command in groups])
                self.assertIn(f'[TIMING] {len(groups)} executed', output.getvalue())
                self.assert_profile_report(output.getvalue(), groups)

    def test_fps_preview_keeps_private_settings_inherited_and_runs_nothing(self):
        results = self.root / 'fps-check'
        private = {'AMIGA_FPS_BROWSER_EXECUTABLE': 'private browser path'}
        with patch.dict(os.environ, private), patch.object(verify, 'execute_command') as execute, \
             contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(verify.main(['test', 'fps', 'mixed_load_fps', 'all',
                                          '--results-dir', str(results), '--plan']), 0)
        execute.assert_not_called()
        self.assertEqual(output.getvalue().splitlines(), [
            '[PLAN] Preview only; no checks or tests will run.',
            f"[PLAN] Verifier logs: {results / 'verify'}",
            '  Performance: Mixed Load FPS (MX-FPS-01/native, MX-FPS-02/native, MX-FPS-03/browser, MX-FPS-04/browser)',
            '    ' + subprocess.list2cmdline([*FPS_COMMAND, 'all', str(results)]),
        ])
        self.assertFalse(results.exists())

    def test_commit_uses_current_performance_process_failure(self):
        self.prepare_profile_checkout()
        coverage = self.root / '.agent/tmp/coverage'
        for flags in COMMIT_FORMS:
            for name, failing, code in ((ENGINE_FPS_GROUP, ENGINE_FPS_COMMAND, 1),
                                        (COMPONENT_PERFORMANCE_GROUP, COMPONENT_PERFORMANCE_COMMAND, 1),
                                        (COMPONENT_PERFORMANCE_GROUP, COMPONENT_PERFORMANCE_COMMAND, 2)):
                before = set(coverage.glob('run-*'))

                def substitute(command, overrides, **options):
                    return code if command == failing else 0, 'child result', 0.25

                with (self.subTest(flags=flags, name=name, code=code),
                      patch.object(verify, 'execute_command', side_effect=substitute) as execute,
                      contextlib.redirect_stdout(io.StringIO()) as output):
                    self.assertEqual(verify.main(['commit', *flags]), 1, output.getvalue())
                    new_runs = set(coverage.glob('run-*')) - before
                    if flags:
                        self.assertEqual(new_runs, set())
                        inventory = commit_inventory(ordinary=True)
                    else:
                        run_directory, = new_runs
                        inventory = commit_inventory(run_directory=run_directory)
                    self.assertEqual([call.args[0] for call in execute.call_args_list],
                                     [command for _, _, command in inventory])
                    self.assert_profile_report(output.getvalue(), inventory, failed=(name,))

    def test_milestone_checks_fixed_rom_when_the_game_group_runs(self):
        self.prepare_profile_checkout()
        self.assertNotEqual(Path.cwd(), self.root)
        rom = self.root / ROM_PATH
        write_manifest(self.root)
        decoy = self.root / 'decoy.rom'
        decoy.write_bytes(bytes(262144))

        def substitute(command, overrides, **options):
            if command != GAME_FPS_COMMAND:
                return 0, 'ok', 0.25
            self.assertEqual(overrides, {})
            with contextlib.redirect_stdout(io.StringIO()) as child:
                code = verify.main(command[2:])
            return code, child.getvalue().strip(), 0.25

        for contents, issue in (
            (None, 'The file is missing or unreadable'),
            (bytes(262143), 'Found 262143 bytes'),
            (bytes(262145), 'Found 262145 bytes'),
            (MATCHING_ROM, None),
            (ALTERED_ROM, 'SHA-256 checksum failed'),
        ):
            with (
                self.subTest(issue=issue, input_start=contents[:1] if contents else None),
                patch.dict(os.environ, {'AMIGA_FPS_KICKSTART_ROM': str(decoy),
                                        'AMIGA_FPS_BROWSER_EXECUTABLE': ''}),
                patch.object(fps, 'REPO_ROOT', self.root),
                patch.object(fps, 'run_measurement', return_value=0) as benchmark,
                patch.object(fps, 'command') as build,
                patch.object(fps, 'measure') as measure,
                patch.object(verify, 'execute_command', side_effect=substitute) as execute,
                contextlib.redirect_stdout(io.StringIO()) as output,
            ):
                if contents is not None:
                    rom.write_bytes(contents)
                self.assertEqual(verify.main(['milestone']), int(issue is not None), output.getvalue())
                self.assertEqual([call.args[0] for call in execute.call_args_list[-2:]],
                                 [GAME_FPS_COMMAND, [*FLOPPY_FPS_COMMAND, 'milestone']])
                report = self.read_diagnostic_report(output.getvalue())
                if issue is None:
                    benchmark.assert_called_once()
                    self.assertEqual(benchmark.call_args.args[1].kickstart_rom, rom.resolve())
                    self.assertEqual(benchmark.call_args.args[1].kickstart_bytes, MATCHING_ROM)
                    self.assertEqual(benchmark.call_args.kwargs, {'scope': 'game'})
                    self.assertRegex(report, rf'\| {re.escape(GAME_FPS_GROUP)} \| .* \| executed \|')
                else:
                    benchmark.assert_not_called()
                    build.assert_not_called()
                    measure.assert_not_called()
                    console = output.getvalue()
                    self.assertIn('tests/kickstarts/kickstart-1.3.rom', console)
                    self.assertIn('262144-byte Kickstart 1.3 ROM', console)
                    self.assertIn('tests/kickstarts/manifest.json', console)
                    self.assertIn(issue, console)
                    self.assertNotIn(str(rom), console)
                    self.assertNotIn(str(decoy), console)
                    self.assertRegex(report, rf'\| {re.escape(GAME_FPS_GROUP)} \| .* \| failed \|')

    def assert_missing_suite_fails_only_its_profile(self, owner, other, name, suite):
        self.prepare_profile_checkout()
        (self.root / suite).rmdir()
        for form in COMMIT_FORMS if owner == 'commit' else ((),):
            for flags in (form, (*form, '--plan')):
                with (self.subTest(profile=owner, flags=flags),
                      patch.object(verify, 'execute_command') as execute,
                      contextlib.redirect_stderr(io.StringIO()) as diagnostics,
                      self.assertRaises(SystemExit) as status):
                    verify.main([owner, *flags])
                self.assertEqual(status.exception.code, 2)
                execute.assert_not_called()
                self.assertIn(f'{name}: Python test directory does not exist: {suite}', diagnostics.getvalue())
                self.assertFalse((self.root / '.agent/tmp/coverage').exists())

        for flags in COMMIT_FORMS if other == 'commit' else ((),):
            with (self.subTest(profile=other, flags=flags),
                  patch.object(verify, 'execute_command', return_value=(0, 'ok', 0.25)) as execute,
                  contextlib.redirect_stdout(io.StringIO()) as output):
                self.assertEqual(verify.main([other, *flags]), 0, output.getvalue())
            if other == 'milestone':
                groups = milestone_inventory()
            elif flags:
                groups = commit_inventory(ordinary=True)
            else:
                run_directory, = (self.root / '.agent/tmp/coverage').glob('run-*')
                groups = commit_inventory(run_directory=run_directory)
            self.assertEqual([call.args[0] for call in execute.call_args_list],
                             [command for _, _, command in groups])
            self.assert_profile_report(output.getvalue(), groups)

    def test_missing_milestone_suite_fails_only_milestone_selection(self):
        self.assert_missing_suite_fails_only_its_profile('milestone', 'commit', 'PDF conversion contracts',
                                                       'tools/bootstrap/pdf-to-markdown/tests')

    def test_missing_commit_suite_fails_only_commit_selection(self):
        self.assert_missing_suite_fails_only_its_profile('commit', 'milestone', 'Artifact report contracts',
                                                       'tools/artifacts/tests')

    def test_commit_rejects_empty_standard_harness(self):
        harness = self.prepare_profile_checkout()
        for target in STANDARD_TARGETS:
            (harness / f'{target}.rs').unlink()
        self.assertEqual(selected('test runner standard'), [])
        for form in COMMIT_FORMS:
            for flags in (form, (*form, '--plan')):
                with (self.subTest(flags=flags), patch.object(verify, 'execute_command') as execute,
                      contextlib.redirect_stderr(io.StringIO()) as diagnostics,
                      self.assertRaises(SystemExit) as status):
                    verify.main(['commit', *flags])
                self.assertEqual(status.exception.code, 2)
                execute.assert_not_called()
                self.assertIn('No standard harness test targets in crates/test_runner/tests', diagnostics.getvalue())
                self.assertFalse((self.root / '.agent/tmp/coverage').exists())

    def test_milestone_reports_python_test_and_launcher_failures_and_runs_later_groups(self):
        self.prepare_profile_checkout()
        native = verify.execute_command
        name = 'Book review contracts'
        outcomes = (
            ((7, 'Book review tests failed', 0.25), 'Book review tests failed'),
            (FileNotFoundError('launcher unavailable'), 'Cannot launch command: launcher unavailable'),
        )
        with patch.object(sys, 'platform', 'win32'):
            groups = milestone_inventory()
            book, = (command for _, group, command in groups if group == name)

            def substitute(command, overrides, **options):
                if command == book:
                    return native(command, overrides, **options)
                return 0, 'ok', 0.25

            for outcome, detail in outcomes:
                with (self.subTest(detail=detail),
                      patch.object(execution, 'run_cmd', side_effect=[outcome]) as launch,
                      patch.object(verify, 'execute_command', side_effect=substitute) as execute,
                      contextlib.redirect_stdout(io.StringIO()) as output):
                    self.assertEqual(verify.main(['milestone']), 1, output.getvalue())
                launch.assert_called_once()
                self.assertEqual(launch.call_args.args[0], book)
                self.assertEqual([call.args[0] for call in execute.call_args_list],
                                 [command for _, _, command in groups])
                self.assertIn(f'[FAIL] {name}', output.getvalue())
                self.assertIn(detail, output.getvalue())
                self.assert_profile_report(output.getvalue(), groups, failed=(name,))

    def test_commit_reports_launcher_failure_and_runs_later_verification_groups(self):
        self.prepare_profile_checkout()
        native = verify.execute_command
        name = 'Artifact report contracts'
        groups = commit_inventory()
        missing, = (command for _, group, command in groups if group == name)

        def substitute(command, overrides, **options):
            if command == missing:
                return native(command, overrides, **options)
            return 0, 'ok', 0.25

        with patch.object(execution, 'run_cmd', side_effect=FileNotFoundError('launcher unavailable')) as launch, \
             patch.object(verify, 'execute_command', side_effect=substitute) as execute, \
             contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(verify.main(['commit']), 1, output.getvalue())
        self.assertEqual(launch.call_args.args[0], missing)
        run_directory, = (self.root / '.agent/tmp/coverage').glob('run-*')
        self.assertEqual([call.args[0] for call in execute.call_args_list],
                         [command for _, _, command in commit_inventory(run_directory=run_directory)])
        self.assertIn(f'[FAIL] {name} (0.00s): Cannot launch command: launcher unavailable', output.getvalue())
        self.assert_commit_report(output.getvalue(), failed=(name,))

    def test_commit_gate_failure_finishes_its_phase_and_reports_later_phases_missing(self):
        self.prepare_profile_checkout()
        groups = commit_inventory()
        for failing in ('Architecture Rules', 'Clippy Invariants', 'WebAssembly build'):
            with self.subTest(failing=failing):
                phase, command = next((phase, command) for phase, name, command in groups if name == failing)
                expected = groups[:5] if phase == 'Preflight' else groups[:7]

                def substitute(actual, overrides, **options):
                    return int(actual == command), 'child result', 0.25

                with patch.object(verify, 'execute_command', side_effect=substitute) as execute, \
                     contextlib.redirect_stdout(io.StringIO()) as output:
                    self.assertEqual(verify.main(['commit']), 1, output.getvalue())
                self.assertEqual([call.args[0] for call in execute.call_args_list],
                                 [command for _, _, command in expected])
                self.assert_commit_report(output.getvalue(), failed=(failing,),
                                          missing=[name for _, name, _ in groups[len(expected):]])

    def test_ordinary_commit_preserves_coverage_and_continues_after_nextest_failure(self):
        self.prepare_profile_checkout()
        coverage = self.root / '.agent/tmp/coverage'
        previous = coverage / 'run-earlier'
        previous.mkdir(parents=True)
        report = previous / 'coverage.json'
        report.write_bytes(b'earlier coverage')
        groups = commit_inventory(ordinary=True)

        for outcome in ((100, 'one test failed', 0.25), (1, 'no tests selected', 0.25)):
            def substitute(command, overrides, **options):
                return outcome if command == ORDINARY_NEXTEST_COMMAND else (0, 'ok', 0.25)

            with (self.subTest(detail=outcome[1]),
                  patch.object(verify, 'execute_command', side_effect=substitute) as execute,
                  contextlib.redirect_stdout(io.StringIO()) as output):
                self.assertEqual(verify.main(['commit', '--no-coverage']), 1, output.getvalue())
            self.assertEqual([call.args[0] for call in execute.call_args_list],
                             [command for _, _, command in groups])
            self.assertIn(f'[FAIL] {ORDINARY_TEST_GROUP} (0.25s): {outcome[1]}', output.getvalue())
            self.assertIn('[FAIL] commit verification', output.getvalue())
            self.assert_profile_report(output.getvalue(), groups, failed=(ORDINARY_TEST_GROUP,))
            self.assertEqual(list(coverage.iterdir()), [previous])
            self.assertEqual(report.read_bytes(), b'earlier coverage')

    def test_commit_coverage_export_failure_retains_old_reports_and_runs_verification(self):
        self.prepare_profile_checkout()
        coverage = self.root / '.agent/tmp/coverage'
        previous = coverage / 'run-earlier'
        previous.mkdir(parents=True)
        artifacts = [previous / name for name in ('coverage.json', 'summary.json', 'gaps.md')]
        for artifact in artifacts:
            artifact.write_bytes(b'earlier coverage')

        def substitute(command, overrides, **options):
            if command[1:3] == [COVERAGE_LAUNCHER, 'export']:
                return 1, 'export failed', 0.25
            return 0, 'ok', 0.25

        with patch.object(verify, 'execute_command', side_effect=substitute) as execute, \
             contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(verify.main(['commit']), 1, output.getvalue())
        run_directory, = (path for path in coverage.glob('run-*') if path != previous)
        groups = commit_inventory(run_directory=run_directory)
        summary = 'Ordinary crate coverage summary'
        self.assertEqual([call.args[0] for call in execute.call_args_list],
                         [command for _, name, command in groups if name != summary])
        self.assertEqual([artifact.read_bytes() for artifact in artifacts], [b'earlier coverage'] * 3)
        self.assertFalse(any((run_directory / artifact.name).exists() for artifact in artifacts))
        self.assert_commit_report(output.getvalue(), failed=('Export ordinary crate coverage',), missing=(summary,))

    def test_coverage_passes_each_step_its_own_retained_run_directory(self):
        self.prepare_profile_checkout()
        attempts = []

        def substitute(command, overrides, **options):
            directory = Path(command[command.index('--run-dir') + 1])
            if command[1:3] == [COVERAGE_LAUNCHER, 'test']:
                self.assertEqual(list(directory.iterdir()), [])
                attempts.append(directory)
                (directory / 'test-marker').write_text(str(len(attempts)), encoding='utf-8')
            else:
                self.assertEqual(directory, attempts[-1])
                self.assertEqual((directory / 'test-marker').read_text(encoding='utf-8'), str(len(attempts)))
            return 0, 'ok', 0.25

        with patch.object(verify, 'execute_command', side_effect=substitute) as execute, \
             contextlib.redirect_stdout(io.StringIO()) as output:
            for _ in range(2):
                self.assertEqual(verify.main(['test', 'coverage', 'workspace']), 0, output.getvalue())
        self.assertEqual(len(set(attempts)), 2)
        self.assertEqual([call.args[0] for call in execute.call_args_list],
                         [command for directory in attempts
                          for _, _, command in coverage_inventory(run_directory=directory)])
        self.assertEqual([(path / 'test-marker').read_text(encoding='utf-8') for path in attempts], ['1', '2'])

    def test_diagnostic_interrupt_retains_completed_and_interrupted_commands(self):
        (self.root / '.gitignore').write_text('.agent/tmp/\n', encoding='utf-8')
        with patch.object(verify, 'execute_command', side_effect=[(0, 'ok', 1.25), KeyboardInterrupt()]) as execute, contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(verify.main(['test', 'python']), 130)
        self.assertEqual(execute.call_count, 2)
        report = self.read_diagnostic_report(output.getvalue())
        self.assertIn('tools/verify/tests -q | executed | 1.250 |', report)
        self.assertIn('tools/telemetry/tests -q | interrupted |', report)
        self.assertIn('Verification interrupted', output.getvalue())

    def test_diagnostic_command_error_preserves_completed_measurement(self):
        (self.root / '.gitignore').write_text('.agent/tmp/\n', encoding='utf-8')
        for error in (OSError('command unavailable'), RuntimeError('command unavailable')):
            with self.subTest(error=type(error).__name__), patch.object(verify, 'execute_command', side_effect=[(0, 'ok', 1.25), error]) as execute, contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(verify.main(['test', 'python']), 1)
            self.assertEqual(execute.call_count, 2)
            report = self.read_diagnostic_report(output.getvalue())
            self.assertIn('tools/verify/tests -q | executed | 1.250 |', report)
            self.assertIn('tools/telemetry/tests -q | failed |', report)
            self.assertIn('Diagnostic execution failed: command unavailable', output.getvalue())

    def test_diagnostic_coverage_test_failure_retains_pending_scopes(self):
        with patch.object(verify, 'execute_command', return_value=(1, 'test failed', 2)) as execute, contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(verify.main(['test', 'coverage', 'workspace']), 1)
        execute.assert_called_once()
        run_directory, = (self.root / '.agent/tmp/coverage').glob('run-*')
        groups = coverage_inventory(run_directory=run_directory)
        self.assertEqual(execute.call_args.args[0], groups[0][2])
        report = self.assert_profile_report(output.getvalue(), groups, failed=(ORDINARY_TEST_GROUP,),
                                            missing=[name for _, name, _ in groups[1:]])
        self.assertIn(f'{COVERAGE_LAUNCHER} test --workspace --exclude test_runner --run-dir '
                      f'{run_directory.relative_to(self.root).as_posix()} | failed | 2.000 |', report)

    def test_diagnostic_report_publication_failure_exits_without_receipt(self):
        original_open = Path.open

        def fail_report_open(path, mode='r', *args, **kwargs):
            if path.name == REPORT_NAME and mode == 'xb':
                raise OSError('write unavailable')
            return original_open(path, mode, *args, **kwargs)
        for failure, message in ((patch.object(Path, 'open', fail_report_open), 'write unavailable'), (patch.object(timing_report, 'git', side_effect=RuntimeError('revision unavailable')), 'revision unavailable')):
            with self.subTest(message=message), failure, patch.object(verify, 'execute_command', return_value=(0, 'ok', 4)) as execute, contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(verify.main(['check', 'english']), 2)
            execute.assert_called_once()
            self.assertIn(f'Cannot write timing report: {message}', output.getvalue())
            self.assertNotIn('[TIMING] Report SHA-256:', output.getvalue())
            self.assertNotIn('[TIMING] Report generation:', output.getvalue())
            diagnostics = self.root / '.agent/tmp/verification/diagnostics'
            self.assertEqual(list(diagnostics.glob(f'*/{REPORT_NAME}')), [])

    def test_inventory_runs_without_candidate_generation(self):
        for success in (True, False):
            with self.subTest(success=success), patch.object(verify, 'execute_command', return_value=(int(not success), 'result', 0)) as execute, contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(verify.main(['runner', 'bench', 'inventory']), 0 if success else 1)
            self.assertEqual(execute.call_count, 1)
            self.assertEqual(execute.call_args_list[0].args[0][:2], ['cargo', 'bench'])
            self.assertFalse((self.root / '.agent/tmp/verification/diagnostics').exists())

    def test_unrelated_changes_execute_no_python_contracts(self):
        with patch.object(verify, 'collect_changes', return_value={'crates/cpu/src/state.rs'}), patch.object(verify, 'execute_command') as execute:
            with contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(verify.main(['test', 'python']), 0)
        execute.assert_not_called()
        self.assertIn('inputs are unchanged', output.getvalue())
        self.assertFalse((self.root / '.agent/tmp/verification/diagnostics').exists())

    def test_python_diagnostics_follow_capture_edits_or_explicit_filters(self):
        suite = 'tools/telemetry/tests'
        source = self.root / 'tools/telemetry/capture.py'
        (self.root / suite).mkdir(parents=True)
        source.write_text('baseline\n', encoding='utf-8')
        git(self.root, 'add', '--', source.relative_to(self.root).as_posix())
        git(self.root, 'commit', '--quiet', '-m', 'Add capture fixture')
        self.assertEqual(git(self.root, 'status', '--porcelain'), b'')
        with patch.object(selection, 'REPO_ROOT', self.root), \
             patch.object(verify, 'execute_command', return_value=(0, 'ok', 0)) as execute, \
             contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(verify.main(['test', 'python']), 0)
            execute.assert_not_called()
            self.assertIn('inputs are unchanged', output.getvalue())
            self.assertEqual(verify.main(['test', 'python', 'directory', suite,
                                          'file', 'test_capture.py', 'case', 'capture']), 0)
            runner = [sys.executable, 'tools/verify/run_tests.py', '-s', suite, '-q']
            self.assertEqual([call.args[0] for call in execute.call_args_list],
                             [[*runner, '-p', 'test_capture.py', '-k', 'capture']])
            source.write_text('edited\n', encoding='utf-8')
            self.assertEqual(verify.main(['test', 'python']), 0)
            self.assertEqual(execute.call_count, 2)
            self.assertEqual(execute.call_args.args[0], runner)

    def test_python_diagnostics_can_run_milestone_suites_before_milestone(self):
        self.prepare_profile_checkout()
        source = self.root / 'tools/bootstrap/conversion/client.py'
        source.write_text('baseline\n', encoding='utf-8')
        git(self.root, 'add', '.')
        git(self.root, 'commit', '--quiet', '-m', 'Add conversion fixture')
        self.assertEqual(git(self.root, 'status', '--porcelain'), b'')
        book = 'tools/bootstrap/book-to-markdown'
        with (patch.object(verify, 'execute_command', return_value=(0, 'ok', 0.25)) as execute,
              contextlib.redirect_stdout(io.StringIO()) as output):
            self.assertEqual(verify.main(['test', 'python', 'directory', f'{book}/tests']), 0,
                             output.getvalue())
            self.assertEqual([call.args[0] for call in execute.call_args_list],
                             [[sys.executable, f'{book}/run_tests.py']])
            execute.reset_mock()

            source.write_text('edited\n', encoding='utf-8')
            self.assertEqual(verify.main(['test', 'python']), 0, output.getvalue())
        runner = [sys.executable, 'tools/verify/run_tests.py', '-s']
        self.assertEqual([call.args[0] for call in execute.call_args_list], [
            [*runner, 'tools/bootstrap/conversion/tests', '-q'],
            [*runner, 'tools/bootstrap/html-to-markdown/tests', '-q'],
            [*runner, 'tools/bootstrap/pdf-to-markdown/tests', '-q'],
            [sys.executable, f'{book}/run_tests.py'],
        ])

    def test_plan_never_executes_commands(self):
        with patch.object(verify, 'execute_command') as execute:
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(verify.main(['check', 'architecture', '--plan']), 0)
            execute.assert_not_called()
if __name__ == '__main__':
    unittest.main()
