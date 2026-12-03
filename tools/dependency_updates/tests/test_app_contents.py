import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from dependency_updates.app_contents import BUILDS, CONTAINER_PROBE, check_application_contents
from dependency_updates.common import Area, ProbeError


CONTAINER = "ab" * 6
BOOK_PATH = "tools/bootstrap/book-to-markdown"
CONVERSION_PATH = "tools/bootstrap/conversion"
PDF_PATH = "tools/bootstrap/pdf-to-markdown"
RAG_PATH = "rag-qdrant"


def digest(content):
    return hashlib.sha256(content).hexdigest()


class FixtureProbe:
    def __init__(self, response):
        self.response = response
        self.calls = []

    def run(self, command, *, input_text):
        self.calls.append((command, json.loads(input_text)))
        if isinstance(self.response, Exception):
            raise self.response
        return json.dumps(self.response)


class ApplicationContentsTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.tracked = set()

    def write(self, name, content, *, tracked=True):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)
        if tracked:
            self.tracked.add(name)
        return content

    def build(self, service, install):
        layout = BUILDS[service]
        self.write(layout.dockerfile, ("\n".join((*layout.copy_lines, install)) + "\n").encode())
        self.write(layout.ignore, ("\n".join(line.strip() for line in layout.ignore_lines.splitlines()) + "\n").encode())

    def use_rag(self, declarations=b"fastembed>=0.8\nstarlette>=0.30\n"):
        self.build("rag", "RUN pip install --no-cache-dir -r requirements.txt")
        installed_source = self.write(f"{RAG_PATH}/rag_qdrant/service.py", b"from .config import Config\n")
        self.write(f"{RAG_PATH}/requirements.txt", declarations)
        return {
            "files": {
                "/opt/rag/rag_qdrant/service.py": digest(installed_source),
                "/opt/rag/requirements.txt": digest(declarations),
            },
            "python": [["fastembed", "0.9.4"], ["starlette", "0.30.0"]],
        }

    def use_book_review(self):
        self.build("book-review", "RUN python -m pip install --no-cache-dir pip==26.1 \\\n"
                   f"    && python -m pip install --no-cache-dir -r {BOOK_PATH}/requirements.txt \\\n"
                   f"        -r {PDF_PATH}/requirements.txt")
        files = {
            f"{BOOK_PATH}/book_review.py": b"from review import library\r\n",
            f"{BOOK_PATH}/container-entrypoint.py": b"# entrypoint\r\n",
            f"{BOOK_PATH}/review/viewer.html": b"<body>Original</body>\r\n",
            f"{BOOK_PATH}/prompts/edit.md": b"Edit the text.\r\n",
            f"{CONVERSION_PATH}/reader.py": b"# conversion\r\n",
            f"{PDF_PATH}/common/pdf_cache.py": b"# PDF file\r\n",
            f"{BOOK_PATH}/requirements.txt": b"Playwright==1.65.1\r\n",
            f"{PDF_PATH}/requirements.txt": b"-r ../conversion/requirements.txt\r\n",
            f"{CONVERSION_PATH}/requirements.txt": b"Pillow==13.0.0\r\n",
        }
        for path, content in files.items():
            self.write(path, content)
        self.write(f"{BOOK_PATH}/package.json", b'{"dependencies":{"katex":"0.19.1"}}')
        self.write(f"{BOOK_PATH}/package-lock.json", b'{"packages":{"":{"dependencies":{"katex":"0.19.1"}},'
                   b'"node_modules/katex":{"version":"0.19.1"}}}')
        return {
            "files": {f"/app/{path}": digest(content) for path, content in files.items()},
            "python": [["pip", "26.1"], ["playwright", "1.65.1"], ["pillow", "13.0.0"]],
            "katex": ["0.19.1"],
        }

    def check(self, service, response):
        probe = FixtureProbe(response)
        area = Area("Docker")
        check_application_contents(area, probe, CONTAINER, service, self.root, self.tracked)
        self.assertEqual(len(probe.calls), 1)
        (command, query), = probe.calls
        self.assertEqual(command[:-1], ["docker", "exec", "-i", CONTAINER, "python", "-I", "-S", "-B", "-c"])
        self.assertEqual(command[-1], CONTAINER_PROBE)
        return area, query

    def test_book_review_matches_recursive_requirements_and_locked_katex(self):
        area, query = self.check("book-review", self.use_book_review())
        self.assertEqual(area.findings, [])
        self.assertEqual(query["python"], ["pillow", "pip", "playwright"])
        self.assertEqual(query["katex"], f"/app/{BOOK_PATH}/node_modules/katex/package.json")
        self.assertEqual(area.counts["current"], 5)
        self.assertIn("Book Review has 9 copied files matching the checkout.", area.notes)

    def test_book_review_reports_changed_bytes_missing_and_extra(self):
        response = self.use_book_review()
        response["files"][f"/app/{BOOK_PATH}/review/viewer.html"] = digest(b"<body>Original</body>\n")
        del response["files"][f"/app/{BOOK_PATH}/prompts/edit.md"]
        response["files"][f"/app/{BOOK_PATH}/review/removed.css"] = None
        self.write(f"{BOOK_PATH}/prompts/.env", b"secret never in inventory")
        self.write(f"{BOOK_PATH}/review/auth.json", b"secret never in inventory")
        self.write(f"{BOOK_PATH}/config.yaml", b"mounted configuration")
        self.write(f"{BOOK_PATH}/review/__pycache__/cached.pyc", b"bytecode")
        area, query = self.check("book-review", response)
        for excluded in ("/.env", "auth.json", "config.yaml", "cached.pyc"):
            self.assertFalse(any(excluded in path for path in query["files"]["expected"]))
        self.assertEqual(area.counts, {"current": 4, "drift": 3})
        self.assertEqual({finding.detail for finding in area.findings}, {
            f"different bytes: {BOOK_PATH}/review/viewer.html",
            f"missing in the container: {BOOK_PATH}/prompts/edit.md",
            f"only in the container: {BOOK_PATH}/review/removed.css",
        })

    def test_untracked_docker_inputs_mark_old_contents_stale_and_matching_contents_current(self):
        cases = (
            ("book-review", self.use_book_review, f"{BOOK_PATH}/review/assets/viewer.css",
             f"/app/{BOOK_PATH}/review/assets/viewer.css", b"body { margin: 0; }\n", 5),
            ("rag", self.use_rag, f"{RAG_PATH}/rag_qdrant/plugins/provider.py",
             "/opt/rag/rag_qdrant/plugins/provider.py", b"# new provider\n", 3),
        )
        for service, fixture, checkout, destination, content, current_count in cases:
            with self.subTest(service=service):
                deployed = fixture()
                self.write(checkout, content, tracked=False)
                self.assertNotIn(checkout, self.tracked)

                stale, query = self.check(service, deployed)
                self.assertIn(destination, query["files"]["expected"])
                self.assertEqual([(finding.status, finding.detail) for finding in stale.findings],
                                 [("drift", f"missing in the container: {checkout}")])

                deployed["files"][destination] = digest(b"wrong contents")
                changed, _ = self.check(service, deployed)
                self.assertEqual([(finding.status, finding.detail) for finding in changed.findings],
                                 [("drift", f"different bytes: {checkout}")])

                deployed["files"][destination] = digest(content)
                rebuilt, _ = self.check(service, deployed)
                self.assertEqual(rebuilt.findings, [])
                self.assertEqual(rebuilt.counts, {"current": current_count})

    def test_complete_directory_copies_report_data_and_bytecode_drift(self):
        cases = (
            ("book-review", self.use_book_review, "/app/", {
                f"{BOOK_PATH}/review/assets/compiled.pyc": b"review bytecode",
                f"{BOOK_PATH}/prompts/compiled.pyo": b"prompt bytecode",
                f"{PDF_PATH}/common/data/nested/schema.json": b"PDF schema",
            }, 5),
            ("rag", self.use_rag, "/opt/rag/", {
                f"{RAG_PATH}/rag_qdrant/plugins/data/provider.json": b"RAG provider data",
                f"{RAG_PATH}/rag_qdrant/__pycache__/service.pyc": b"RAG bytecode",
            }, 3),
        )
        for service, fixture, container_root, copied, current_count in cases:
            with self.subTest(service=service):
                deployed = fixture()
                for path, content in copied.items():
                    self.write(path, content, tracked=False)
                destinations = {f"{container_root}{path.removeprefix(RAG_PATH + '/')}": content
                                for path, content in copied.items()}

                stale, query = self.check(service, deployed)
                self.assertTrue(destinations.keys() <= set(query["files"]["expected"]))
                self.assertEqual({(finding.status, finding.detail) for finding in stale.findings},
                                 {("drift", f"missing in the container: {path}") for path in copied})

                deployed["files"].update({path: digest(content) for path, content in destinations.items()})
                current, _ = self.check(service, deployed)
                self.assertEqual(current.findings, [])
                self.assertEqual(current.counts, {"current": current_count})

                for path in copied:
                    (self.root / path).unlink()
                deployed["files"].update(dict.fromkeys(destinations))
                stale, _ = self.check(service, deployed)
                self.assertEqual({(finding.status, finding.detail) for finding in stale.findings},
                                 {("drift", f"only in the container: {path}") for path in copied})

    def test_book_layout_honors_ignored_paths_and_conversion_pattern(self):
        deployed = self.use_book_review()
        for path in (
            f"{BOOK_PATH}/prompts/.env.development",
            f"{BOOK_PATH}/prompts/nested/auth.json/ignored.md",
            f"{PDF_PATH}/common/nested/__pycache__/ignored.pyc",
            f"{PDF_PATH}/common/nested/.env-private/ignored.json",
            f"{CONVERSION_PATH}/nested/ignored.py",
            f"{CONVERSION_PATH}/data.json",
        ):
            self.write(path, b"ignored fixture", tracked=False)

        area, query = self.check("book-review", deployed)
        self.assertEqual(query["files"]["expected"], sorted(deployed["files"]))
        self.assertEqual(area.findings, [])
        self.assertEqual(area.counts, {"current": 5})

    def test_rag_accepts_satisfying_versions_and_reports_wrong_or_missing_ones(self):
        response = self.use_rag()
        area, query = self.check("rag", response)
        self.assertEqual(area.findings, [])
        self.assertEqual(query["python"], ["fastembed", "starlette"])
        self.assertIsNone(query["katex"])

        response["python"] = [["fastembed", "0.7.0"]]
        area, _ = self.check("rag", response)
        self.assertEqual([(finding.status, finding.item, finding.observed, finding.declared)
                          for finding in area.findings], [
            ("drift", "RAG Qdrant Python package fastembed", "0.7.0", ">=0.8"),
            ("missing", "RAG Qdrant Python package starlette", None, ">=0.30"),
        ])
        self.assertIn("RAG Qdrant has 2 copied files matching the checkout.", area.notes)

    def test_changed_install_and_unsupported_requirement_do_not_hide_matching_files(self):
        response = self.use_rag(b"fastembed>=0.8; sys_platform == 'linux'\n")
        area, query = self.check("rag", response)
        self.assertIsNone(query["python"])
        self.assertEqual(area.counts, {"current": 1, "inconclusive": 1})
        self.assertIn("uses a marker", area.findings[0].detail)

        response = self.use_rag()
        self.build("rag", "RUN pip install --no-cache-dir -r other.txt")
        area, query = self.check("rag", response)
        self.assertIsNone(query["python"])
        self.assertEqual(area.counts, {"current": 1, "inconclusive": 1})
        self.assertIn("changed the supported Python install command", area.findings[0].detail)

    def test_changed_copy_layout_and_failed_file_inventory_keep_package_results(self):
        response = self.use_rag()
        self.build("rag", "RUN pip install --no-cache-dir -r requirements.txt\n"
                   "COPY rag-qdrant/other.py /opt/rag/other.py")
        area, query = self.check("rag", response)
        self.assertIsNone(query["files"])
        self.assertEqual(area.counts, {"current": 2, "inconclusive": 1})

        response = self.use_rag()
        self.write(f"{RAG_PATH}/Dockerfile.dockerignore", b"**\n", tracked=False)
        area, query = self.check("rag", response)
        self.assertIsNone(query["files"])
        self.assertEqual(area.counts, {"current": 2, "inconclusive": 1})
        self.assertIn("ignore file overrides the supported copy layout", area.findings[0].detail)
        (self.root / f"{RAG_PATH}/Dockerfile.dockerignore").unlink()

        response = self.use_rag()
        response["files"] = None
        area, _ = self.check("rag", response)
        self.assertEqual(area.counts, {"current": 2, "inconclusive": 1})
        self.assertEqual(area.findings[0].detail, "the container could not inventory the copied files")

    def test_katex_installed_version_and_manifest_lock_drift(self):
        response = self.use_book_review()
        self.write(f"{BOOK_PATH}/package.json", b'{"dependencies":{"katex":"0.19.2"}}')
        response["katex"] = ["0.19.0"]
        area, _ = self.check("book-review", response)
        self.assertEqual([(finding.status, finding.observed, finding.declared) for finding in area.findings], [
            ("drift", "0.19.1", "0.19.2"),
            ("drift", "0.19.0", "0.19.1"),
        ])

    def test_exec_failures_and_invalid_inventory_are_inconclusive(self):
        self.use_rag()
        for response in (ProbeError("command timed out after 8 seconds"), None):
            with self.subTest(response=response):
                area, _ = self.check("rag", response)
                self.assertEqual(area.counts, {"inconclusive": 1})
                self.assertEqual(area.findings[0].item, "RAG Qdrant container contents")
                self.assertFalse(area.notes)

        probe = FixtureProbe({})
        with self.assertRaises(ProbeError):
            check_application_contents(Area("Docker"), probe, "--privileged", "rag", self.root, self.tracked)
        self.assertFalse(probe.calls)

    def test_isolated_inventory_probes_read_known_files_and_ignore_runtime_inputs(self):
        _, book_query = self.check("book-review", self.use_book_review())
        _, rag_query = self.check("rag", self.use_rag())
        expected = self.root / "review/known.html"
        desired = self.write("review/known.html", b"<body>Known text</body>\r\n")
        self.write("review/gone.html", b"old container file")
        self.write("review/auth.json", b"credential outside the inventory")
        self.write("review/.env.development", b"environment outside the inventory")
        self.write("review/__pycache__/review.pyc", b"bytecode outside the inventory")
        compiled = self.write("review/assets/review.pyc", b"copied bytecode")
        review_root = expected.parent.as_posix()
        files = {f"{review_root}/known.html": digest(desired), f"{review_root}/gone.html": None,
                 f"{review_root}/assets/review.pyc": digest(compiled)}
        for service, layout, extra_files in (
            ("book-review", book_query, {}),
            ("rag", rag_query, {f"{review_root}/auth.json": None, f"{review_root}/.env.development": None,
                                f"{review_root}/__pycache__/review.pyc": None}),
        ):
            with self.subTest(service=service):
                _, include, recursive = layout["files"]["trees"][0]
                query = {"excluded_names": layout["excluded_names"], "python": None, "katex": None,
                         "files": {"literals": [], "expected": [expected.as_posix(), f"{review_root}/assets/review.pyc"],
                                   "trees": [[review_root, include, recursive]]}}
                completed = subprocess.run(
                    [sys.executable, "-I", "-S", "-B", "-c", CONTAINER_PROBE],
                    input=json.dumps(query), capture_output=True, encoding="utf-8", check=True, timeout=8,
                )
                self.assertEqual(json.loads(completed.stdout), {"files": files | extra_files})
                self.assertEqual(completed.stderr, "")
