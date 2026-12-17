"""Check the verifier entry point and completion profiles."""
from concurrent.futures import ThreadPoolExecutor
import contextlib
from hashlib import sha256
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from git_fixtures import restore_repository
from verifier_fixtures import copy_verifier_cli
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import verify
import commands as selection
import execution
from fps.selection import CASES as FPS_CASES
import component_performance
import performance_batch
sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.repository import git
from timing_report import REPORT_NAME
import timing_report
from tools.artifacts.tests.test_verification_case_report import ignore_archive
from verification_profile_fixtures import (
    COMMIT_FORMS, COVERAGE_LAUNCHER, FPS_COMMAND, NATIVE_CASES,
    ORDINARY_NEXTEST_COMMAND, ORDINARY_TEST_GROUP, PYTHON_GROUPS, STANDARD_TARGETS,
    WEB_BUILD_GROUP, commit_inventory, coverage_inventory, milestone_inventory, selected,
    successful_profile_command, synthetic_backends,
)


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

    def test_commit_rejects_retired_pgo_options_before_dispatch(self):
        for flag in ("--recheck-pgo", "--verify-pgo"):
            for preview in ([], ["--plan"]):
                with (self.subTest(flag=flag, preview=preview), patch.object(verify, "run_verification") as dispatch,
                      contextlib.redirect_stderr(io.StringIO()) as errors, self.assertRaises(SystemExit) as exit):
                    verify.main(["commit", "--performance-only", "--results-dir", str(self.root / "results"),
                                 flag, "old-report.json", *preview])
                self.assertEqual(exit.exception.code, 2)
                self.assertIn(f"unrecognized arguments: {flag}", errors.getvalue())
                dispatch.assert_not_called()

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

    def test_standard_harness_is_required_by_diagnostics_and_commit(self):
        harness = self.prepare_profile_checkout()
        for target in STANDARD_TARGETS:
            (harness / f'{target}.rs').unlink()
        commands = [('test', 'runner', 'standard'), ('test', 'runner')]
        commands.extend(('commit', *form) for form in COMMIT_FORMS)
        for command in commands:
            for flags in (command, (*command, '--plan')):
                with (self.subTest(flags=flags), patch.object(verify, 'execute_command') as execute,
                      contextlib.redirect_stderr(io.StringIO()) as diagnostics,
                      self.assertRaises(SystemExit) as status):
                    verify.main(list(flags))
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
        for failing in ('Architecture Rules', 'Clippy Invariants', 'WebAssembly build', 'Floppy media public API'):
            with self.subTest(failing=failing):
                phase, command = next((phase, command) for phase, name, command in groups if name == failing)
                included = {'Preflight'} if phase == 'Preflight' else {'Preflight', 'Build checks'}
                expected = [group for group in groups if group[0] in included]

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

    def test_refresh_allows_intended_current_snapshot_change(self):
        with tempfile.TemporaryDirectory() as temporary, patch.object(verify, 'REPO_ROOT', Path(temporary)), patch.object(verify, 'execute_command', return_value=(0, 'refreshed', 0.1)), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(verify.main(['runner', 'refresh', 'filtered_run']), 0)

    def test_native_help_keeps_the_parent_invocation(self):
        with patch.object(verify, "run_reported", return_value=0) as reported:
            self.assertEqual(verify.main(["runner", "python", "--", "--help"]), 0)
        reported.assert_called_once()


if __name__ == "__main__":
    unittest.main()
