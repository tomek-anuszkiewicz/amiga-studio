"""Build authored book elements for role tests."""

import unittest


class ElementRoleFixture(unittest.TestCase):
    def book(self, *items):
        return {'toc': {'depth': 2}, 'chapters': [{'id': 'chapter', 'title': 'Example',
                'markdown_file': 'example.md', 'elements': list(items)}]}

    def element(self, identifier, kind='prose', role=None):
        return {'id': identifier, 'type': kind, 'role': role, 'md_text': 'Original text',
                'pdf_regions': [{'page': 1, 'bbox': [0, 0, 10, 10]}]}
