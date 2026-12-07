"""Check the verifier command-line parser."""

import contextlib
import io
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from cli import parse_args


class ParserTests(unittest.TestCase):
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

    def test_fps_requires_a_target_and_group_in_that_order(self):
        for arguments in ('', 'engine', 'mixed_load_fps', 'floppy_fps', 'all', 'MX-FPS-02',
                          'mixed_load_fps MX-FPS-02', 'floppy FL-FPS-06', 'case MX-FPS-02',
                          'mixed_load_fps engine --platform desktop'):
            with self.subTest(arguments=arguments), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    parse_args(['test', 'fps', *arguments.split()])

    def test_report_output_is_visible_by_default_and_can_be_overridden(self):
        self.assertEqual(parse_args(['runner', 'analyze', 'fixture.csv'])[1].log_level, 'full')
        self.assertEqual(parse_args(['runner', 'analyze', 'fixture.csv', '--log-level', 'error'])[1].log_level, 'error')
        self.assertEqual(parse_args(['commit'])[1].log_level, 'warn')

    def test_direct_launcher_options_stay_after_the_separator(self):
        _, args = parse_args(["runner", "python", "--plan", "--", "--workers", "2"])
        self.assertTrue(args.plan)
        self.assertEqual(args.words, ["--", "--workers", "2"])
        self.assertEqual(args.log_level, "full")

if __name__ == "__main__":
    unittest.main()
