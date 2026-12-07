"""Check npm comparisons for declared dependencies and supported npm registries."""

import json
import os
from pathlib import Path
import shutil
import sys
from unittest.mock import call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from dependency_updates import node_packages
from dependency_updates.common import Area, ProbeError
from dependency_update_fixtures import UpdateFixture, rendered

class NodePackageTests(UpdateFixture):
    def test_windows_npm_uses_the_resolved_launcher_and_its_own_node_version(self):
        launcher = self.root / "launcher/npm.cmd"
        runtime = self.write("launcher/node.exe", "")
        cli = self.write("prefix/node_modules/npm/bin/npm-cli.js", "")
        self.write_json("prefix/node_modules/npm/package.json", {"name": "npm", "version": "10.0.0"})
        metadata = {"name": "npm", "versions": {
            "11.0.0": {"engines": {"node": ">=18"}},
            "12.0.0": {"engines": {"node": ">=22"}},
        }}
        area = Area("Node.js and npm")

        def which(name):
            self.assertEqual(name, "npm.cmd")
            return str(launcher)

        def run(command, **options):
            if command == ["node", "--version"]:
                return "v24.1.0"
            if command == [str(launcher), "version", "--json"]:
                environment = options["env"]
                cache = Path(environment["npm_config_cache"])
                self.assertTrue(cache.is_relative_to(self.root / ".agent/tmp"))
                self.assertEqual(environment["npm_config_logs_dir"], str(cache))
                self.assertIsNone(environment["NODE_OPTIONS"])
                return '{"npm":"10.0.0","node":"18.0.0"}'
            if command == [str(launcher), "root", "--global"]:
                return str(self.root / "prefix/node_modules")
            self.assertEqual(command[:2], [str(runtime), "-e"])
            self.assertEqual(command[-1], str(cli))
            self.assertEqual(json.loads(options["input_text"]), [{
                "version": "10.0.0", "ranges": [],
                "candidates": [["11.0.0", ">=18"], ["12.0.0", ">=22"]],
                "engine": "18.0.0",
            }])
            return '[{"latest":"12.0.0","allowed":"11.0.0","matches":true}]'

        with patch.object(sys, "platform", "win32"), \
             patch.object(node_packages.shutil, "which", side_effect=which), \
             patch.object(self.probe, "http", return_value=metadata), patch.object(self.probe, "run", side_effect=run), \
             patch.object(node_packages, "check_node") as check_node:
            node_packages.check_node_packages(area, self.probe, set())
        check_node.assert_called_once_with(area, self.probe, "v24.1.0")
        self.assertEqual(area.counts, {"update": 1, "review": 1})
        self.assertEqual([row.candidate for row in area.findings], ["11.0.0", "12.0.0"])
        self.assertIn("npm uses Node.js 18.0.0.", rendered(area))

    def test_npm_with_unknown_package_location_reports_version_but_leaves_comparison_open(self):
        launcher = self.root / "npm-wrapper"
        area = Area("Node.js and npm")
        payload = {"name": "npm", "versions": {"11.0.0": {"engines": {"node": ">=18"}}}}
        self.write("node_modules/npm/bin/npm-cli.js", "")
        self.write_json("node_modules/npm/package.json", {"name": "npm", "version": "9.0.0"})
        responses = ["v24.1.0", '{"npm":"10.0.0","node":"18.0.0"}', str(self.root / "node_modules")]
        with patch.object(node_packages.shutil, "which", return_value=str(launcher)), \
             patch.object(self.probe, "run", side_effect=responses) as run, \
             patch.object(self.probe, "http", return_value=payload), patch.object(node_packages, "check_node"):
            node_packages.check_node_packages(area, self.probe, set())
        self.assertEqual(run.call_count, 3)
        self.assertEqual(area.counts, {"inconclusive": 1})
        self.assertEqual((area.findings[0].item, area.findings[0].observed, area.findings[0].source),
                         ("npm", "10.0.0", node_packages.NPM_REGISTRY))
        self.assertIn("Could not check\n    npm 10.0.0 (could not identify the installed npm package", rendered(area))

    def test_failed_npm_release_lookup_keeps_the_observed_version(self):
        area = Area("Node.js and npm")
        with (patch.object(self.probe, "run", return_value="v24.1.0"),
              patch.object(node_packages, "check_node"),
              patch.object(node_packages, "npm_runtime", return_value=("10.0.0", "24.1.0", "node", "npm-cli.js", "npm")),
              patch.object(self.probe, "http", side_effect=ProbeError("fixture registry unavailable"))):
            node_packages.check_node_packages(area, self.probe, set())
        self.assertIn("Could not check\n    npm 10.0.0 (fixture registry unavailable)", rendered(area))
        self.assertNotIn("npm uses Node.js", rendered(area))

    def npm_fixture_environment(self):
        if not shutil.which("npm.cmd" if sys.platform == "win32" else "npm"):
            self.skipTest("npm is required to read its configuration and interpret package specs")
        userconfig = self.write("user.npmrc", "")
        globalconfig = self.write("global.npmrc", "")
        env = {key: value for key, value in os.environ.items() if not key.lower().startswith("npm_config_")}
        return {**env, "npm_config_userconfig": str(userconfig), "npm_config_globalconfig": str(globalconfig)}

    def write_book_npm_inputs(self):
        directory = "tools/bootstrap/book-to-markdown"
        version = "0.18.2"
        dependencies = {"katex": version}
        self.write_json(f"{directory}/package.json", {"dependencies": dependencies})
        self.write_json(f"{directory}/package-lock.json", {"lockfileVersion": 3, "packages": {
            "": {"dependencies": dependencies},
            "node_modules/commander": {"version": "8.3.0",
                                       "resolved": "https://registry.npmjs.org/commander/-/commander-8.3.0.tgz"},
            "node_modules/katex": {"version": version, "dependencies": {"commander": "^8.3.0"},
                                   "resolved": f"https://registry.npmjs.org/katex/-/katex-{version}.tgz"},
        }})
        return directory

    def test_npm_does_not_query_public_package_when_config_replaces_the_lock_registry(self):
        env = self.npm_fixture_environment()
        directory = self.write_book_npm_inputs()
        package = "https://registry.npmjs.org/katex"
        private = "https://mirror.example.invalid/npm/"
        for setting in ("project npmrc", "environment", "protected credentials"):
            with self.subTest(setting=setting):
                registry = ("https://fixture-user:fixture-password@mirror.example.invalid/npm/"
                            if setting == "protected credentials" else private)
                configured = dict(env)
                if setting != "project npmrc":
                    configured["npm_config_registry"] = registry
                self.write(f"{directory}/.npmrc", f"registry={private}\n" if setting == "project npmrc" else "")
                area = Area("Node.js and npm")
                with (patch.dict(os.environ, configured, clear=True),
                      patch.object(node_packages, "check_node"),
                      patch.object(self.probe, "http", return_value={"name": "npm", "versions": {"99.0.0": {}}})
                      as http):
                    node_packages.check_node_packages(area, self.probe, self.tracked)
                self.assertNotIn(package, [call.args[0] for call in http.call_args_list])
                http.assert_called_once_with("https://registry.npmjs.org/npm", "application/vnd.npm.install-v1+json")
                expected = "Could not check\n    katex 0.18.2 ("
                if setting != "protected credentials":
                    expected += "the configured npm registry needs a separate check)"
                self.assertIn(expected, rendered(area))
                self.assertNotIn("fixture-password", rendered(area))

    def test_npm_does_not_query_public_package_for_new_direct_sources_with_the_old_lock(self):
        env = self.npm_fixture_environment()
        directory = self.write_book_npm_inputs()
        for spec in ("https://fixture-user:fixture-password@packages.example.invalid/katex.tgz",
                     "git+https://fixture-user:fixture-password@git.example.invalid/katex.git#main", "1.2.3-fixture.tgz"):
            with self.subTest(scheme=spec.split(":", 1)[0]):
                self.write_json(f"{directory}/package.json", {"dependencies": {"katex": spec}})
                area = Area("Node.js and npm")
                with (patch.dict(os.environ, env, clear=True), patch.object(node_packages, "check_node"),
                      patch.object(self.probe, "http", return_value={"name": "npm", "versions": {"99.0.0": {}}})
                      as http):
                    node_packages.check_node_packages(area, self.probe, self.tracked)
                http.assert_called_once_with("https://registry.npmjs.org/npm", "application/vnd.npm.install-v1+json")
                self.assertIn("Could not check\n    katex 0.18.2 (the version or dependency source needs a separate check)",
                              rendered(area))
                self.assertIsNone(next(row for row in area.findings if row.item == "katex").declared)
                self.assertNotIn("fixture-password", rendered(area))

    def test_npm_treats_the_default_https_port_as_the_public_registry(self):
        env = self.npm_fixture_environment()
        directory = self.write_book_npm_inputs()
        lockfile = self.root / directory / "package-lock.json"
        original_lock = lockfile.read_text(encoding="utf-8")
        public = "https://registry.npmjs.org/"
        with_port = "https://registry.npmjs.org:443/"

        def http(url, _accept):
            name = url.rsplit("/", 1)[-1]
            return {"name": name, "versions": {"99.0.0": {}}}

        for registry, locked_registry in ((with_port, public), (public, with_port)):
            with self.subTest(registry=registry, locked_registry=locked_registry):
                self.write(f"{directory}/.npmrc", f"registry={registry}\n")
                self.write(f"{directory}/package-lock.json", original_lock.replace(public, locked_registry))
                area = Area("Node.js and npm")
                with (patch.dict(os.environ, env, clear=True), patch.object(node_packages, "check_node"),
                      patch.object(self.probe, "http", side_effect=http) as requests):
                    node_packages.check_node_packages(area, self.probe, self.tracked)
                self.assertCountEqual([call.args[0] for call in requests.call_args_list],
                                      [public + "npm", public + "katex"])
                self.assertIn("katex 0.18.2 -> 99.0.0", rendered(area))

    def test_npm_checks_scoped_packages_only_when_that_scope_uses_the_public_registry(self):
        env = self.npm_fixture_environment()
        self.write("tools/book/.npmrc", "@mirror:registry=https://mirror.example.invalid/npm/\n")
        dependencies = {"@mirror/widget": "1.0.0", "@public/widget": "1.0.0"}
        self.write_json("tools/book/package.json", {"dependencies": dependencies})
        self.write_json("tools/book/package-lock.json", {"packages": {
            f"node_modules/{name}": {"version": version,
                                     "resolved": f"https://registry.npmjs.org/{name}/-/widget-{version}.tgz"}
            for name, version in dependencies.items()
        }})
        area = Area("Node.js and npm")

        def http(url, _accept):
            name = "npm" if url.endswith("/npm") else "@public/widget"
            return {"name": name, "versions": {"100.0.0": {}}}

        with (patch.dict(os.environ, env, clear=True), patch.object(node_packages, "check_node"),
              patch.object(self.probe, "http", side_effect=http) as requests):
            node_packages.check_node_packages(area, self.probe, self.tracked)
        self.assertCountEqual([call.args[0] for call in requests.call_args_list],
                              ["https://registry.npmjs.org/npm", "https://registry.npmjs.org/%40public%2Fwidget"])
        report = rendered(area)
        self.assertIn("@mirror/widget 1.0.0 (the configured npm registry needs a separate check)", report)
        self.assertIn("@public/widget 1.0.0 -> 100.0.0", report)

    def test_npm_requires_public_scope_metadata_and_a_public_locked_source(self):
        env = self.npm_fixture_environment()
        public = "https://registry.npmjs.org/"
        private = "https://mirror.example.invalid/npm/"
        locked_registries = {"@public/widget": public, "@public/other": private, "@mirror/widget": public}
        self.write_json("tools/book/package.json", {"dependencies": dict.fromkeys(locked_registries, "1.0.0")})
        self.write_json("tools/book/package-lock.json", {"packages": {
            f"node_modules/{name}": {"version": "1.0.0", "resolved": f"{registry}{name}/-/widget-1.0.0.tgz"}
            for name, registry in locked_registries.items()
        }})

        def http(url, _accept):
            name = "npm" if url.endswith("/npm") else "@public/widget"
            return {"name": name, "versions": {"99.0.0": {}}}

        for replacement in ("never", "npmjs", "always"):
            with self.subTest(replacement=replacement):
                self.write("tools/book/.npmrc", f"registry={private}\n@public:registry={public}\n"
                                              f"replace-registry-host={replacement}\n")
                area = Area("Node.js and npm")
                with (patch.dict(os.environ, env, clear=True), patch.object(node_packages, "check_node"),
                      patch.object(self.probe, "http", side_effect=http) as requests):
                    node_packages.check_node_packages(area, self.probe, self.tracked)
                expected = [public + "npm"]
                if replacement == "never":
                    expected.append(public + "%40public%2Fwidget")
                    self.assertIn("@public/widget 1.0.0 -> 99.0.0", rendered(area))
                else:
                    self.assertIn("@public/widget 1.0.0 (the configured npm registry needs a separate check)",
                                  rendered(area))
                self.assertCountEqual([call.args[0] for call in requests.call_args_list], expected)
                self.assertIn("@public/other 1.0.0 (check the declared package source separately)", rendered(area))
                self.assertIn("@mirror/widget 1.0.0 (the configured npm registry needs a separate check)", rendered(area))

    def test_npm_queries_only_packages_declared_in_manifest_without_node_modules(self):
        env = self.npm_fixture_environment()
        self.write_json("tools/book/package.json", {"dependencies": {"katex": "0.18.2"}})
        self.write_json("tools/book/package-lock.json", {"packages": {
            "": {"dependencies": {"katex": "0.18.2"}},
            "node_modules/commander": {"version": "8.3.0",
                                       "resolved": "https://registry.npmjs.org/commander/-/commander-8.3.0.tgz"},
            "node_modules/katex": {"version": "0.18.2", "dependencies": {"commander": "^8.3.0"},
                                   "resolved": "https://registry.npmjs.org/katex/-/katex-0.18.2.tgz"},
        }})
        index = {
            "katex": {"0.18.2": {}, "0.19.1": {}},
            "commander": {"8.3.0": {}, "8.4.0": {}, "15.1.0": {}, "16.0.0-beta.1": {}},
            "npm": {"90.0.0": {"engines": {"node": ">=10"}},
                    "100.0.0": {"engines": {"node": ">=100"}}},
        }

        def http(url, accept):
            self.assertEqual(accept, "application/vnd.npm.install-v1+json")
            name = url.rsplit("/", 1)[-1]
            return {"name": name, "versions": index[name]}

        area = Area("Node.js and npm")
        self.assertFalse((self.root / "tools/book/node_modules").exists())
        with (patch.dict(os.environ, env, clear=True), patch.object(self.probe, "http", side_effect=http) as requests,
              patch.object(node_packages, "check_node")):
            node_packages.check_node_packages(area, self.probe, self.tracked)
        self.assertCountEqual([call.args[0] for call in requests.call_args_list],
                              ["https://registry.npmjs.org/npm", "https://registry.npmjs.org/katex"])
        self.assertCountEqual([
            (row.status, row.item, row.observed, row.declared, row.candidate, row.context)
            for row in area.findings if row.item != "npm"
        ], [
            ("pin review", "katex", "0.18.2", "0.18.2", "0.19.1", "book"),
        ])
        report = rendered(area)
        self.assertNotIn("commander", report)
        self.assertRegex(report, r"npm [^\n]+ -> 90\.0\.0")
        self.assertRegex(report, r"npm [^\n]+ -> 100\.0\.0")
        self.assertNotIn("16.0.0-beta", report)
        self.assertFalse((self.root / "tools/book/node_modules").exists())
