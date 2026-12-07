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
from verifier_fixtures import copy_verifier_cli
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from cli import parse_args
from commands import select_phases
import verify
import commands as selection
import execution
from fps.selection import CASES as FPS_CASES
import component_performance
import commit_handoff
import performance_batch
sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.repository import git
from timing_report import REPORT_NAME
import timing_report
from tools.artifacts.tests.test_verification_case_report import ignore_archive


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
    ('Application and repository contracts', 'tools/tests'),
    ('Worktree contracts', 'tools/worktree/test'),
    ('Test launcher contracts', 'tools/test_launchers/tests'),
    ('Kickstart copy contracts', 'tests/kickstarts/tests'),
    ('Vigilante checkpoint contracts', 'tests/e2e/vigilante'),
    ('Floppy media contracts', 'tests/media'),
    ('FPS contracts', 'tests/fps'),
    ('Design vault contracts', 'tools/scripts/tests'),
    ('Roadmap checker contracts', 'tools/skills/tests'),
)
PYTHON_GROUPS = (*MILESTONE_PYTHON_GROUPS, *COMMIT_PYTHON_GROUPS)
FULL_SINGLESTEP_ENV = {'SINGLESTEP_FULL': '1', 'SINGLESTEP_LIMIT': 'all'}
FPS_COMMAND = [sys.executable, 'tools/verify/verify.py', '--_fps', 'check']
WEB_BUILD_GROUP = 'WebAssembly build'
WEB_BUILD_COMMAND = [sys.executable, 'tools/app.py', 'browser', 'build']
BROWSER_OBSERVATION_BUILD = 'Browser observation build'
BROWSER_OBSERVATION_COMMAND = [sys.executable, 'tests/e2e/browser_support.py', 'build']
BROWSER_COMMANDS = (
    ('disk-write-back Browser disk write-back',
     [sys.executable, 'tests/e2e/browser_disk_write_back/test_disk_write_back.py', '--visible']),
    ('worker-runtime Browser worker runtime',
     [sys.executable, 'tests/e2e/browser_worker_runtime/test_worker_runtime.py', '--visible']),
)
NATIVE_CASES = (
    ('APP-01 Workbench', 'workbench/test_workbench_file_copy.py', 'workbench'),
    ('APP-02 X-Copy', 'xcopy/test_xcopy_doscopy.py', 'xcopy'),
    ('EXT-06 Vigilante', 'vigilante/test_vigilante_title_and_ram.py', 'vigilante'),
)
STANDARD_TARGETS = ('test_benchmark_workloads', 'test_singlestep_mutations',
                    'test_singlestep_overrides', 'test_transactions')
COMMIT_FORMS = ((), ('--no-coverage',))
COVERAGE_LAUNCHER = 'tools/verify/coverage_run.py'
ORDINARY_TEST_GROUP = 'All ordinary crate tests'
ORDINARY_NEXTEST_COMMAND = ['cargo', 'nextest', 'run', '--no-fail-fast', '--workspace', '--exclude',
                            'cpu_tests', '--config-file', '.config/nextest.toml', '--profile', 'default',
                            '--retries', '0', '--no-tests', 'fail']


def native_command(target, case):
    return [sys.executable, f'tests/e2e/{target}']


def python_inventory(suites):
    groups = []
    for name, directory in suites:
        command = [sys.executable, 'tools/verify/run_tests.py', '-s', directory, '-q']
        if name == 'Book review contracts':
            command = [sys.executable, 'tools/bootstrap/book-to-markdown/run_tests.py']
        groups.append(('Verification', name, command))
    return groups


def coverage_inventory(package=None, run_directory=None):
    scope = ['-p', package] if package else ['--workspace', '--exclude', 'cpu_tests']
    report_scope = ['--package', package] if package else []
    directory = ['--run-dir', str(run_directory)] if run_directory is not None else []
    return [
        ('Coverage', 'Ordinary crate tests' if package else ORDINARY_TEST_GROUP,
         [sys.executable, COVERAGE_LAUNCHER, 'test', *scope, *directory]),
        ('Coverage', 'Export ordinary crate coverage', [sys.executable, COVERAGE_LAUNCHER, 'export', *directory]),
        ('Coverage', 'Ordinary crate coverage summary',
         [sys.executable, 'tools/verify/coverage_report.py', *report_scope, *directory]),
    ]


def successful_profile_command(command, overrides, **options):
    if "tools/verify/coverage_report.py" in command:
        directory = Path(command[command.index("--run-dir") + 1])
        for name in commit_handoff.COVERAGE_FILES:
            content = '{"data":[{}]}\n' if name.endswith('.json') else '# Ordinary Rust coverage gaps\n'
            (directory / name).write_text(content, encoding='utf-8')
    return 0, 'ok', 0.25


class SyntheticBenchmark:
    def evidence_inputs(self, case):
        return {"artifact": "unchanged benchmark"}

    def run_case(self, case):
        return {"case_id": case if isinstance(case, str) else case.id,
                "inputs": self.evidence_inputs(case), "verdict": "passed",
                "raw": [0, 1000000000]}


def synthetic_backends(directory, cases, calibration, report):
    return {"fps": SyntheticBenchmark(), "component": SyntheticBenchmark()}


def commit_inventory(*, ordinary=False, run_directory=None):
    python = sys.executable
    checks = 'tools/verify/check'
    rust_tests = ([('Rust tests', ORDINARY_TEST_GROUP, ORDINARY_NEXTEST_COMMAND)] if ordinary
                  else coverage_inventory(run_directory=run_directory))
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
         ['cargo', 'test', '--no-fail-fast', '-p', 'cpu_tests',
          '--test', 'test_benchmark_workloads', '--test', 'test_singlestep_mutations',
          '--test', 'test_singlestep_overrides', '--test', 'test_transactions', '--', '--quiet']),
        ('Verification', 'Full SingleStepTests',
         [sys.executable, 'tools/verify/run_singlestep.py', '--profile', 'verification']),
        *python_inventory(COMMIT_PYTHON_GROUPS),
    ]


def milestone_inventory(results=None):
    sweep = [sys.executable, 'tools/verify/unused_public_workspace.py']
    if results is not None:
        sweep += ['--results-dir', str(results)]
    native = [
        ('Windows native applications', name, native_command(target, case))
        for name, target, case in NATIVE_CASES
    ] if sys.platform == 'win32' else []
    return [
        ('Preflight', 'Workspace unused public Rust functions', sweep),
        *python_inventory(MILESTONE_PYTHON_GROUPS),
        *native,
        ('Build checks', WEB_BUILD_GROUP, WEB_BUILD_COMMAND),
        ('Build checks', BROWSER_OBSERVATION_BUILD, BROWSER_OBSERVATION_COMMAND),
        *(('Browser integration', name, command) for name, command in BROWSER_COMMANDS),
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
            for command in ('commit [--no-coverage]', 'milestone\n', 'verify.py bench fps measure suite mixed-load', 'crate NAME [suite NAME] [case FILTER]', 'python directory PATH [file PATTERN] [case FILTER]', 'singlestep [case FILTER] [profile PROFILE] [full | sample N]', 'architecture [case FILTER]', 'english [files PATH... | removals PATH]', 'analyze|update-current RUN_DIRECTORY',
                            'check unused dependencies\n', 'check unused dependencies crate cpu\n',
                            'check unused public crate cpu\n'):
                self.assertIn(command, help_text)
            help_text = ' '.join(help_text.split())
            self.assertIn('registered commit Python suites', help_text)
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
        commands = selected('test rust crate cpu_tests suite test_singlestep case test_sub')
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

    def cpu_tests_build_compiles_test_and_benchmark_targets_without_execution(self):
        commands = selected('runner build')
        self.assertEqual(len(commands), 1)
        self.assertEqual(commands[0][1], ['cargo', 'test', '--release', '--no-run', '-p', 'cpu_tests', '--tests', '--benches'])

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
            ('tests/media/test_floppy_copy_media.py', ('Floppy media contracts',)),
            ('tests/e2e/vigilante/test_vigilante_checkpoint_validation.py', ('Vigilante checkpoint contracts', 'Floppy media contracts')),
            ('tests/e2e/vigilante/test_vigilante_title_and_ram.py', ('Vigilante checkpoint contracts', 'Floppy media contracts')),
            ('tests/e2e/floppy_copy_media.py', ('Vigilante checkpoint contracts', 'Floppy media contracts')),
            ('tests/apps/manifest.json', ('Verification CLI contracts', 'Vigilante checkpoint contracts',
                                          'Floppy media contracts')),
            ('tests/kickstarts/kickstart_copy.py', ('Kickstart copy contracts', 'Vigilante checkpoint contracts',
                                                    'Floppy media contracts')),
            ('tests/fps/mixed_load_fps/native/engine.py', ('FPS contracts',)),
            ('tests/fps/mixed_load_fps/suite.py', ('FPS contracts',)),
            ('tools/skills/check_roadmap.py', ('Verification CLI contracts', 'Roadmap checker contracts')),
            ('tools/verify/audit_semantic_sync.py', ('Verification CLI contracts',)),
            ('tools/scripts/audit_vault.py', ('Verification CLI contracts', 'Design vault contracts')),
            ('tools/worktree/test/test_worktree.py', ('Worktree contracts',)),
            ('tools/tests/test_repository.py', ('Application and repository contracts',)),
            ('tools/tests/test_app.py', ('Application and repository contracts',)),
            ('tools/tests/test_web.py', ('Application and repository contracts',)),
            ('examples/disk-patrol/Disk Patrol/game.json', ('Application and repository contracts',)),
        ):
            with self.subTest(path=path):
                self.assertEqual(tuple(name for name, _, _ in selected('test python changed', [path])), suites)

    def test_default_python_selects_consumers_of_root_ignore_rules(self):
        changes = ['.gitignore']
        consumers = {'Verification CLI contracts', 'Workflow capture contracts',
                     'Application and repository contracts'}
        self.assertEqual({name for name, _, _ in selected('test python changed', changes)}, consumers)

    def test_full_and_sampled_silicon_runs_override_inherited_selection(self):
        commands = selected('test runner singlestep case test_add_b sample 500')
        self.assertEqual(commands[0][2], {'SINGLESTEP_FULL': '0', 'SINGLESTEP_LIMIT': '500'})
        self.assertEqual(commands[0][1][-1], 'test_add_b')
        self.assertEqual(selected('test runner singlestep')[0][2], {'SINGLESTEP_FULL': '1', 'SINGLESTEP_LIMIT': 'all'})

    def test_commit_selects_one_full_singlestep_even_for_cpu_changes(self):
        for changes in ([], ['crates/cpu/src/cpu.rs'], ['Cargo.toml'], ['crates/cpu/tests/test_cpu_bus_cycles.rs'], ['docs/testing.md']):
            commands = selected('commit', changes)
            full, = (job for job in commands if 'tools/verify/run_singlestep.py' in job[1])
            self.assertEqual(full[0], 'Full SingleStepTests')
            self.assertEqual(full[2], FULL_SINGLESTEP_ENV)

    def test_commit_checks_obsidian_frontmatter_without_git_change_selection(self):
        for changes in ([], ['tools/verify/commands.py']):
            commands = selected('commit', changes)
            self.assertTrue(any((item[1][-1] == 'tools/verify/check/check_obsidian_frontmatter.py' for item in commands)))

    def test_commit_always_builds_the_browser_application(self):
        web = selected('check web')
        self.assertEqual(len(web), 1)
        self.assertEqual(web[0][0], 'WebAssembly build')
        self.assertEqual(web[0][1], [sys.executable, 'tools/app.py', 'browser', 'build'])
        for changes in ([], ['docs/testing.md'], ['crates/gui/src/app.rs'], ['Cargo.toml'], ['tools/web.py']):
            with self.subTest(changes=changes):
                commands = selected('commit', changes)
                self.assertEqual([item for item in commands if item[0] == 'WebAssembly build'], web)
        self.assertIn(web[0], selected('check all'))

    def test_standard_harness_keeps_explicit_ordinary_targets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            tests = root / 'crates/cpu_tests/tests'
            tests.mkdir(parents=True)
            for target in ('test_singlestep', 'test_reports'):
                (tests / f'{target}.rs').touch()
            with patch.object(selection, 'REPO_ROOT', root):
                commands = selection.harness_commands(['standard'])
            self.assertEqual(commands[0][1], ['cargo', 'test', '--no-fail-fast', '-p', 'cpu_tests',
                                              '--test', 'test_reports', '--', '--quiet'])

    def test_explicit_full_vector_selectors_are_equivalent(self):
        explicit, = selected('test runner singlestep full')
        self.assertEqual(explicit[2], FULL_SINGLESTEP_ENV)
        self.assertEqual(selected('test runner silicon')[0][1:], explicit[1:])

    def test_ordinary_cpu_wait_tests_remain_in_normal_selection(self):
        changes = ['crates/cpu/tests/test_cpu_bus_cycles.rs']
        unit, = selected('test rust unit', changes)
        self.assertEqual(unit[0], 'Tier 1 ordinary crate tests')
        self.assertEqual(unit[1][:2], ['cargo', 'test'])
        self.assertEqual(unit[1][unit[1].index('cpu') - 1], '-p')


    def test_legacy_mixed_load_fps_uses_the_shared_check_route(self):
        for group in ('all', 'engine', 'game'):
            with self.subTest(group=group):
                command, = selected(f'test fps mixed_load_fps {group}')
                self.assertEqual(command[1], [*FPS_COMMAND, 'mixed_load_fps', '-' if group == 'all' else group, 'both'])
        with self.assertRaisesRegex(ValueError, '--exact requires a focused Rust or SingleStep case'):
            selected('test fps mixed_load_fps all --exact')

    def test_fps_requires_a_target_and_group_in_that_order(self):
        for arguments in ('', 'engine', 'mixed_load_fps', 'floppy_fps', 'all', 'MX-FPS-02',
                          'mixed_load_fps MX-FPS-02', 'floppy FL-FPS-06', 'case MX-FPS-02',
                          'mixed_load_fps engine --platform desktop'):
            with self.subTest(arguments=arguments), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    parse_args(['test', 'fps', *arguments.split()])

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
        for sentence in ('test rust suite missing', 'test rust crate cpu crate gui', 'test python directory missing', 'test runner dma', 'test runner harness', 'test runner dma sample 50', 'test runner singlestep sample 0', 'test runner singlestep sample 50 full', 'check english case name', 'runner bench -- --quick', 'runner bench measure retry', 'runner bench duration-ms 0', 'runner bench series 0', 'runner bench case add/add_w_d1_d0 mnemonic ADD', 'runner bench measure filter ADD', 'runner bench measure unroll 500', 'runner bench measure passes 9', 'runner bench measure output reports', 'runner bench measure pin off', 'runner bench unroll'):
            with self.subTest(sentence=sentence), self.assertRaises(ValueError):
                selected(sentence)
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            parse_args(['milestone', 'dma'])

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
        for host in ('linux', 'win32'):
            with self.subTest(host=host), patch.object(sys, 'platform', host):
                results = self.root / '.agent/tmp/profile-test' / host
                groups = milestone_inventory(results)
                with (patch.object(verify, 'execute_command', return_value=(0, 'ok', 0.25)) as execute,
                      patch.object(verify, 'collect_changes', side_effect=AssertionError('Milestone read changed paths')),
                      patch.object(performance_batch, 'prepare_backends') as prepare,
                      patch.object(subprocess, 'check_output') as compiler_probe,
                      patch('urllib.request.urlopen') as release_probe,
                      contextlib.redirect_stdout(io.StringIO()) as output):
                    self.assertEqual(verify.main(['milestone', '--results-dir', str(results)]), 0,
                                     output.getvalue())
                prepare.assert_not_called()
                compiler_probe.assert_not_called()
                release_probe.assert_not_called()
                self.assertEqual([call.args for call in execute.call_args_list], [
                    (command, {}) for _, _, command in groups
                ])
                self.assert_profile_report(output.getvalue(), groups)

    def test_milestone_preview_leaves_all_checks_and_media_preparation_unexecuted(self):
        self.prepare_profile_checkout()
        results = self.root / 'reported'
        source = 'tools/bootstrap/conversion/client.py'
        (self.root / source).write_text('baseline\n', encoding='utf-8')
        git(self.root, 'add', '.')
        git(self.root, 'commit', '--quiet', '-m', 'Add integrated fixture changes')
        for changed in (False, True):
            if changed:
                (self.root / source).write_text('edited\n', encoding='utf-8')
            status = git(self.root, 'status', '--porcelain', '--untracked-files=all')
            self.assertEqual(status.replace(b'\r\n', b'\n'), f' M {source}\n'.encode() if changed else b'')
            for host in ('linux', 'win32'):
                with (self.subTest(changed=changed, host=host), patch.object(sys, 'platform', host),
                      patch.object(verify, 'collect_changes', side_effect=AssertionError('Milestone read changed paths')),
                      patch.object(verify, 'execute_command') as execute,
                      contextlib.redirect_stdout(io.StringIO()) as output):
                    expected = ['[PLAN] Preview only; no checks or tests will run.',
                                f"[PLAN] Verifier logs: {results / 'verify'}"]
                    for phase, name, command in milestone_inventory(results):
                        if name == WEB_BUILD_GROUP and host != 'win32':
                            expected.append('  [SKIP] The three native floppy cases run only on Windows.')
                        expected.extend((f'  {phase}: {name}', '    ' + subprocess.list2cmdline(command)))
                    self.assertEqual(verify.main(['milestone', '--results-dir', str(results), '--plan']), 0)
                    self.assertEqual(output.getvalue().splitlines(), expected)
                execute.assert_not_called()
                self.assertFalse(results.exists())
                self.assertFalse((self.root / '.agent').exists())

    def test_profiles_reject_the_obsolete_vector_selector_before_launch(self):
        for profile in ('commit', 'milestone'):
            for plan in ([], ['--plan']):
                with (self.subTest(profile=profile, plan=plan), patch.object(verify, 'execute_command') as execute,
                      contextlib.redirect_stderr(io.StringIO()) as errors, self.assertRaises(SystemExit) as exit):
                    verify.main([profile, 'singlestep', *plan])
                self.assertEqual(exit.exception.code, 2)
                self.assertIn('test cpu singlestep full', errors.getvalue())
                execute.assert_not_called()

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

    def test_milestone_requires_current_build_and_browser_suites(self):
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

    def test_milestone_reports_native_outcomes_and_runs_independent_cases(self):
        self.prepare_profile_checkout()
        expected = {target: (label, case) for label, target, case in NATIVE_CASES}
        scenarios = (
            ('workbench', 'tests/apps/workbench-1.3.adf: presence check failed.', True),
            ('xcopy', 'tests/apps/x-copy-1.2-19881001.adf: SHA-256 check failed.', True),
            ('workbench', 'Missing amitools==0.9.1', True),
            ('workbench', 'The copied file was absent after relaunch', False),
            ('vigilante', 'The title checkpoint did not yield a paused image', False),
            ('vigilante', 'The final Chip RAM SHA-256 differs from the reference', False),
            (None, None, False),
        )
        native = verify.execute_command
        for index, (failed, issue, fixture_failure) in enumerate(scenarios):
            with self.subTest(issue=issue):
                observed = []

                def substitute(command, overrides, **options):
                    observed.append(command)
                    name = command[1].removeprefix('tests/e2e/')
                    if name not in expected:
                        return 0, 'ok', 0.25
                    _, case = expected[name]
                    process = unittest.mock.MagicMock()
                    process.__enter__.return_value = process
                    process.stdout = [f'[INFO] Evidence directory: {case}-evidence\n']
                    if case == failed:
                        if fixture_failure:
                            process.stdout += ['[ERROR] Guest checks did not run.\n']
                        process.stdout += [f'[ERROR] {issue}\n']
                    process.wait.return_value = int(case == failed)
                    with patch.object(execution.subprocess, 'Popen', return_value=process):
                        return native(command, overrides, **options)

                result = f'profile-{index}'
                with (patch.object(sys, 'platform', 'win32'),
                      patch.object(verify, 'execute_command', side_effect=substitute),
                      contextlib.redirect_stdout(io.StringIO()) as output):
                    self.assertEqual(verify.main(['milestone', '--results-dir', result]), int(failed is not None))
                    groups = milestone_inventory(self.root / result)
                self.assertEqual(observed, [command for _, _, command in groups])
                text = output.getvalue()
                failed_labels = [label for label, _, case in NATIVE_CASES if case == failed]
                self.assert_profile_report(text, groups, failed=failed_labels)
                for label, _, case in NATIVE_CASES:
                    self.assertIn(f"[{'FAIL' if case == failed else 'PASS'}] {label} (", text)
                    self.assertIn(f'Evidence directory: {case}-evidence', text)
                if issue:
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
        harness = self.root / 'crates/cpu_tests/tests'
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
                        if name == 'Full SingleStepTests':
                            expected.append(f'    Environment: {FULL_SINGLESTEP_ENV}')
                    with (self.subTest(flags=flags),
                          patch.object(verify, 'collect_changes', side_effect=AssertionError('Commit read changed paths')),
                          patch.object(verify, 'execute_command') as execute,
                          contextlib.redirect_stdout(io.StringIO()) as output):
                        self.assertEqual(verify.main(['commit', *flags, '--plan']), 0)
                    execute.assert_not_called()
                    expected.append('  Performance: Prepare every selected benchmark before the first case')
                    expected.extend(f'  Performance: {case.id} ({case.platform}, {case.group})' for case in FPS_CASES)
                    expected.extend(f'  Performance: {case} (native, {name})'
                                    for name, (_, case_ids) in component_performance.COMPONENTS.items()
                                    for case in case_ids)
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
                      patch.object(verify, 'execute_command', side_effect=successful_profile_command) as execute,
                      patch.object(performance_batch, 'prepare_backends', side_effect=synthetic_backends),
                      contextlib.redirect_stdout(io.StringIO()) as output):
                    self.assertEqual(verify.main(['commit', *flags, *options]), 0, output.getvalue())
                new_runs = set(coverage.glob('*')) - before
                if flags:
                    self.assertEqual(new_runs, set())
                    self.assertNotIn('WITH coverage instrumentation', output.getvalue())
                    groups = commit_inventory(ordinary=True)
                else:
                    run_directory, = new_runs
                    self.assertTrue(run_directory.is_dir())
                    groups = commit_inventory(run_directory=run_directory)
                self.assertEqual([call.args[0] for call in execute.call_args_list],
                                 [command for _, _, command in groups])
                self.assertIn(f'[TIMING] {len(groups)} executed', output.getvalue())
                self.assert_profile_report(output.getvalue(), groups)
                lines = output.getvalue().splitlines()
                performance, = (line.removeprefix('[INFO] Performance report: ') for line in lines
                                if line.startswith('[INFO] Performance report: '))
                report = json.loads((self.root / performance).read_text(encoding="utf-8"))
                expected = [case.id for case in FPS_CASES] + list(component_performance.CASES)
                self.assertEqual(len(expected), 71)
                self.assertEqual([row["id"] for row in report["cases"]], expected)
                self.assertEqual([row["status"] for row in report["cases"]], ["passed"] * 71)
                self.assertEqual([case for case in expected if case == "cpu/rle_roundtrip"], ["cpu/rle_roundtrip"])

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
            '    ' + subprocess.list2cmdline([*FPS_COMMAND, 'mixed_load_fps', '-', 'both', str(results)]),
        ])
        self.assertFalse(results.exists())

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
                  patch.object(verify, 'execute_command', side_effect=successful_profile_command) as execute,
                  patch.object(performance_batch, 'prepare_backends', side_effect=synthetic_backends),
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
                self.assertIn('No standard harness test targets in crates/cpu_tests/tests', diagnostics.getvalue())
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
            self.assertEqual(verify.main(['test', 'python', 'changed']), 130)
        self.assertEqual(execute.call_count, 2)
        report = self.read_diagnostic_report(output.getvalue())
        self.assertIn('tools/verify/tests -q | executed | 1.250 |', report)
        self.assertIn('tools/telemetry/tests -q | interrupted |', report)
        self.assertIn('Verification interrupted', output.getvalue())

    def test_diagnostic_command_error_preserves_completed_measurement(self):
        (self.root / '.gitignore').write_text('.agent/tmp/\n', encoding='utf-8')
        for error in (OSError('command unavailable'), RuntimeError('command unavailable')):
            with self.subTest(error=type(error).__name__), patch.object(verify, 'execute_command', side_effect=[(0, 'ok', 1.25), error]) as execute, contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(verify.main(['test', 'python', 'changed']), 1)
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
        self.assertIn(f'{COVERAGE_LAUNCHER} test --workspace --exclude cpu_tests --run-dir '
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
                self.assertEqual(verify.main(['test', 'python', 'changed']), 0)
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
            self.assertEqual(verify.main(['test', 'python', 'changed']), 0)
            execute.assert_not_called()
            self.assertIn('inputs are unchanged', output.getvalue())
            self.assertEqual(verify.main(['test', 'python', 'directory', suite,
                                          'file', 'test_capture.py', 'case', 'capture']), 0)
            runner = [sys.executable, 'tools/verify/run_tests.py', '-s', suite, '-q']
            self.assertEqual([call.args[0] for call in execute.call_args_list],
                             [[*runner, '-p', 'test_capture.py', '-k', 'capture']])
            source.write_text('edited\n', encoding='utf-8')
            self.assertEqual(verify.main(['test', 'python', 'changed']), 0)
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
            self.assertEqual(verify.main(['test', 'python', 'changed']), 0, output.getvalue())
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
