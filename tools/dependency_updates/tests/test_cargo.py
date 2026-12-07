"""Check direct Cargo dependency comparisons and Cargo configuration."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import sys
from unittest.mock import ANY, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from dependency_updates import cargo
from dependency_updates.common import Area, Finding, ProbeError
from dependency_update_fixtures import UpdateFixture, rendered

class CargoFixturePath(type(Path())):
    @property
    def parents(self):
        # Cargo can inspect the fixture's parent without reading host settings.
        return super().parents[:1]


class CargoUpdateTests(UpdateFixture):
    @contextmanager
    def cargo_environment(self, home="home"):
        with patch.object(self.probe, "root", CargoFixturePath(self.root)), \
             patch.dict(os.environ, {"CARGO_HOME": str(home)}, clear=True):
            yield

    def test_cargo_reports_only_changes_tied_to_direct_declarations_by_locked_version(self):
        self.write(".cargo/config.toml", """
include = [
    { path = "sccache.local.toml", optional = true },
    "profiles/build.toml",
    { path = "missing.toml", optional = true },
]
[build]
jobs = 8
""")
        self.write(".cargo/sccache.local.toml", '[build]\nrustc-wrapper = "sccache"\n')
        self.write(".cargo/profiles/build.toml", 'include = ["../sccache.local.toml"]\n')
        self.write("Cargo.toml", """
[workspace]
members = ["crates/*"]
[workspace.dependencies]
shared = { package = "lemma", version = "1.2", optional = true }
""")
        self.write("crates/a/Cargo.toml", """
[package]
name = "member-a"
[target.'cfg(windows)'.build-dependencies]
shared.workspace = true
""")
        self.write("crates/b/Cargo.toml", """
[package]
name = "member-b"
[dev-dependencies]
lemma = "2.1"
""")
        lock = self.write("Cargo.lock", """
version = 4
[[package]]
name = "member-a"
version = "0.1.0"
dependencies = ["lemma 1.2.0"]
[[package]]
name = "member-b"
version = "0.1.0"
dependencies = ["lemma 2.1.0"]
[[package]]
name = "lemma"
version = "1.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
[[package]]
name = "lemma"
version = "2.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
[[package]]
name = "transitive"
version = "1.9.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
""")
        before = lock.read_bytes()

        def http(url, accept, *, batch):
            self.assertEqual((url, accept), ("https://index.crates.io/le/mm/lemma", "text/plain"))
            return "\n".join(json.dumps({"name": "lemma", "vers": version, "yanked": yanked})
                             for version, yanked in [("1.3.0", False), ("2.2.0", False),
                                                    ("3.0.0", False), ("4.0.0", True), ("4.0.1-rc.1", False)])

        def resolver(command, *, timeout, combine, env):
            self.assertEqual(command, ["cargo", "+stable", "update", "--dry-run", "--color", "never"])
            self.assertTrue(combine)
            self.assertLessEqual(timeout, 60)
            self.assertTrue(Path(env["CARGO_HOME"]).is_relative_to(self.root / ".agent/tmp"))
            return ("Locking 4 packages to latest compatible versions\n"
                    "    Updating lemma v1.2.0 -> v1.3.0 (available: v3.0.0)\n"
                    "    Updating lemma v2.1.0 -> v2.2.0 (available: v3.0.0)\n"
                    "    Updating transitive v1.9.0 -> v1.9.1\n"
                    "      Adding lemma v3.0.0\n"
                    "warning: aborting update due to dry run")

        area = Area("Cargo")
        with self.cargo_environment(), \
             patch.object(self.probe, "http", side_effect=http) as requests, \
             patch.object(self.probe, "run", side_effect=resolver):
            cargo.check_crates(area, self.probe, self.tracked)
        requests.assert_called_once()
        self.assertEqual(lock.read_bytes(), before)
        self.assertEqual(area.counts, {"update": 2, "pin review": 2})
        self.assertCountEqual([
            (row.status, row.item, row.observed, row.declared, row.candidate, row.context)
            for row in area.findings
        ], [
            ("update", "lemma", "1.2.0", "1.2", "1.3.0", None),
            ("update", "lemma", "2.1.0", "2.1", "2.2.0", None),
            ("pin review", "lemma", "1.2.0", "1.2", "3.0.0", "member-a"),
            ("pin review", "lemma", "2.1.0", "2.1", "3.0.0", "member-b"),
        ])
        result = rendered(area)
        self.assertIn("Updates within current requirements\n    lemma 1.2.0 -> 1.3.0", result)
        self.assertIn("lemma (member-a) 1.2.0 -> 3.0.0", result)
        self.assertIn("lemma (member-b) 2.1.0 -> 3.0.0", result)
        self.assertNotIn("transitive", result)
        self.assertNotIn("resolver addition", result)

    def test_cargo_pairs_split_changes_for_the_declared_objc2_version(self):
        self.write("Cargo.toml", """
[package]
name = "gui"
[target.'cfg(target_os = "macos")'.dependencies]
objc2 = "0.6"
""")
        lock = self.write("Cargo.lock", """
version = 4
[[package]]
name = "gui"
version = "0.1.0"
dependencies = ["objc2 0.6.4"]
[[package]]
name = "objc2"
version = "0.5.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
[[package]]
name = "objc2"
version = "0.6.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
""")
        before = lock.read_bytes()
        output = ("     Locking 3 packages to latest Rust compatible versions\n"
                  "    Removing objc2 v0.5.2\n"
                  "    Removing objc2 v0.6.4\n"
                  "      Adding objc2 v0.5.3 (available: v0.6.5)\n"
                  "      Adding objc2 v0.6.5\n"
                  "      Adding unrelated v1.0.0\n"
                  "warning: not updating lockfile due to dry run")
        area = Area("Cargo")
        with self.cargo_environment(), \
             patch.object(cargo, "registry_release", return_value=(0, 6, 5)), \
             patch.object(self.probe, "run", return_value=output):
            cargo.check_crates(area, self.probe, self.tracked)

        self.assertEqual(lock.read_bytes(), before)
        self.assertEqual(area.findings, [
            Finding("update", "objc2", observed="0.6.4", declared="0.6", candidate="0.6.5",
                    source="cargo +stable update --dry-run", within_requirements=True),
        ])
        self.assertIn("Updates within current requirements\n    objc2 0.6.4 -> 0.6.5", rendered(area))

    def test_cargo_keeps_a_real_removal_and_an_explicit_downgrade(self):
        lemma = {"name": "lemma", "version": "0.5.2", "source": cargo.CRATES_IO}
        widget = {"name": "widget", "version": "1.3.2", "source": cargo.CRATES_IO}
        direct = [
            (cargo.Declaration("Cargo.toml", "gui", "lemma", "=0.5.2", cargo.CRATES_IO), [lemma]),
            (cargo.Declaration("Cargo.toml", "gui", "widget", "1.2", cargo.CRATES_IO), [widget]),
        ]
        area = Area("Cargo")
        cargo.resolved_updates(area, [lemma, widget], direct, """
     Locking 2 packages to latest compatible versions
    Removing lemma v0.5.2
      Adding lemma v0.6.1
 Downgrading widget v1.3.2 -> v1.2.9 (available: v1.3.2)
""")
        result = rendered(area)
        self.assertIn("lemma 0.5.2 -> removed", result)
        self.assertIn("widget 1.3.2 -> 1.2.9", result)
        self.assertEqual(area.counts, {"update": 2})

    def test_cargo_keeps_removal_evidence_when_no_unique_new_version_is_established(self):
        old = {"name": "lemma", "version": "0.5.2", "source": cargo.CRATES_IO}
        other = {"name": "lemma", "version": "0.7.1", "source": cargo.CRATES_IO}
        requirement = ">=0.5, <0.9"
        cases = [
            ("two compatible additions", [], [requirement],
             ["Adding lemma v0.6.5", "Adding lemma v0.7.1"], "0.6.5, 0.7.1"),
            ("unchanged compatible version", [other], [requirement],
             ["Adding lemma v0.6.5"], "0.6.5, 0.7.1"),
            ("only the unchanged compatible version", [other], [requirement], [], "0.7.1"),
            ("competing explicit update target", [other], [requirement],
             ["Adding lemma v0.6.5", "Updating lemma v0.7.1 -> v0.7.2"], "0.6.5, 0.7.2"),
            ("source annotation", [], [requirement],
             ["Adding lemma v0.6.5 (registry `alternative`)"], "0.6.5"),
            ("prerelease", [], [requirement], ["Adding lemma v0.6.5-beta.1"], "0.6.5-beta.1"),
            ("addition matches only one declaration", [], [requirement, "=0.5.2"],
             ["Adding lemma v0.6.5"], "0.6.5"),
        ]
        for scenario, extra_locked, requirements, changes, remaining in cases:
            with self.subTest(scenario=scenario):
                direct = [(cargo.Declaration("Cargo.toml", f"member-{index}", "lemma", value, cargo.CRATES_IO), [old])
                          for index, value in enumerate(requirements)]
                output = "\n".join([f"Locking {len(changes)} packages", "Removing lemma v0.5.2", *changes])
                area = Area("Cargo")
                cargo.resolved_updates(area, [old, *extra_locked], direct, output)

                self.assertEqual(area.counts, {"inconclusive": 1})
                finding, = area.findings
                self.assertEqual((finding.item, finding.observed, finding.declared, finding.candidate),
                                 ("lemma", "0.5.2", ", ".join(sorted(requirements)), None))
                result = rendered(area)
                self.assertIn("Could not check\n    lemma 0.5.2 (Cargo removed this locked version.", result)
                self.assertIn(f"Could not establish a replacement among {remaining})", result)
                self.assertNotIn("->", result)

    def test_cargo_rejects_split_changes_when_resolver_summary_does_not_match(self):
        old = {"name": "lemma", "version": "0.5.2", "source": cargo.CRATES_IO}
        direct = [(cargo.Declaration("Cargo.toml", "gui", "lemma", "0.5", cargo.CRATES_IO), [old])]
        area = Area("Cargo")
        with self.assertRaisesRegex(ProbeError, "resolver summary and package changes did not match"):
            cargo.resolved_updates(area, [old], direct, """
     Locking 2 packages to latest compatible versions
    Removing lemma v0.5.2
      Adding lemma v0.5.3
""")
        self.assertEqual(area.findings, [])

    def test_cargo_home_publish_age_keeps_direct_release_comparison(self):
        home = self.root / "home"
        self.write("home/config.toml", 'include = ["publish.toml"]\n')
        config = self.write("home/publish.toml", '[registry]\nglobal-min-publish-age = "7 days"\n')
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
        original = config.read_bytes()
        area = Area("Cargo")
        with self.cargo_environment(home), \
             patch.object(self.probe, "http", return_value='{"name":"lemma","vers":"2.0.0","yanked":false}') as http, \
             patch.object(self.probe, "run", return_value="Locking 0 packages") as run:
            cargo.check_crates(area, self.probe, self.tracked)
        run.assert_not_called()
        http.assert_called_once_with("https://index.crates.io/le/mm/lemma", "text/plain", batch=ANY)
        self.assertEqual(area.counts, {"pin review": 1, "inconclusive": 1})
        self.assertIn(Finding("pin review", "lemma", observed="1.0.0", declared="1.0", candidate="2.0.0",
                              source=cargo.CRATES_INDEX, context="top"), area.findings)
        self.assertIn("Could not check\n    resolved updates (the isolated cache would omit Cargo home configuration)",
                      rendered(area))
        self.assertEqual(config.read_bytes(), original)

    def test_cargo_home_missing_optional_include_keeps_resolver_available(self):
        self.write("home/config.toml", 'include = [{ path = "publish.toml", optional = true }]\n')
        with self.cargo_environment():
            self.assertFalse(cargo.cargo_configuration(self.probe))

    def test_cargo_detects_source_override_above_workspace(self):
        config = self.root.parent / ".cargo" / "config.toml"
        config.parent.mkdir()
        config.write_text('paths = ["local"]\n', encoding="utf-8")
        with self.cargo_environment():
            with self.assertRaisesRegex(ProbeError, "source overrides") as caught:
                cargo.cargo_configuration(self.probe)
        self.assertIn(str(config), str(caught.exception))

    def test_cargo_nested_source_override_blocks_registry_lookup(self):
        self.write(".cargo/config.toml", 'include = ["profiles/build.toml"]\n')
        self.write(".cargo/profiles/build.toml", 'include = [{ path = "override.toml", optional = true }]\n')
        self.write("Cargo.toml", '[package]\nname = "top"\n[dependencies]\nlemma = "1.0"\n')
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
        for override in (
            '[source.crates-io]\nreplace-with = "other"\n[source.other]\nregistry = "https://example.test/"\n',
            '[registries.other]\nindex = "https://example.test/"\n',
            '[patch.crates-io]\nlemma = { path = "local" }\n',
            'paths = ["local"]\n',
        ):
            with self.subTest(override=override):
                path = self.write(".cargo/profiles/override.toml", override)
                area = Area("Cargo")
                with self.cargo_environment(), \
                     patch.object(self.probe, "http") as http, patch.object(self.probe, "run") as run:
                    with self.assertRaisesRegex(ProbeError, "source overrides") as caught:
                        cargo.check_crates(area, self.probe, self.tracked)
                self.assertIn(str(path), str(caught.exception))
                http.assert_not_called()
                run.assert_not_called()

    def test_cargo_reports_the_file_and_reason_for_invalid_includes(self):
        bad_config = self.write(".cargo/bad.toml", "[build\n")
        directory = self.root / ".cargo" / "directory.toml"
        directory.mkdir()
        missing = self.root / ".cargo" / "missing.toml"
        with self.cargo_environment():
            for value, reason, included in (
                ("false", "expected an array", None),
                ("[0]", "expected a path or table", None),
                ('[{ path = "missing.toml", optional = "true" }]', "optional must be a boolean", None),
                ('[{ optional = true }]', "path must be a string", None),
                ('[{ path = "missing.txt", optional = true }]', r"missing\.txt.*\.toml", None),
                ('["missing.toml"]', "not found", missing),
                ('[{ path = "bad.toml", optional = true }]', "line 1", bad_config),
                ('[{ path = "directory.toml", optional = true }]', "could not read", directory),
            ):
                with self.subTest(value=value):
                    config = self.write(".cargo/config.toml", f"include = {value}\n")
                    with self.assertRaisesRegex(ProbeError, reason) as caught:
                        cargo.cargo_configuration(self.probe)
                    self.assertIn(str(included or config), str(caught.exception))

    def test_cargo_reports_cycle_through_parent_relative_include(self):
        config = self.write(".cargo/config.toml", 'include = ["profiles/build.toml"]\n')
        self.write(".cargo/profiles/build.toml", 'include = ["../config.toml"]\n')
        with self.cargo_environment():
            with self.assertRaisesRegex(ProbeError, "include cycle") as caught:
                cargo.cargo_configuration(self.probe)
        self.assertIn(str(config), str(caught.exception))

    def test_failed_crates_index_keeps_each_direct_lock_version(self):
        self.write("Cargo.toml", '[workspace]\nmembers = ["apps/*"]\n')
        self.write("apps/gui/Cargo.toml", '[package]\nname = "gui"\n[dependencies]\negui = "0.32"\n')
        self.write("apps/preview/Cargo.toml", '[package]\nname = "preview"\n[dependencies]\negui = "0.31"\n')
        self.write("Cargo.lock", """
[[package]]
name = "gui"
version = "0.1.0"
dependencies = ["egui 0.32.3"]
[[package]]
name = "preview"
version = "0.1.0"
dependencies = ["egui 0.31.1"]
[[package]]
name = "egui"
version = "0.32.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
[[package]]
name = "egui"
version = "0.31.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
""")
        area = Area("Cargo")
        with (patch.object(cargo, "cargo_configuration", return_value=False),
              patch.object(self.probe, "http", side_effect=ProbeError("fixture index unavailable")) as http,
              patch.object(self.probe, "run", return_value="Locking 0 packages") as run):
            cargo.check_crates(area, self.probe, self.tracked)
        http.assert_called_once_with("https://index.crates.io/eg/ui/egui", "text/plain", batch=ANY)
        self.assertEqual(run.call_args.args[0][:4], ["cargo", "+stable", "update", "--dry-run"])
        self.assertEqual(area.counts, {"inconclusive": 2, "current": 2})
        self.assertIn("egui (gui) 0.32.3 (fixture index unavailable)", rendered(area))
        self.assertIn("egui (preview) 0.31.1 (fixture index unavailable)", rendered(area))

    def test_incomplete_cargo_comparison_keeps_the_exact_linked_prerelease(self):
        self.write("Cargo.toml", '[package]\nname = "top"\n[dependencies]\nlemma = "=1.2.3-rc.1"\n')
        self.write("Cargo.lock", """
[[package]]
name = "top"
version = "0.1.0"
dependencies = ["lemma 1.2.3-rc.1"]
[[package]]
name = "lemma"
version = "1.2.3-rc.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
[[package]]
name = "lemma"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
""")
        index = json.dumps({"name": "lemma", "vers": "1.2.3", "yanked": False})
        unavailable = "fixture index unavailable"
        for response, reason in ((ProbeError(unavailable), unavailable),
                                 (index, "no matching stable registry version could be tied to this declaration")):
            with self.subTest(reason=reason):
                area = Area("Cargo")
                with (patch.object(cargo, "cargo_configuration", return_value=False),
                      patch.object(self.probe, "http", side_effect=[response]) as http,
                      patch.object(self.probe, "run", return_value="Locking 0 packages")):
                    cargo.check_crates(area, self.probe, self.tracked)
                http.assert_called_once_with("https://index.crates.io/le/mm/lemma", "text/plain", batch=ANY)
                self.assertEqual(area.counts, {"inconclusive": 1})
                self.assertEqual([(row.item, row.context, row.observed, row.detail) for row in area.findings],
                                 [("lemma", "top", "1.2.3-rc.1", reason)])
                self.assertIn(f"lemma 1.2.3-rc.1 ({reason})", rendered(area))
