"""Check ownership of a Working book across the native CLI and library."""

from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

PROGRAM = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(PROGRAM))
from review.library import BookLibrary
from review.model import write_json
from review.ownership import BookInUseError, BookWriter


class OwnershipTests(unittest.TestCase):
    def test_host_writer_refuses_an_owned_book_before_writing_and_releases_on_failure(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            working = root / "working/book.json"
            write_json(working, {"toc": {}, "chapters": []})
            baseline = working.read_bytes()
            with BookWriter(root):
                command = subprocess.run([sys.executable, str(PROGRAM / "book_review.py"),
                                          "render", "--book", str(root)], capture_output=True, text=True)
                self.assertNotEqual(command.returncode, 0)
                self.assertIn("Book already has a writer", command.stderr)
                self.assertEqual(working.read_bytes(), baseline)
                self.assertTrue((root / ".book-review-writer").is_dir())
            failed = subprocess.run([sys.executable, str(PROGRAM / "book_review.py"),
                                     "export", "--book", str(root)], capture_output=True, text=True)
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("Render the newest authored data", failed.stderr)
            self.assertFalse((root / ".book-review-writer").exists())
            self.assertEqual(working.read_bytes(), baseline)

    def test_library_refuses_a_host_owned_variant_and_releases_after_initialization_error(self):
        with tempfile.TemporaryDirectory() as temporary:
            library_root = Path(temporary)
            root = library_root / "manual/variant"
            write_json(root / "working/book.json", {"toc": {}, "chapters": []})
            library = BookLibrary(library_root)
            with BookWriter(root), self.assertRaisesRegex(BookInUseError, "Book already has a writer"):
                library.state("manual/variant")
            self.assertEqual(library.sessions, {})
            with patch("review.library.ReviewState", side_effect=ValueError("failed to initialize")):
                with self.assertRaisesRegex(ValueError, "failed to initialize"):
                    library.state("manual/variant")
            with BookWriter(root):
                self.assertEqual(library.sessions, {})

    def test_closing_a_library_releases_only_after_render_worker_exits(self):
        with tempfile.TemporaryDirectory() as temporary:
            library_root = Path(temporary)
            root = library_root / "manual/variant"
            write_json(root / "working/book.json", {"toc": {}, "chapters": []})
            stopped = []

            def render_loop(state):
                state.stopping.wait()
                with self.assertRaises(BookInUseError):
                    with BookWriter(root):
                        pass
                stopped.append(True)

            library = BookLibrary(library_root)
            with patch("review.service.ReviewState.render_loop", render_loop):
                library.state("manual/variant")
                library.close()
            self.assertEqual(stopped, [True])
            with BookWriter(root):
                self.assertEqual(library.sessions, {})
