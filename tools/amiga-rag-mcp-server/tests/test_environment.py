"""Check that the RAG environment file only sets missing values."""

import os
import sys
import tempfile
import unittest
from pathlib import Path

REPOSITORY_ROOT = Path(__file__).resolve().parents[3]
SERVER_ROOT = REPOSITORY_ROOT / "tools" / "amiga-rag-mcp-server"
sys.path.insert(0, str(SERVER_ROOT))
from environment import load_environment_file


class EnvironmentTests(unittest.TestCase):
    def test_environment_file_sets_missing_index_state_without_overriding_process(self):
        variable_name = "RAG_INDEX_JSON"
        original = os.environ.pop(variable_name, None)
        try:
            with tempfile.TemporaryDirectory() as temporary_directory:
                environment_file = Path(temporary_directory) / ".env"
                environment_file.write_text(f"{variable_name}=index.json\n", encoding="utf-8")

                load_environment_file(environment_file)
                self.assertEqual(os.environ[variable_name], "index.json")

                os.environ[variable_name] = "process-index.json"
                load_environment_file(environment_file)
                self.assertEqual(os.environ[variable_name], "process-index.json")
        finally:
            if original is None:
                os.environ.pop(variable_name, None)
            else:
                os.environ[variable_name] = original


if __name__ == "__main__":
    unittest.main()
