"""Check Python requirement pins and the pip index fallback."""

from collections import Counter
import json
import os
from pathlib import Path
import sys
from types import SimpleNamespace
from unittest.mock import call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from dependency_updates import python_packages
from dependency_updates.common import Area, ProbeError
from dependency_update_fixtures import UpdateFixture, rendered

class PythonPackageTests(UpdateFixture):
    def test_nested_python_requirements_keep_pins_and_query_once_across_files(self):
        self.write("first/requirements.txt", "-r nested/include.txt\n")
        self.write("first/nested/include.txt", "-r ../packages.txt\n")
        self.write("first/packages.txt", "example[extra]==1.2\nmissing==1.0\n")
        self.write("second/requirements.txt", "example>=1,<2\n")
        installed = {
            "example": SimpleNamespace(version="1.2", requires=['transit>=1; extra == "extra"']),
            "transit": SimpleNamespace(version="1.1", requires=[]),
        }
        versions = {"example": ["2.0rc1", "1.3", "1.2"], "missing": ["1.1", "1.0"],
                    "transit": ["1.2", "1.1"], "pip": ["25.0"]}

        def distribution(name):
            if name in installed:
                return installed[name]
            raise python_packages.metadata.PackageNotFoundError(name)

        def run(command, **_options):
            if command[-1] == "--version":
                return "pip 25.0 from installed pip"
            self.assertEqual(command[:4], [sys.executable, "-B", "-m", "pip"])
            self.assertIn("https://pypi.org/simple", command)
            self.assertIn("--no-cache-dir", command)
            return json.dumps({"versions": versions[command[command.index("versions") + 1]]})

        area = Area("Python")
        with patch.object(self.probe, "run", side_effect=run) as commands, \
             patch.object(python_packages.metadata, "distribution", side_effect=distribution) as metadata:
            python_packages.check_python_packages(area, self.probe, self.tracked)
        self.assertCountEqual([call.args[0] for call in metadata.call_args_list], ["example", "missing"])
        package_calls = [call.args[0][call.args[0].index("versions") + 1] for call in commands.call_args_list
                         if "versions" in call.args[0]]
        self.assertEqual(Counter(package_calls), {"example": 1, "missing": 1, "pip": 1})
        example = [(row.status, row.context, row.observed, row.declared, row.candidate)
                   for row in area.findings if row.item == "example"]
        self.assertEqual(example, [
            ("pin review", "first, via packages.txt", "1.2", "example[extra]==1.2", "1.3"),
            ("update", "second", "1.2", "example<2,>=1", "1.3"),
        ])
        result = rendered(area)
        self.assertIn("example (first, via packages.txt) 1.2 -> 1.3", result)
        self.assertIn("example (second) 1.2 -> 1.3", result)
        self.assertIn("Missing\n    missing not installed", result)
        self.assertNotIn("transit", result)
        self.assertNotIn("2.0rc1", result)

    def test_python_package_pin_review_uses_the_pin_when_installation_is_newer(self):
        self.write("book/requirements.txt", "playwright==1.63.0\n")
        _, _, Version = python_packages.packaging_api()

        def releases(_probe, name, _version):
            return [Version("1.64.0"), Version("1.63.0")] if name == "playwright" else [Version("25.0")]

        area = Area("Python")
        with (patch.object(python_packages.metadata, "distribution", return_value=SimpleNamespace(version="1.65.0")),
              patch.object(python_packages, "pip_index", side_effect=releases),
              patch.object(self.probe, "run", return_value="pip 25.0 from installed pip")):
            python_packages.check_python_packages(area, self.probe, self.tracked)
        result = rendered(area)
        self.assertIn("Requires changing project requirements\n    playwright 1.63.0 -> 1.64.0 (project pin)", result)
        self.assertIn("Installation or lockfile differences\n    playwright 1.65.0", result)
        self.assertEqual(area.counts, {"pin review": 1, "drift": 1, "current": 1})

    def test_pip_keeps_only_the_public_index_when_falling_back_to_text(self):
        _, _, Version = python_packages.packaging_api()
        responses = [
            ProbeError("fixture pip does not recognize --json"),
            "example (2.0)\nAvailable versions: 2.0, 1.5, 1.0",
        ]
        configured = {
            "PIP_EXTRA_INDEX_URL": "https://extra.example.invalid/simple",
            "PIP_FIND_LINKS": "https://links.example.invalid/",
            "PIP_CONFIG_FILE": str(self.root / "pip.ini"),
        }
        with patch.dict(os.environ, configured), patch.object(self.probe, "run", side_effect=responses) as run:
            versions = python_packages.pip_index(self.probe, "example", Version)
        self.assertEqual([str(version) for version in versions], ["2.0", "1.5", "1.0"])
        self.assertEqual(run.call_count, 2)
        for call, json_requested in zip(run.call_args_list, (True, False)):
            command = call.args[0]
            self.assertEqual("--json" in command, json_requested)
            self.assertEqual(command[command.index("--index-url") + 1], "https://pypi.org/simple")
            env = call.kwargs.get("env") or {}
            self.assertEqual({key: env[key] for key in configured if key in env}, {
                "PIP_EXTRA_INDEX_URL": None, "PIP_FIND_LINKS": None, "PIP_CONFIG_FILE": os.devnull,
            })
