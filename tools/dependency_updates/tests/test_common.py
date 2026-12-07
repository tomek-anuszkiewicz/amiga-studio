"""Check terminal and redirected dependency report formatting."""

import ctypes
from io import StringIO
import os
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from dependency_updates import common
from dependency_updates.common import Area, Report

class TerminalOutput(StringIO):
    def isatty(self):
        return True

    def fileno(self):
        return 1


class DependencyReportTests(unittest.TestCase):
    def test_terminal_color_and_redirected_output_keep_the_same_readable_headings(self):
        area = Area("Python and pip")
        area.record("update", "pip", observed="25.0", candidate="25.1")
        plain, terminal, disabled = StringIO(), TerminalOutput(), TerminalOutput()

        def render(out):
            report = Report(out)
            report.start_area(area.name)
            report.write_area(area)
            report.finish()

        with patch.dict(os.environ, {}, clear=True), patch.object(common.os, "name", "posix"):
            render(plain)
            render(terminal)
            with patch.dict(os.environ, {"NO_COLOR": "1"}):
                render(disabled)
        self.assertIn("\x1b[1;36mChecking Python and pip\x1b[0m", terminal.getvalue())
        self.assertIn("\x1b[32mUpdates available\x1b[0m", terminal.getvalue())
        self.assertEqual(disabled.getvalue(), plain.getvalue())
        self.assertNotIn("\x1b[", plain.getvalue())
        self.assertEqual(plain.getvalue().count("pip 25.0"), 1)
        self.assertIn("Report complete.", plain.getvalue())

    def test_windows_terminal_enables_vt_output_when_console_supports_it(self):
        kernel = SimpleNamespace(GetConsoleMode=Mock(return_value=1), SetConsoleMode=Mock(return_value=1))
        msvcrt = SimpleNamespace(get_osfhandle=Mock(return_value=42))
        with patch.dict(os.environ, {}, clear=True), patch.object(common.os, "name", "nt"), \
             patch.dict(sys.modules, {"msvcrt": msvcrt}), \
             patch.object(ctypes, "windll", SimpleNamespace(kernel32=kernel), create=True):
            terminal = TerminalOutput()
            Report(terminal).start_area("Rust toolchains and Cargo tools")
            kernel.SetConsoleMode.assert_called_once()
            self.assertEqual(kernel.SetConsoleMode.call_args.args[1], 4)
            msvcrt.get_osfhandle.assert_called_once_with(1)
        self.assertIn("\x1b[1;36mChecking Rust toolchains and Cargo tools\x1b[0m", terminal.getvalue())
