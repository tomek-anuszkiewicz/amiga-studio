"""Check the shared FPS build and browser launch operations."""

from io import BytesIO
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from textwrap import dedent
import time
import unittest
from unittest.mock import Mock, patch

import contracts
from fps import execution, game_browser
from fps.floppy_fps import suite as floppy_fps
from worker_processes import WindowsJob

class FpsBuildTests(unittest.TestCase):
    def test_build_settings_record_software_and_only_the_presence_of_local_overrides(self):
        compiler = "rustc 1.99.0\ncommit-date: 2000-01-01\nrelease: 1.99.0"
        verbose = compiler.replace("\nrelease:", "\nhost: fixture-host\nrelease:")

        def version(args, *, timeout):
            return {"rustc": verbose, "cargo": "cargo 1.99.0", "trunk": "trunk 0.99.0"}[args[0]]

        with patch.dict(os.environ, clear=True), patch.object(execution, "command", side_effect=version):
            native = execution.build_settings()
            wasm = execution.build_settings(wasm=True)
            floppy_wasm = floppy_fps.wasm_build_settings()

            for name, value, changes_native, changes_wasm in (
                ("CARGO_BUILD_TARGET", "fixture-local-target", True, True),
                ("CARGO_ENCODED_RUSTFLAGS", "fixture-local-flags", True, True),
                ("CARGO_PROFILE_RELEASE_LTO", "fat", True, True),
                ("CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS", "fixture-local-flags", False, True),
                ("RUSTFLAGS", "fixture-local-flags", True, False),
                ("CARGO_INCREMENTAL", "1", True, True),
                ("CARGO_BUILD_INCREMENTAL", "1", True, True),
                ("CARGO_BUILD_INCREMENTAL", "true", True, True),
                ("CARGO_INCREMENTAL", "0", False, False),
                ("CARGO_BUILD_INCREMENTAL", "false", False, False),
            ):
                with self.subTest(name=name, value=value), patch.dict(os.environ, {name: value}):
                    self.assertEqual(execution.build_settings(),
                                     {**native, "local_overrides": True} if changes_native else native)
                    self.assertEqual(execution.build_settings(wasm=True),
                                     {**wasm, "local_overrides": True} if changes_wasm else wasm)
                    self.assertEqual(floppy_fps.wasm_build_settings(),
                                     {**floppy_wasm, "local_overrides": True} if changes_wasm else floppy_wasm)

        self.assertEqual(native, {"profile": "release", "compiler": compiler, "cargo": "cargo 1.99.0"})
        self.assertEqual(wasm, {**native, "trunk": "trunk 0.99.0",
                                "target": "wasm32-unknown-unknown", "shared_memory": True})
        self.assertEqual(floppy_wasm["target"], "wasm32-unknown-unknown")
        self.assertEqual(floppy_wasm["compiler"], compiler)
        self.assertIn("+atomics", floppy_wasm["rustflags"])
        self.assertNotIn("target_overrides", floppy_wasm)

    def test_failed_release_build_reports_only_exit_code_under_local_overrides(self):
        private_detail = b"fixture local setting appeared in a build diagnostic"
        args = ["cargo", "build"]
        build = subprocess.CompletedProcess(args, 23, b"", private_detail)
        with patch.object(execution.subprocess, "run", return_value=build):
            with patch.dict(os.environ, {"CARGO_BUILD_TARGET": "fixture-local-target"}, clear=True):
                for wasm in (False, True):
                    with self.subTest(wasm=wasm), self.assertRaises(RuntimeError) as failure:
                        execution.command(args, build_wasm=wasm)
                    self.assertEqual(str(failure.exception), "FPS build exited 23 with local release overrides.")
            with patch.dict(os.environ, clear=True), self.assertRaises(RuntimeError) as ordinary:
                execution.command(args, build_wasm=False)
            self.assertIn(private_detail.decode(), str(ordinary.exception))


class FpsExecutionTests(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(directory).resolve()

    def test_browser_uses_override_then_playwright_chromium_then_chrome(self):
        bundled = self.root / "bundled chromium.exe"
        bundled.touch()
        configured = self.root / "private browser.exe"
        for path, supplied, headless, expected in (
            (bundled, {}, True, {"executable_path": str(bundled)}),
            (bundled, {"AMIGA_FPS_BROWSER_EXECUTABLE": str(configured)}, True,
             {"executable_path": str(configured)}),
            (configured, {}, True, {"channel": "chrome"}),
            (bundled, {}, False, {"executable_path": str(bundled)}),
        ):
            with (
                self.subTest(path=path, supplied=supplied, headless=headless),
                patch.dict(os.environ, supplied, clear=True),
            ):
                playwright = Mock()
                playwright.chromium.executable_path = str(path)
                executable = execution.optional_path(execution.BROWSER_ENV)
                execution.chromium(playwright, executable, headless=headless)
                playwright.chromium.launch.assert_called_once_with(
                    **expected, headless=headless, args=["--window-size=1600,1000"],
                    ignore_default_args=["--disable-background-timer-throttling",
                                         "--disable-backgrounding-occluded-windows",
                                         "--disable-renderer-backgrounding"],
                    timeout=90000,
                )

    def test_browser_game_requests_minimized_inactive_target_on_windows(self):
        def schema(*names):
            return BytesIO(json.dumps({"domains": [{"domain": "Target", "commands": [{
                "name": "createTarget", "parameters": [{"name": name} for name in names],
            }]}]}).encode())

        with patch.object(game_browser, "urlopen", return_value=schema("focus", "windowState")):
            self.assertEqual(game_browser.target_options("http://127.0.0.1:8888", windows=True), {
                "url": "about:blank", "newWindow": True, "windowState": "minimized", "focus": False,
            })
        with (patch.object(game_browser, "urlopen", return_value=schema("focus")),
              self.assertRaisesRegex(RuntimeError, "cannot create a minimized Game window")):
            game_browser.target_options("http://127.0.0.1:8888", windows=True)

    def test_browser_game_records_occlusion_policy_with_default_background_timers(self):
        game = execution.chromium_settings("fixture-browser", headless=False)
        self.assertEqual(game["background_timer_throttling"], "default")
        self.assertEqual(game["renderer_backgrounding"], "default")
        self.assertEqual(game["occluded_window_backgrounding"], "disabled")
        self.assertNotIn("normal_background_throttling", game)
        engine = execution.chromium_settings("fixture-browser", headless=True)
        self.assertIs(engine["normal_background_throttling"], True)
        self.assertNotIn("occluded_window_backgrounding", engine)


@unittest.skipUnless(os.name == "nt", "Windows job ownership requires Windows")
class WindowsWebBuildTests(unittest.TestCase):
    def test_command_preserves_stdout_and_nonzero_diagnostics(self):
        script = ("import os, sys; os.write(1, b'out\\r\\n'); "
                  "os.write(2, b'err\\xff\\r\\n'); sys.exit(int(sys.argv[1]))")
        args = [sys.executable, "-c", script]
        self.assertEqual(execution.command([*args, "0"], windows_process_tree=True, timeout=10), "out\n")
        with self.assertRaises(RuntimeError) as failure:
            execution.command([*args, "23"], windows_process_tree=True, timeout=10)
        self.assertEqual(str(failure.exception), f"{sys.executable} exited 23\nerr\ufffd\n\nout")

    def test_job_assignment_failure_keeps_the_command_gated(self):
        with tempfile.TemporaryDirectory() as directory:
            marker = Path(directory) / "command.started"
            args = [sys.executable, "-c", "import pathlib, sys; pathlib.Path(sys.argv[1]).touch()",
                    str(marker)]
            with (
                patch.object(WindowsJob, "attach", side_effect=OSError("job assignment failed")),
                self.assertRaisesRegex(OSError, "job assignment failed"),
            ):
                execution.command(args, windows_process_tree=True, timeout=10)
            self.assertFalse(marker.exists())

    def test_web_build_timeout_ends_python_and_descendants_with_shared_output(self):
        import ctypes
        from ctypes import wintypes
        import psutil

        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        kernel.OpenProcess.restype = wintypes.HANDLE
        kernel.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
        kernel.WaitForSingleObject.restype = wintypes.DWORD
        kernel.CloseHandle.argtypes = [wintypes.HANDLE]

        def process_still_running(pid):
            handle = kernel.OpenProcess(0x00100000, False, pid)  # SYNCHRONIZE
            if not handle:
                if ctypes.get_last_error() == 87:  # ERROR_INVALID_PARAMETER, the PID is gone.
                    return False
                raise ctypes.WinError()
            try:
                status = kernel.WaitForSingleObject(handle, 0)
                if status == 0xFFFFFFFF:  # WAIT_FAILED
                    raise ctypes.WinError()
                return status == 258  # WAIT_TIMEOUT
            finally:
                kernel.CloseHandle(handle)

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = root / "tools/web.py"
            descendant = root / "descendant.py"
            script.parent.mkdir()
            script.write_text(dedent("""
                import os
                from pathlib import Path
                import subprocess
                import sys

                Path(__file__).with_name("launcher.pid").write_text(str(os.getpid()), encoding="ascii")
                print("Python launcher started", flush=True)
                descendant = Path(__file__).resolve().parents[1] / "descendant.py"
                sys.exit(subprocess.call([sys.executable, str(descendant), "child"]))
            """), encoding="utf-8")
            descendant.write_text(dedent("""
                import os
                from pathlib import Path
                import subprocess
                import sys
                import time

                role = sys.argv[1]
                Path(__file__).with_name(role + ".pid").write_text(str(os.getpid()), encoding="ascii")
                if role == "child":
                    grandchild = subprocess.Popen([sys.executable, __file__, "grandchild"])
                for _ in range(300):
                    print(f"{role} stdout", flush=True)
                    print(f"{role} stderr", file=sys.stderr, flush=True)
                    time.sleep(0.1)
                if role == "child":
                    grandchild.wait()
            """), encoding="utf-8")
            markers = (script.with_name("launcher.pid"), root / "child.pid", root / "grandchild.pid")

            def surviving_processes():
                expected_scripts = {os.path.normcase(path) for path in (script, descendant)}
                for marker in markers:
                    if marker.is_file():
                        pid = int(marker.read_text(encoding="ascii").strip())
                        if not process_still_running(pid):
                            continue
                        try:
                            process = psutil.Process(pid)
                            arguments = (os.path.normcase(os.path.normpath(arg)) for arg in process.cmdline())
                            if expected_scripts.intersection(arguments):
                                yield process
                        except psutil.NoSuchProcess:
                            pass

            unrelated = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"])
            try:
                timeout = 5
                started = time.monotonic()
                with (
                    self.assertRaises(subprocess.TimeoutExpired) as expired,
                ):
                    adf = root / "fixture.adf"
                    adf.write_bytes(b"fixture disk")
                    execution.build_browser_game(root / "dist", "MX-FPS-04", adf, b"fixture ROM",
                                                 root=root, writable=False, timeout=timeout)
                elapsed = time.monotonic() - started
                self.assertLess(elapsed, timeout + 5, f"Build returned after {elapsed:.3f} seconds")
                self.assertEqual(expired.exception.timeout, timeout)
                self.assertEqual(expired.exception.cmd[:3], [sys.executable, str(script), "build"])
                self.assertEqual(expired.exception.cmd[4:9], [
                    "--output", str(root / "dist"), "--features", "fps-benchmark", "--receipt",
                ])
                self.assertIn(b"Python launcher started", expired.exception.stdout)
                for role in ("child", "grandchild"):
                    self.assertIn(f"{role} stdout".encode(), expired.exception.stdout)
                    self.assertIn(f"{role} stderr".encode(), expired.exception.stderr)
                self.assertTrue(all(marker.is_file() for marker in markers))
                deadline = time.monotonic() + 2
                while survivors := list(surviving_processes()):
                    self.assertLess(time.monotonic(), deadline, f"Build processes still running: {survivors}")
                    time.sleep(0.02)
                self.assertIsNone(unrelated.poll())
            finally:
                unrelated.kill()
                unrelated.wait(timeout=5)
                for process in surviving_processes():
                    process.kill()
                    process.wait(timeout=5)


if __name__ == "__main__":
    unittest.main()
