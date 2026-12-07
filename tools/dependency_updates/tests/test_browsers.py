"""Check discovery and release comparisons for the default Book Review browser."""

import json
import os
from pathlib import Path
import shutil
import sys
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from dependency_updates import browsers
from dependency_updates.common import Area, ProbeError
from dependency_update_fixtures import UpdateFixture, rendered

class BrowserUpdateTests(UpdateFixture):
    def test_current_edge_is_sufficient_without_a_bundled_browser_or_its_metadata(self):
        node = shutil.which("node")
        if node is None:
            self.skipTest("Node.js is required to run the Playwright driver fixture")
        edge = self.write("Edge/msedge.exe", "")
        chromium = self.root / "Chromium/chrome.exe"
        paths = json.dumps({"msedge": str(edge), "chromium": str(chromium)})
        self.write("playwright/driver/package/lib/coreBundle.js", f"""
const paths = {paths};
exports.registry = {{
    findExecutable(channel) {{
        return {{ executablePath: () => paths[channel] }};
    }}
}};
""")
        playwright = SimpleNamespace(locate_file=lambda path: self.root / path)
        releases = [
            {"Product": "Beta", "Releases": [
                {"Platform": "Windows", "Architecture": "x64", "ProductVersion": "151.0.1.2"},
            ]},
            {"Product": "Stable", "Releases": [
                {"Platform": "Windows", "Architecture": "arm64", "ProductVersion": "150.0.1.5"},
                {"Platform": "MacOS", "Architecture": "universal", "ProductVersion": "150.0.1.4"},
                {"Platform": "Windows", "Architecture": "x86", "ProductVersion": "150.0.1.3"},
                {"Platform": "Windows", "Architecture": "x64", "ProductVersion": "150.0.1.2"},
            ]},
        ]
        area = Area("Microsoft Edge Stable for Book Review")
        with (patch.dict(os.environ, {"PLAYWRIGHT_NODEJS_PATH": node}),
              patch.object(browsers.metadata, "distribution", return_value=playwright),
              patch.object(browsers, "edge_installed_version", return_value=((150, 0, 1, 2), "windows", "x64"))
              as read_version,
              patch.object(self.probe, "http", return_value=releases) as requests):
            browsers.check_browsers(area, self.probe, self.tracked)
        read_version.assert_called_once_with(self.probe, edge)
        requests.assert_called_once_with(browsers.EDGE_RELEASES)
        self.assertEqual(area.counts, {"current": 1})
        self.assertEqual(rendered(area), "  No updates found.\n")

    def test_windows_edge_version_reads_the_given_path_with_pwsh(self):
        edge = self.root / "Edge [Stable]/msedge.exe"
        with (patch.object(sys, "platform", "win32"),
              patch.object(browsers, "windows_architecture", return_value="x64") as architecture,
              patch.object(self.probe, "run", return_value="150.0.1.2") as run):
            self.assertEqual(browsers.edge_installed_version(self.probe, edge), ((150, 0, 1, 2), "windows", "x64"))
        run.assert_called_once_with(
            ["pwsh", "-NoProfile", "-NonInteractive", "-Command",
             "(Get-Item -LiteralPath $env:AMIGA_EDGE_PROBE_PATH).VersionInfo.ProductVersion"],
            env={"AMIGA_EDGE_PROBE_PATH": str(edge)},
        )
        architecture.assert_called_once_with(edge)

    def test_edge_uses_the_newest_release_for_the_matching_stable_platform_and_architecture(self):
        edge = self.write("Edge/msedge.exe", "")
        releases = [
            {"Product": "Dev", "Releases": [
                {"Platform": "Windows", "Architecture": "x64", "ProductVersion": "152.0.2.1"},
            ]},
            {"Product": "Stable", "Releases": [
                {"Platform": "Windows", "Architecture": "x64", "ProductVersion": "150.0.1.2"},
                {"Platform": "Windows", "Architecture": "x64", "ProductVersion": "150.0.1.3"},
                {"Platform": "Linux", "Architecture": "x64", "ProductVersion": "150.0.1.4"},
                {"Platform": "Windows", "Architecture": "arm64", "ProductVersion": "150.0.1.5"},
            ]},
        ]
        area = Area("Microsoft Edge Stable for Book Review")
        with (patch.object(browsers, "edge_installed_version", return_value=((150, 0, 1, 1), "windows", "x64")),
              patch.object(self.probe, "http", return_value=releases) as requests):
            browsers.check_edge(area, self.probe, edge)
        requests.assert_called_once_with("https://edgeupdates.microsoft.com/api/products")
        self.assertEqual(area.counts, {"update": 1})
        self.assertIn("Microsoft Edge Stable 150.0.1.1 -> 150.0.1.3", rendered(area))
        self.assertNotIn("is up to date", rendered(area))

    def test_missing_edge_is_reported_as_the_default_book_review_browser(self):
        playwright = SimpleNamespace(locate_file=lambda path: self.root / path)
        for executable in (None, str(self.root / "Edge/msedge.exe")):
            with self.subTest(executable=executable):
                area = Area("Microsoft Edge Stable for Book Review")
                with (patch.object(browsers.metadata, "distribution", return_value=playwright),
                      patch.object(self.probe, "run", return_value=json.dumps(executable)),
                      patch.object(self.probe, "http") as requests):
                    browsers.check_browsers(area, self.probe, self.tracked)
                requests.assert_not_called()
                self.assertEqual(area.counts, {"missing": 1})
                self.assertIn("Missing\n    Microsoft Edge Stable not found (default Book Review browser)",
                              rendered(area))
                self.assertNotIn("is up to date", rendered(area))

    def test_failed_edge_release_lookup_keeps_the_observed_version(self):
        edge = self.write("Edge/msedge.exe", "")
        area = Area("Microsoft Edge Stable for Book Review")
        with (patch.object(browsers, "edge_installed_version", return_value=((158, 0, 4370, 33), "windows", "x64")),
              patch.object(self.probe, "http", side_effect=ProbeError("fixture release feed unavailable"))):
            browsers.check_edge(area, self.probe, edge)
        self.assertIn("Could not check\n    Microsoft Edge Stable 158.0.4370.33 (fixture release feed unavailable)",
                      rendered(area))
        self.assertNotIn("is up to date", rendered(area))
