"""Checks for nested Design notes and relative vault links."""

from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import audit_vault as vault


class VaultContracts(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
        return path

    def test_vault_audit_covers_nested_notes_and_resolves_links_from_their_parent(self):
        directory = "Obsidian/Amiga/Design/"
        properties = '---\nsubsystem: "gui"\ntags: [design, gui]\n---\n'
        target = self.write(directory + "Target Note.md", properties + "[GUI](Application/GUI.md)\n")
        self.write(directory + "Application/GUI.md", properties + "[target](../Target%20Note.md#heading)\n")
        with patch.object(vault, "REPO_ROOT", self.root):
            links = vault.check_vault_links()
            self.assertEqual(links["total_docs"], 2)
            self.assertEqual(links["total_links"], 2)
            self.assertEqual(links["broken_links"], [])
            self.assertEqual(vault.check_frontmatter_compliance()["total_docs"], 2)
            self.assertEqual(vault.check_frontmatter_compliance()["issues"], [])
            target.unlink()
            broken = vault.check_vault_links()["broken_links"]
            self.assertEqual(len(broken), 1)
            self.assertEqual(broken[0]["file"], "Application/GUI.md")
            self.write(directory + "Application/GUI.md", "# Missing properties\n")
            issues = vault.check_frontmatter_compliance()["issues"]
            self.assertEqual(len(issues), 1)
            self.assertEqual(issues[0]["file"], "Application/GUI.md")
