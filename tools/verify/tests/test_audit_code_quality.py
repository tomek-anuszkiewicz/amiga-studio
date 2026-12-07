"""Exit-status contract for evidence-based quality findings."""

import contextlib
import importlib.util
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "check"))
import audit_code_quality as audit


class CodeQualityExitStatus(unittest.TestCase):
    def run_audit(self, dead, zombies, visibility, accessors):
        output = io.StringIO()
        with (
            patch.object(sys, "argv", ["audit_code_quality.py"]),
            patch.object(audit, "scan_dead_and_zombie_code", return_value=(dead, zombies)),
            patch.object(audit, "scan_least_visibility", return_value=visibility),
            patch.object(audit, "scan_accessor_conventions", return_value=accessors),
            contextlib.redirect_stdout(output),
        ):
            result = audit.main()
        return result, output.getvalue()

    def test_visibility_suggestions_do_not_fail_quality_gate(self):
        suggestion = {
            "crate": "example", "name": "public_api", "file": "crates/example/src/example.rs",
            "line": 1, "recommended": "pub(crate)", "reason": "Only called within crate",
        }
        result, output = self.run_audit([], [], [suggestion], [])
        self.assertEqual(result, 0)
        self.assertIn("1 visibility suggestions (advisory)", output)

    def test_dead_code_still_fails_quality_gate(self):
        finding = {"kind": "fn", "crate": "example", "name": "unused", "file": "example.rs", "line": 1}
        result, _ = self.run_audit([finding], [], [], [])
        self.assertEqual(result, 1)

    def test_relocated_fps_files_keep_gui_production_and_external_test_roles(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            crates = root / "crates"
            gui = crates / "gui"
            game = root / "tests/fps/runners/gui"
            moved_sources = {game / name for name in
                             ("session.rs", "browser.rs", "focus.rs", "progress.rs", "protocol.rs")}
            moved_sources.update({
                root / "tests/fps/mixed_load_fps/window.rs",
                root / "tests/fps/floppy_fps/window.rs",
            })
            moved_tests = {
                game / "tests/test_game_fps.rs",
                game / "tests/test_focus.rs",
                game / "tests/test_progress.rs",
                game / "tests/test_window.rs",
                root / "tests/fps/mixed_load_fps/tests/test_mixed_load_fps_loader.rs",
                root / "tests/fps/floppy_fps/tests/test_sample.rs",
            }
            app, owner = gui / "src/app.rs", gui / "src/host_owner.rs"
            files = dict.fromkeys(moved_sources, "")
            files.update(dict.fromkeys(moved_tests, "fn test_case() { observe_test_only_fps(); }\n"))
            files.update({
                gui / "Cargo.toml": "[package]\nname = 'gui'\n",
                app: "fn update_app() { measure_game_progress(); }\n",
                owner: "pub fn observe_game_frame() {}\n",
                game / "session.rs": (
                    "pub fn measure_game_progress() {}\npub fn observe_test_only_fps() {}\n"
                ),
                game / "progress.rs": "fn progress() { observe_game_frame(); }\n",
                game / "protocol.rs": "pub(crate) fn unused_fps_reply() {}\n",
                game / "browser.rs": "impl Game {\nfn get_browser_state(&self) {}\n}\n",
                game / "unselected.rs": "fn outside_scope() { unused_fps_reply(); }\n",
            })
            for path, content in files.items():
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")
            with patch.multiple(audit, REPO_ROOT=root, CRATES_DIR=crates,
                                _SOURCE_FILES_CACHE={}, _INVERTED_INDEX_CACHE={}):
                production, tests = audit.collect_source_files()
                self.assertCountEqual(production, moved_sources | {app, owner})
                self.assertCountEqual(tests, moved_tests)
                dead, zombies = audit.scan_dead_and_zombie_code()
                visibility = audit.scan_least_visibility()
                accessors = audit.scan_accessor_conventions()
            self.assertEqual([(item["crate"], item["name"]) for item in dead], [("gui", "unused_fps_reply")])
            self.assertEqual(
                [(item["name"], item["prod_callers_count"], item["test_callers_count"]) for item in zombies],
                [("observe_test_only_fps", 0, 6)],
            )
            self.assertCountEqual(
                [(item["crate"], item["name"], item["recommended"]) for item in visibility],
                [("gui", "measure_game_progress", "pub(crate)"), ("gui", "observe_game_frame", "pub(crate)")],
            )
            self.assertEqual([(item["crate"], item["file"], item["metric"]) for item in accessors], [
                ("gui", "tests/fps/runners/gui/browser.rs", "get_browser_state"),
            ])

    def test_javascript_production_and_test_references_remain_distinct(self):
        spec = importlib.util.spec_from_file_location(audit.__name__, audit.__file__)
        fixture_audit = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(fixture_audit)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            crate = root / "crates/example"
            (crate / "src").mkdir(parents=True)
            (crate / "tests").mkdir()
            (crate / "Cargo.toml").write_text("[package]\nname = 'example'\n", encoding="utf-8")
            (crate / "src/example.rs").write_text(
                "pub fn browser_entry() {}\npub fn test_entry() {}\npub fn unused_entry() {}\n",
                encoding="utf-8")
            (crate / "worker.js").write_text("browser_entry();\n", encoding="utf-8")
            (crate / "tests/worker.js").write_text("test_entry();\n", encoding="utf-8")
            with patch.multiple(fixture_audit, REPO_ROOT=root, CRATES_DIR=root / "crates"):
                dead, zombies = fixture_audit.scan_dead_and_zombie_code()
            self.assertEqual([item["name"] for item in dead], ["unused_entry"])
            self.assertEqual([item["name"] for item in zombies], ["test_entry"])
            self.assertEqual(zombies[0]["prod_callers_count"], 0)
            self.assertEqual(zombies[0]["test_callers_count"], 1)


if __name__ == "__main__":
    unittest.main()
