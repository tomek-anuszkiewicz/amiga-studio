"""Exercise the current environment inventory with local inputs and controlled probes."""

from argparse import Namespace
from contextlib import redirect_stderr
from hashlib import sha256
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import environment

from capture_fixtures import case_directory, fixture_python_environment


class EnvironmentInventoryTests(unittest.TestCase):
    def setUp(self):
        self.root = case_directory(self)

    def write(self, name, data):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def test_capture_round_trip_compares_client_tools_and_dependencies(self):
        commit = "a" * 40
        requirements = "tools/verify/requirements.txt"
        inputs = {
            requirements: b"pytest==8.0\n",
            "tools/verify/check/requirements.txt": b"pyspellchecker==0.8.4\n",
            ".agents/references/result.schema.json": b'{"type":"object"}\n',
        }
        original = inputs[requirements]
        update = b"pytest==8.1\n"
        executable = self.root / "git.exe"
        turn = "11111111-1111-4111-8111-111111111111"

        def rollout(model, effort):
            events = [{"type": "session_meta", "payload": {"cli_version": "1.2.3", "source": "cli"}},
                      {"type": "turn_context", "payload": {"turn_id": turn, "model": model, "effort": effort}}]
            return self.write("rollout.jsonl", b"\n".join(json.dumps(event).encode() for event in events))

        def git_bytes(operation, *arguments):
            if operation == "rev-parse":
                self.assertEqual(arguments[-1], "HEAD^{commit}")
                return commit.encode() + b"\n"
            if operation == "cat-file":
                revision, separator, path = arguments[-1].partition(":")
                self.assertEqual((arguments[0], revision, separator), ("blob", commit, ":"))
                return inputs.get(path)
            return None

        def snapshot(name, session_log, tool_version):
            args = Namespace(governing_commit="HEAD", docker_image=[], node_project=[], shell="PowerShell",
                             session_log=session_log, turn_id=turn)
            tool = subprocess.CompletedProcess([str(executable), "--version"], 0,
                                               stdout=f"git version {tool_version}\n".encode())
            with (patch.object(environment, "ROOT", self.root), patch.object(environment, "git_bytes", git_bytes),
                  patch.object(environment, "COMMANDS", (("git", "--version"), ("node", "--version"))),
                  patch.object(environment.shutil, "which", side_effect=lambda name: str(executable) if name == "git" else None),
                  patch.object(environment, "run", return_value=tool),
                  patch.object(environment, "distributions", return_value=[])):
                captured = environment.capture(args)
            return environment.load_inventory(self.write(name, json.dumps(captured).encode()))

        saved = snapshot("saved.json", self.root / "rollout.jsonl", "2.48.0")
        self.assertEqual(saved["format_version"], 3)
        self.assertNotIn("host", saved)
        self.assertEqual(set(saved["toolchain"]), {"shell", "sdk", "native_compiler"})
        self.assertEqual(saved["toolchain"]["shell"], "PowerShell")
        self.assertEqual(saved["python"]["version"], environment.platform.python_version())
        self.assertEqual(saved["governing_commit"], commit)
        self.assertIsNone(saved["role_settings"])
        self.assertEqual(saved["declared_mcp_servers"], ["fixture"])
        self.assertEqual(saved["client"]["turn_id"], turn)
        for field in ("repository_input_git_blob_sha256", "repository_input_checkout_sha256"):
            self.assertEqual({path: saved[field][path] for path in inputs},
                             {path: sha256(data).hexdigest() for path, data in inputs.items()})
        unchanged = environment.compare(saved, saved)
        self.assertEqual(unchanged["changed"], [])
        self.assertEqual(unchanged["missing"], [])
        self.assertIn("probes/node --version", unchanged["unknown"])

        self.write(requirements, update)
        self.write("git.exe", b"updated tool")
        fresh = snapshot("fresh.json", rollout("updated-model", "high"), "2.49.0")
        changes = environment.compare(saved, fresh)
        compared = subprocess.run(
            [sys.executable, "-B", str(Path(environment.__file__)), "compare", "saved.json", "fresh.json"],
            cwd=self.root, env=fixture_python_environment(), capture_output=True, encoding="utf-8", timeout=10,
        )
        self.assertEqual(compared.returncode, 0, compared.stderr)
        self.assertEqual(json.loads(compared.stdout), changes)
        self.assertEqual(changes["missing"], [])
        differences = {entry["item"]: (entry["saved"], entry["fresh"]) for entry in changes["changed"]}
        self.assertEqual(differences, {
            "client/effort": ("low", "high"),
            "client/model": ("fixture-model", "updated-model"),
            "executables/git --version/sha256": (sha256(b"original tool").hexdigest(),
                                                  sha256(b"updated tool").hexdigest()),
            "probes/git --version": ("git version 2.48.0", "git version 2.49.0"),
            f"python_requirements/{requirements}/requirements/pytest/specifier": ("==8.0", "==8.1"),
            f"repository_input_checkout_sha256/{requirements}": (sha256(original).hexdigest(),
                                                                  sha256(update).hexdigest()),
        })

    def test_compare_reports_required_format_for_an_unsupported_inventory(self):
        content = b'{"format_version": 2, "probes": [], "host": {"os": "fixture-only"}}'
        saved = self.write("old.json", content)
        arguments = ["environment.py", "compare", str(saved), str(saved)]
        with (patch.object(sys, "argv", arguments), redirect_stderr(io.StringIO()) as errors,
              self.assertRaises(SystemExit) as exit_status):
            environment.main()
        self.assertEqual(exit_status.exception.code, 2)
        self.assertIn("format 3", errors.getvalue())
        self.assertNotIn("fixture-only", errors.getvalue())
        self.assertEqual(saved.read_bytes(), content)


class EnvironmentProbeTests(unittest.TestCase):
    def test_rust_capture_and_legacy_comparison_omit_the_host_target(self):
        rustc = ("rustc", "-Vv")
        rustup = ("rustup", "show", "active-toolchain")
        targets = ("rustup", "target", "list", "--installed")
        release = "rustc 1.90.0 (abcdef123 2025-01-02)"
        host_target = "fictional-unknown-fixture"
        other_host = "alternate-unknown-fixture"
        explicit_target = "wasm32-unknown-unknown"

        def replies(host, toolchain):
            return {
                rustc: f"{release}\nhost: {host}\nrelease: 1.90.0\nLLVM version: 20.1.0",
                rustup: f"{toolchain}-{host} (default)",
                targets: f"{host}\n{explicit_target}",
            }

        def probe(command, _cwd):
            return subprocess.CompletedProcess(command, 0, stdout=raw[command].encode())

        raw = replies(host_target, "nightly-2025-01-02")
        args = Namespace(governing_commit="HEAD", docker_image=[], node_project=[], shell="PowerShell",
                         session_log=None, turn_id=None)
        with (tempfile.TemporaryDirectory() as temporary,
              patch.object(environment, "ROOT", Path(temporary)),
              patch.object(environment, "COMMANDS", tuple(raw)),
              patch.object(environment, "git_bytes", return_value=b"a" * 40),
              patch.object(environment.shutil, "which", side_effect=lambda name: name),
              patch.object(environment, "digest", return_value="fixture"),
              patch.object(environment, "run", side_effect=probe),
              patch.object(environment, "distributions", return_value=[])):
            fresh = environment.capture(args)
        safe = {
            rustc: f"{release}\nrelease: 1.90.0\nLLVM version: 20.1.0",
            rustup: "nightly-2025-01-02",
            targets: explicit_target,
        }
        self.assertEqual({tuple(record["command"]): record["result"] for record in fresh["probes"]}, safe)

        legacy = dict(fresh, probes=[
            dict(record, result=replies(other_host, "stable")[tuple(record["command"])])
            for record in fresh["probes"]
        ])
        self.assertEqual(environment.compare(legacy, fresh)["changed"], [
            {"item": "probes/rustup show active-toolchain", "saved": "stable", "fresh": "nightly-2025-01-02"},
        ])
        self.assertEqual(environment.compare(fresh, legacy)["changed"], [
            {"item": "probes/rustup show active-toolchain", "saved": "nightly-2025-01-02", "fresh": "stable"},
        ])
        self.assertIn(other_host, json.dumps(legacy))
    def test_python_launcher_probe_keeps_versions_without_installation_tags(self):
        output = " -V:3.13-64 *  C:\\fixture\\python.exe\n -V:3.12-arm64 C:\\fixture\\python.exe"
        self.assertEqual(environment.probe_value(("py", "-0"), output), "-V:3.13\n-V:3.12")
