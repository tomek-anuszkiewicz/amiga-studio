"""Check that Book Review loads only the current role and element format."""

from pathlib import Path
import sys
import tempfile
import unittest

from book_role_fixture import ElementRoleFixture

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from review.model import load_input, write_json


class ElementRoleTest(ElementRoleFixture):
    def test_current_format_is_required_without_repair(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            old = self.element('text')
            old.pop('role')
            write_json(root / 'working/book.json', self.book(old))
            with self.assertRaises(KeyError):
                load_input(root / 'working')
            write_json(root / 'working/book.json', self.book(self.element('old', 'note', 'note')))
            with self.assertRaisesRegex(ValueError, 'Unsupported element type'):
                load_input(root / 'working')


if __name__ == '__main__':
    unittest.main()
