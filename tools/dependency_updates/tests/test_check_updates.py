"""Check orchestration of the manual dependency update report."""

from contextlib import redirect_stdout
from http.server import BaseHTTPRequestHandler
from io import StringIO
import os
from pathlib import Path
import subprocess
import sys
from threading import Event
from time import monotonic
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import check_updates
from dependency_updates import cargo, docker_tools, python_packages
from dependency_updates.common import Area, ProbeError
from dependency_update_fixtures import UpdateFixture, rendered, serve_http


class FlushedOutput(StringIO):
    flushed = ""

    def flush(self):
        super().flush()
        self.flushed = self.getvalue()


class UpdateFixtures(UpdateFixture):
    def test_python_and_pip_report_no_updates_after_successful_comparisons(self):
        version = ".".join(map(str, sys.version_info[:3]))
        releases = [{"name": f"Python {version}", "pre_release": False, "is_published": True}]
        area = Area("Python and pip")
        with (patch.object(self.probe, "http", return_value=releases) as http,
              patch.object(self.probe, "run", side_effect=["pip 25.0 from installed pip", '{"versions": ["25.0"]}'])
              as run):
            check_updates.check_python(area, self.probe, self.tracked)
        http.assert_called_once_with(python_packages.PYTHON_RELEASES)
        self.assertEqual(run.call_count, 2)
        self.assertEqual(area.counts, {"current": 2})
        self.assertTrue(rendered(area).endswith("  No updates found.\n"))

    def test_report_continues_after_failed_crates_source_without_claiming_complete(self):
        self.write("Cargo.toml", """
[package]
name = "top"
[dependencies]
lemma = "1.0"
""")
        self.write("Cargo.lock", """
[[package]]
name = "top"
version = "0.1.0"
dependencies = ["lemma"]
[[package]]
name = "lemma"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
""")
        summary = FlushedOutput()
        major, minor, patch_version = sys.version_info[:3]
        python_candidate = f"{major}.{minor}.{patch_version + 1}"

        def http(url, *_args, **_kwargs):
            if url == python_packages.PYTHON_RELEASES:
                self.assertIn("lemma 1.0.0 -> 1.0.1", summary.flushed)
                self.assertIn("Checking Python and pip...", summary.flushed)
                return [{"name": f"Python {python_candidate}", "pre_release": False, "is_published": True}]
            if url.startswith(cargo.CRATES_INDEX):
                self.assertIn("Checking Cargo packages...", summary.flushed)
                self.assertIn("Checking direct crates on crates.io...", summary.flushed)
            raise ProbeError("fixture source returned HTTP 503")

        def run(command, **_options):
            if command == ["git", "ls-files", "-z"]:
                self.assertEqual(summary.flushed, "Finding project dependency files...\n")
                return "\0".join(sorted(self.tracked)) + "\0"
            if command == ["rustup", "show", "active-toolchain"]:
                self.assertIn("Checking Rust toolchains and Cargo tools...", summary.flushed)
            if command[:4] == ["cargo", "+stable", "update", "--dry-run"]:
                self.assertIn("Checking what Cargo can resolve with current manifests...", summary.flushed)
                return "Locking 1 package to latest compatible version\nUpdating lemma v1.0.0 -> v1.0.1"
            if command == [sys.executable, "-B", "-m", "pip", "--version"]:
                return "pip 25.0 from installed pip"
            if command[:4] == [sys.executable, "-B", "-m", "pip"]:
                self.assertNotIn("Checking Python package releases on PyPI...", summary.flushed)
                return '{"versions": ["25.0"]}'
            raise ProbeError("fixture command unavailable")

        with patch.object(check_updates, "ROOT", self.root), patch.object(check_updates, "Probes", return_value=self.probe), \
             patch.object(self.probe, "http", side_effect=http), patch.object(self.probe, "run", side_effect=run), \
             patch.object(cargo, "cargo_configuration", return_value=False), redirect_stdout(summary):
            self.assertEqual(check_updates.main([]), 0)
        report = summary.getvalue()
        self.assertIn("Could not check\n    lemma (top) 1.0.0 (fixture source returned HTTP 503)", report)
        self.assertIn("Updates within current requirements\n    lemma 1.0.0 -> 1.0.1", report)
        self.assertIn(f" -> {python_candidate} (selected release series)", report)
        self.assertNotIn("Selected Python environment", report)
        self.assertIn("Partial report", report)
        self.assertNotIn("Report complete", report)
        self.assertNotIn("Coverage", report)
        self.assertNotIn("\x1b[", report)

    def test_crates_index_deadline_exits_cli_while_an_earlier_lookup_is_pending(self):
        self.write("Cargo.toml", '''
[package]
name = "top"
[dependencies]
aahelp = "1"
zzlate = "1"
''')
        self.write("Cargo.lock", '''
[[package]]
name = "top"
version = "0.1.0"
dependencies = ["aahelp", "zzlate"]
[[package]]
name = "aahelp"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
[[package]]
name = "zzlate"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
''')
        primary_started = Event()
        sibling_started = Event()
        sibling_disconnected = Event()

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                self.send_response(200)
                self.send_header("Content-Length", "100")
                self.end_headers()
                self.wfile.write(b"x")
                self.connection.settimeout(10)
                is_sibling = self.path == "/aa/he/aahelp"
                (sibling_started if is_sibling else primary_started).set()
                try:
                    disconnected = not self.connection.recv(1)
                except ConnectionResetError:
                    disconnected = True
                if is_sibling and disconnected:
                    sibling_disconnected.set()

            def log_message(self, *_args):
                pass

        script = '''
from pathlib import Path
import sys
from threading import Event
from time import sleep

sys.path.insert(0, sys.argv[1])
import check_updates
from dependency_updates import cargo, common

check_updates.ROOT = Path(sys.argv[2])
cargo.CRATES_INDEX = sys.argv[3]
common.HTTP_DEADLINE = 3.5
check_updates.check_rust = lambda *_: None
cargo.cargo_configuration = lambda *_: False
probe = common.Probes(check_updates.ROOT)
probe.tracked_files = lambda: {"Cargo.toml", "Cargo.lock"}
http = probe.http
primary_lookup = Event()

def stagger(url, *args, **kwargs):
    if url.endswith("/zzlate"):
        primary_lookup.set()
    elif url.endswith("/aahelp"):
        if not primary_lookup.wait(3):
            raise AssertionError("the primary lookup did not start")
        sleep(2)
    return http(url, *args, **kwargs)

def command(command, **_kwargs):
    print(f"unexpected probe command: {command}", flush=True)
    raise common.ProbeError("fixture command unavailable")

probe.http = stagger
probe.run = command
check_updates.Probes = lambda _: probe
check_updates.check_python = lambda *_: print("unexpected Python area", flush=True)
for name in ("check_browsers", "check_node_packages", "check_setup", "check_docker"):
    setattr(check_updates, name, check_updates.check_python)
sys.exit(check_updates.main([]))
'''
        tools = Path(check_updates.__file__).parent
        with serve_http(Handler) as url:
            command = [sys.executable, "-B", "-c", script, str(tools), str(self.root), url]
            with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  encoding="utf-8") as checker:
                try:
                    self.assertTrue(primary_started.wait(8), "the lookup that reaches its deadline must start")
                    self.assertTrue(sibling_started.wait(8), "an earlier lookup must already be in flight")
                    started = monotonic()
                    stdout, stderr = checker.communicate(timeout=10)
                    pending_time = monotonic() - started
                    self.assertTrue(sibling_disconnected.wait(1), "the pending lookup's connection must close")
                finally:
                    if checker.poll() is None:
                        checker.kill()
                        checker.communicate()

        self.assertLess(pending_time, 2.8, f"checker waited for the sibling lookup: {stdout!r}, {stderr!r}")
        self.assertNotEqual(checker.returncode, 0)
        self.assertIn("Cargo", stderr)
        self.assertIn("crates.io", stderr)
        self.assertIn("timed out after 3.5 seconds", stderr)
        self.assertNotIn(url, stdout + stderr)
        self.assertIn("Checking direct crates on crates.io...", stdout)
        self.assertNotIn("Checking what Cargo can resolve", stdout)
        self.assertNotIn("unexpected probe command", stdout)
        self.assertNotIn("Checking Python and pip", stdout)
        self.assertNotIn("unexpected Python area", stdout)
        self.assertNotIn("Partial report.", stdout)
        self.assertNotIn("Report complete.", stdout)

    def test_report_deduplicates_findings_and_keeps_missing_and_failed_checks_visible(self):
        private = "https://fixture-user:fixture-password@example.invalid/simple"

        def check(area, *_):
            for context in ("book review", "documentation"):
                area.record("pin review", "playwright", observed="1.63.0", candidate="1.65.2",
                            context=context, declared="playwright==1.63.0", source=private)
            area.record("missing", "unavailable-package", observed="not installed")
            area.incomplete("unknown-package", private, "registry timed out", declared=f"other @ {private}")
            area.incomplete("invalid-version", private, f"invalid source {private}", observed=private)

        with patch.multiple(check_updates, Probes=Mock(return_value=self.probe), check_rust=Mock(),
                            check_crates=Mock(), check_python=check, check_browsers=Mock(),
                            check_node_packages=Mock(), check_setup=Mock(), check_docker=Mock()), \
             patch.object(self.probe, "tracked_files", return_value=set()), redirect_stdout(StringIO()) as stream:
            self.assertEqual(check_updates.main([]), 0)
        result = stream.getvalue()
        self.assertIn("Requires changing project requirements\n    playwright 1.63.0 -> 1.65.2", result)
        self.assertEqual(result.count("playwright 1.63.0 -> 1.65.2"), 1)
        self.assertIn("Missing\n    unavailable-package not installed", result)
        self.assertIn("Could not check\n    unknown-package (registry timed out)", result)
        self.assertIn("Checking Microsoft Edge...\n  No updates found.\n", result)
        self.assertIn("Partial report", result)
        for hidden in ("fixture-user", "fixture-password", "playwright==", "https://", "Coverage"):
            self.assertNotIn(hidden, result)

    def test_docker_reports_only_no_updates_when_all_checks_succeed(self):
        def check_service(area, _probe, _tracked, service, _rows):
            name = docker_tools.SERVICE_NAMES[service]
            area.record("current", name)
            area.notes.append(f"{name} matches the checkout.")

        out = StringIO()
        rows = {service: [] for service in docker_tools.SERVICE_NAMES}
        with (patch.dict(os.environ, {"DOCKER_HOST": "unix:///var/run/docker.sock"}, clear=True),
              patch.object(docker_tools.shutil, "which", return_value="docker"),
              patch.object(docker_tools, "selected_services", return_value=rows),
              patch.object(docker_tools, "check_selected_service", side_effect=check_service),
              patch.object(docker_tools, "check_qdrant", side_effect=lambda area, _: area.record("current", "Qdrant")),
              patch.multiple(check_updates, check_rust=Mock(), check_crates=Mock(), check_python=Mock(),
                             check_browsers=Mock(), check_node_packages=Mock(), check_setup=Mock()),
              patch.object(self.probe, "tracked_files", return_value=set())):
            check_updates.report(self.probe, out)

        self.assertEqual(out.getvalue().split("Checking Docker services...\n", 1)[1],
                         "  No updates found.\n\nNo updates found.\n")
