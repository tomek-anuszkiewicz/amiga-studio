"""Check catalog and variant lookup in the Book Review library."""

from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from review.library import BookLibrary
from review.model import write_json


class BookLibraryTests(unittest.TestCase):
    def test_catalog_distinguishes_variants_and_rejects_unknown_books(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for variant in ("aaa", "bbb"):
                write_json(root / "manual" / variant / "working/book.json", {"toc": {}, "chapters": []})
            library = BookLibrary(root)
            self.assertEqual([book["name"] for book in library.catalog()], ["manual (aaa)", "manual (bbb)"])
            for book_id in ("../outside", "manual/missing"):
                with self.assertRaises(FileNotFoundError):
                    library.state(book_id)
            self.assertEqual(library.sessions, {})
