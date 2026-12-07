"""Check atomic publication of Markdown and assets to a book directory."""

from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap/html-to-markdown"))
from support.publication import book_directory, check_destination, publish_output
from publication_fixtures import PublicationFixture


class PublicationTests(PublicationFixture):
    def test_infers_book_from_staged_pdf_workspace_and_html_crawl(self):
        self.assertEqual(book_directory(self.output.parent), self.book)
        self.assertEqual(book_directory(self.root / "Book-tmp/live"), self.book)
        with self.assertRaises(ValueError):
            book_directory(self.root / "ordinary-workspace")

    def test_nonempty_destination_is_rejected_without_changing_files(self):
        self.book.mkdir()
        sentinel = self.book / ".keep"
        sentinel.write_bytes(b"original")
        with self.assertRaises(FileExistsError):
            check_destination(self.book)
        with self.assertRaises(FileExistsError):
            publish_output(self.output, self.book)
        self.assertEqual(sentinel.read_bytes(), b"original")
        self.assertEqual(list(self.book.iterdir()), [sentinel])

    def test_copies_markdown_and_assets_to_missing_or_empty_book(self):
        for exists in (False, True):
            destination = self.root / f"Published-{exists}"
            if exists:
                destination.mkdir()
            publish_output(self.output, destination)
            self.assertEqual((destination / "Chapter.md").read_bytes(), (self.output / "Chapter.md").read_bytes())
            self.assertTrue((destination / "assets/figure.svg").is_file())
            self.assertFalse((destination / ".metrics.json").exists())
        self.assertTrue((self.output / "Chapter.md").is_file())

    def test_destination_filled_during_preparation_is_preserved(self):
        import shutil
        original_copy = shutil.copy2

        def concurrent_write(source, destination):
            self.book.mkdir(exist_ok=True)
            (self.book / "original.md").write_text("original", encoding="utf-8")
            return original_copy(source, destination)

        with patch("support.publication.shutil.copy2", side_effect=concurrent_write):
            with self.assertRaises(FileExistsError):
                publish_output(self.output, self.book)
        self.assertEqual((self.book / "original.md").read_text(encoding="utf-8"), "original")
        self.assertFalse((self.book / "Chapter.md").exists())

    def test_copy_failure_leaves_empty_destination_and_source_intact(self):
        self.book.mkdir()
        with patch("support.publication.shutil.copy2", side_effect=OSError("copy failed")):
            with self.assertRaises(OSError):
                publish_output(self.output, self.book)
        self.assertEqual(list(self.book.iterdir()), [])
        self.assertTrue((self.output / "Chapter.md").is_file())


if __name__ == "__main__":
    unittest.main()
