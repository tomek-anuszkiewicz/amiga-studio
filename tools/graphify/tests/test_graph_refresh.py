"""Test how Graphify rebuilds project and reference graphs in small test checkouts."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from tools.graphify import refresh


class GraphRefreshTests(unittest.TestCase):
    def setUp(self):
        self.environment = dict(os.environ, GRAPHIFY_MAX_WORKERS="1")
        self.environment.pop("GRAPHIFY_FORCE", None)

    def graphify_python(self):
        try:
            return refresh.installed_python()
        except (RuntimeError, OSError, subprocess.CalledProcessError):
            self.skipTest("Optional Graphify tool is not installed")

    def build(self, root, graph="project"):
        result = subprocess.run([str(self.graphify_python()), str(Path(refresh.__file__).resolve()),
                                 "--graph", graph, "--root", str(root)],
                                cwd=root.parent, env=self.environment,
                                capture_output=True, encoding="utf-8")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        selected = root / "ref_src" if graph == "reference" else root
        return self.read_json(selected / "graphify-out/graph.json")

    @staticmethod
    def read_json(path):
        return json.loads(path.read_text(encoding="utf-8"))

    def assert_sources(self, graph, expected_sources):
        groups = graph["hyperedges"] + graph["graph"].get("hyperedges", [])
        records = graph["nodes"] + graph["links"] + groups
        sources = {item["source_file"] for record in records
                   for item in (record, *record.get("also_seen", [])) if item.get("source_file")}
        self.assertEqual(sources, expected_sources)

    def node_id(self, graph, source, label):
        matches = [node["id"] for node in graph["nodes"]
                   if node.get("source_file") == source and node["label"] == label]
        self.assertEqual(len(matches), 1, (source, label, matches))
        return matches[0]

    def assert_link(self, graph, source, target, relation, origin):
        self.assertTrue(any(link["source"] == source and link["target"] == target
                            and link["relation"] == relation and link["source_file"] == origin
                            for link in graph["links"]), (source, target, relation, origin))

    def test_new_project_graph_contains_only_code_and_package_manifests(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            repository = Path(refresh.__file__).resolve().parents[2]
            shutil.copyfile(repository / ".graphifyignore", root / ".graphifyignore")
            sources = {
                ".gitignore": "/private.py\n/graphify-out/\n",
                "crates/producer/src/lib.rs": "pub fn source_clock() -> u32 { 4 }\n"
                "pub fn read_clock() -> u32 { source_clock() }\n",
                "crates/consumer/src/lib.rs": "pub fn consumer_clock() -> u32 { 8 }\n",
                "crates/producer/Cargo.toml": '[package]\nname = "producer"\nversion = "0.1.0"\n'
                '[dependencies]\nconsumer = { path = "../consumer" }\n',
                "crates/consumer/Cargo.toml": '[package]\nname = "consumer"\nversion = "0.1.0"\n',
                "docs/examples.js": "export function chapterExample() { return 7; }\n",
                "docs/apm.yml": "name: example-tool\nversion: 0.1.0\n",
                "README.md": "# Root document concept\n",
                "Obsidian/Amiga/Design/Clock.md": "# Design document concept\n",
                "crates/producer/src/clock.md": "# Adjacent document concept\n",
                "docs/guide.txt": "Plain text document concept\n",
                "docs/diagram.svg": '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1">'
                '<rect width="1" height="1" fill="red"/></svg>\n',
                "docs/config.yaml": "unrelated_config:\n  visible: true\n",
                "crates/producer/settings.toml": "[ordinary_settings]\nvisible = true\n",
                "docs/package-lock.json": "{}\n",
                "private.py": "def ignored_project_function(): pass\n",
                "crates/producer/build/generated.rs": "pub fn generated_function() {}\n",
                "ref_src/minimig/Paula.c": "void imported_function(void) {}\n",
            }
            for name, content in sources.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")
            self.assertEqual(subprocess.run(["git", "check-ignore", "ref_src/minimig/Paula.c"], cwd=root,
                                            capture_output=True).returncode, 1)
            expected_sources = {
                "crates/producer/src/lib.rs", "crates/consumer/src/lib.rs", "crates/producer/Cargo.toml",
                "crates/consumer/Cargo.toml", "docs/examples.js", "docs/apm.yml",
            }

            graph = self.build(root)
            self.assert_sources(graph, expected_sources)
            caller = self.node_id(graph, "crates/producer/src/lib.rs", "read_clock()")
            callee = self.node_id(graph, "crates/producer/src/lib.rs", "source_clock()")
            self.node_id(graph, "crates/consumer/src/lib.rs", "consumer_clock()")
            self.node_id(graph, "docs/examples.js", "chapterExample()")
            self.node_id(graph, "docs/apm.yml", "example-tool")
            self.assert_link(graph, caller, callee, "calls", "crates/producer/src/lib.rs")
            producer = self.node_id(graph, "crates/producer/Cargo.toml", "producer")
            consumer = self.node_id(graph, "crates/consumer/Cargo.toml", "consumer")
            self.assert_link(graph, producer, consumer, "depends_on", "crates/producer/Cargo.toml")
            self.assertEqual(set(self.read_json(root / "graphify-out/manifest.json")), expected_sources)
            # Even discarded files used to be read and counted by the pinned detector.
            counts = self.read_json(root / "graphify-out/cache/stat-index.json")
            self.assertEqual({path for path, entry in counts.items() if "word_count" in entry}, expected_sources)

    def test_project_refresh_applies_code_only_rules_with_language_overrides(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / ".graphifyignore").touch()
            (root / ".graphifyrc").write_text("language.php=.md\nlanguage.custom=json\nlanguage.md=python\n"
                                             "language.inc=python\nlanguage.example=python\n",
                                             encoding="utf-8")
            (root / "clock.py").write_text("def source_clock(): return 4\n", encoding="utf-8")
            (root / "timer.inc").write_text("def timer_clock(): return 5\n", encoding="utf-8")
            (root / "alarm.example").write_text("def alarm_clock(): return 6\n", encoding="utf-8")
            blade_source = "clock.blade.php"
            (root / blade_source).write_text("@include('partials.clock')\n", encoding="utf-8")
            config_source = "settings.custom"
            (root / config_source).write_text('{"ordinary_configuration": true}\n', encoding="utf-8")
            documents = {
                "README.md": "# Project guide\n\nRead the design before changing the clock.\n",
                "Obsidian/Amiga/Design/Clock.md": "# Clock design\n\nThe timer supplies the clock.\n",
            }
            for source, content in documents.items():
                path = root / source
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")
            out = root / "graphify-out"
            environment = dict(self.environment, GRAPHIFY_OUT="graphify-out", PYTHONHASHSEED="0")
            interpreter = str(self.graphify_python())
            saved = subprocess.run([interpreter, "-m", "graphify", "save-result", "--question", "Clock note",
                                    "--answer", "def saved_answer(): return 7"],
                                   cwd=root, env=environment, capture_output=True, encoding="utf-8")
            self.assertEqual(saved.returncode, 0, saved.stdout + saved.stderr)
            memory, = (out / "memory").glob("*.md")
            memory_source = memory.relative_to(root).as_posix()
            original_memory = memory.read_bytes()
            manifest = out / "manifest.json"
            expected_sources = {"clock.py", "timer.inc", "alarm.example", blade_source}

            for attempt in ("fresh", "existing", "repeat"):
                with self.subTest(attempt=attempt):
                    if attempt == "existing":
                        # The unmodified pinned watcher supplies saved rows for the excluded sources.
                        previous = subprocess.run([interpreter, "-c", "from pathlib import Path; "
                                                   "from graphify.watch import _rebuild_code; "
                                                   "raise SystemExit(not _rebuild_code(Path.cwd(), force=True))"],
                                                  cwd=root, env=environment, capture_output=True, encoding="utf-8")
                        self.assertEqual(previous.returncode, 0, previous.stdout + previous.stderr)
                        self.assertEqual(set(self.read_json(manifest)),
                                         expected_sources | {config_source, memory_source} | documents.keys())

                    graph = self.build(root)
                    self.assertEqual(set(self.read_json(manifest)), expected_sources)
                    self.assert_sources(graph, expected_sources)
                    self.node_id(graph, "timer.inc", "timer_clock()")
                    self.node_id(graph, "alarm.example", "alarm_clock()")
                    blade = self.node_id(graph, blade_source, blade_source)
                    partial = self.node_id(graph, blade_source, "partials.clock")
                    self.assert_link(graph, blade, partial, "includes", blade_source)
                    self.assertEqual(memory.read_bytes(), original_memory)

    def test_ordinary_project_refresh_evicts_legacy_documents_and_their_relationships(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / ".graphifyignore").touch()
            (root / "clock.py").write_text("def source_clock(): return 4\n"
                                           "def read_clock(): return source_clock()\n", encoding="utf-8")
            document = root / "Obsidian/Amiga/Design/Clock.md"
            document.parent.mkdir(parents=True)
            document.write_text("# Previous design topic\n", encoding="utf-8")
            source = document.relative_to(root).as_posix()
            before_document = document.read_bytes()
            out = root / "graphify-out"
            # Use the pinned watcher with its former default settings to produce
            # the saved structural graph, manifest and successful build stamp.
            result = subprocess.run([str(self.graphify_python()), "-c", "from pathlib import Path; "
                                     "from graphify.watch import _rebuild_code; "
                                     "raise SystemExit(not _rebuild_code(Path.cwd()))"], cwd=root,
                                    env=dict(self.environment, GRAPHIFY_OUT="graphify-out", PYTHONHASHSEED="0"),
                                    capture_output=True, encoding="utf-8")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            graph_path = out / "graph.json"
            previous = self.read_json(graph_path)
            caller = self.node_id(previous, "clock.py", "read_clock()")
            callee = self.node_id(previous, "clock.py", "source_clock()")
            document_nodes = {node["id"] for node in previous["nodes"] if node.get("source_file") == source}
            self.assertTrue(document_nodes)
            self.assertIn(source, self.read_json(out / "manifest.json"))

            concept = "documented_clock_concept"
            previous["nodes"].append({"id": concept, "label": "Documented clock concept", "file_type": "concept",
                                      "source_file": source, "source_location": "L1", "_origin": "semantic"})
            previous["links"].extend({"source": start, "target": end, "relation": "explains",
                                      "source_file": source, "confidence": "INFERRED", "_origin": "semantic"}
                                     for start, end in ((concept, caller), (caller, callee)))
            call = next(link for link in previous["links"] if link["relation"] == "calls")
            call["also_seen"] = [{"source_file": source, "source_location": "L1", "confidence": "INFERRED"}]
            group = {"id": "documented_clock_group", "label": "Clock design", "nodes": [caller, callee],
                     "relation": "implements", "confidence": "INFERRED", "source_file": source}
            previous["hyperedges"].append(group)
            previous["graph"]["hyperedges"] = previous["hyperedges"]
            graph_path.write_text(json.dumps(previous), encoding="utf-8")
            removed_nodes = document_nodes | {concept}

            for attempt in (1, 2):
                with self.subTest(attempt=attempt):
                    graph = self.build(root)
                    self.assert_sources(graph, {"clock.py"})
                    self.assertTrue(removed_nodes.isdisjoint(node["id"] for node in graph["nodes"]))
                    for link in graph["links"]:
                        self.assertTrue(removed_nodes.isdisjoint((link["source"], link["target"])))
                        self.assertNotEqual(link["relation"], "explains")
                    for group in graph["hyperedges"] + graph["graph"].get("hyperedges", []):
                        self.assertTrue(removed_nodes.isdisjoint(group["nodes"]))
                        self.assertNotEqual(group["id"], "documented_clock_group")
                    self.assert_link(graph, caller, callee, "calls", "clock.py")
                    self.assertEqual(set(self.read_json(out / "manifest.json")), {"clock.py"})
                    self.assertEqual(document.read_bytes(), before_document)

    def test_two_roots_keep_ignore_settings_provenance_and_outputs_separate(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "checkout"
            root.mkdir()
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            repository = Path(refresh.__file__).resolve().parents[2]
            shutil.copyfile(repository / ".graphifyignore", root / ".graphifyignore")
            (root / ".gitignore").write_text("/ref_src/*\n!/ref_src/.graphifyignore\n/private.py\n/graphify-out/\n")
            (root / "main.py").write_text("def project_function(): pass\n")
            (root / "private.py").write_text("def private_function(): pass\n")
            (root / "docs").mkdir()
            (root / "docs/design.md").write_text("# Project design\nA documented concept.\n")
            reference = root / "ref_src"
            (reference / "minimig/build").mkdir(parents=True)
            (reference / ".graphifyignore").write_text("vAmigaTS/\n")
            (reference / "minimig/Paula.c").write_text("void reference_function(void) {}\n")
            (reference / "minimig/config.yaml").write_text("reference_mode:\n  enabled: true\n")
            (reference / "minimig/design.md").write_text("# Excluded reference documentation\n")
            (reference / "minimig/build/generated.c").write_text("void generated_function(void) {}\n")
            (reference / "minimig/example.bin").write_bytes(b"not reference source")
            (reference / "vAmigaTS").mkdir()
            (reference / "vAmigaTS/excluded.c").write_text("void excluded_function(void) {}\n")
            subprocess.run(["git", "add", ".gitignore", ".graphifyignore", "ref_src/.graphifyignore"], cwd=root, check=True)
            self.assertEqual(subprocess.run(["git", "check-ignore", "ref_src/minimig/Paula.c"], cwd=root,
                                            capture_output=True).returncode, 0)
            self.assertEqual(subprocess.run(["git", "check-ignore", "ref_src/.graphifyignore"], cwd=root,
                                            capture_output=True).returncode, 1)
            out = root / "graphify-out"
            out.mkdir()
            (out / ".graphify_build.json").write_text('{"gitignore": false}')
            (out / ".graphify_root").write_text(str(root.parent / "foreign-checkout"))
            (out / "generated.py").write_text("def generated_graph_function(): pass\n")
            self.environment["GRAPHIFY_OUT"] = str(root.parent / "wrong-output")
            self.assert_sources(self.build(root), {"main.py"})
            self.assertTrue(self.read_json(out / ".graphify_build.json")["gitignore"])
            before = {p: p.read_bytes() for p in out.rglob("*") if p.is_file()}
            ref = self.build(root, "reference")
            self.assertEqual(before, {p: p.read_bytes() for p in out.rglob("*") if p.is_file()})
            self.assert_sources(ref, {"minimig/Paula.c", "minimig/config.yaml"})
            self.assertTrue(all(n.get("_origin") == "ast" for n in ref["nodes"]))
            ref_out = reference / "graphify-out"
            self.assertFalse(self.read_json(ref_out / ".graphify_build.json")["gitignore"])
            ref_before = {p: p.read_bytes() for p in ref_out.rglob("*") if p.is_file()}
            (root / "main.py").write_text("def updated_project_function(): pass\n")
            self.node_id(self.build(root), "main.py", "updated_project_function()")
            self.assertEqual(ref_before, {p: p.read_bytes() for p in ref_out.rglob("*") if p.is_file()})
            self.assertEqual(set(self.read_json(out / "manifest.json")), {"main.py"})
            self.assertEqual(set(self.read_json(ref_out / "manifest.json")), {"minimig/Paula.c", "minimig/config.yaml"})
            self.assertFalse((root.parent / "wrong-output").exists())

    def test_missing_reference_code_fails_without_graph_creation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaisesRegex(RuntimeError, "sources are missing"):
                refresh.build(None, root, "reference")
            self.assertEqual(list(root.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
