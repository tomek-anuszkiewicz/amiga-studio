"""Check construction and decoding of commands for the RAG CLI."""

import json
import os
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

REPOSITORY_ROOT = Path(__file__).resolve().parents[3]
SERVER_ROOT = REPOSITORY_ROOT / "tools" / "amiga-rag-mcp-server"
sys.path.insert(0, str(SERVER_ROOT))
from rag_qdrant_command import (
    RAG_QDRANT_COMMAND,
    build_search_command,
    run_rag_qdrant_json,
)


class RagQdrantCommandTests(unittest.TestCase):
    def test_path_command_uses_a_windows_batch_wrapper(self):
        expected_command = "rag_qdrant.bat" if os.name == "nt" else "rag_qdrant"

        self.assertEqual(RAG_QDRANT_COMMAND, expected_command)

    def test_path_command_runner_decodes_json_response(self):
        calls = []

        def runner(command, **kwargs):
            calls.append((command, kwargs))
            return SimpleNamespace(returncode=0, stdout='[{"source": "amiga"}]', stderr="")

        result = run_rag_qdrant_json(
            ["search", "Copper timing", "--json"],
            runner=runner,
        )

        self.assertEqual(result, [{"source": "amiga"}])
        self.assertEqual(
            calls[0][0],
            [RAG_QDRANT_COMMAND, "search", "Copper timing", "--json"],
        )
        self.assertTrue(calls[0][1]["capture_output"])
        self.assertEqual(calls[0][1]["encoding"], "utf-8")

    def test_path_command_decodes_utf8_cli_output(self):
        expected = [{"content": "Copper \u2014 DMA \u201cwait\u201d"}]
        payload = json.dumps(expected, ensure_ascii=False).encode("utf-8")
        with patch("rag_qdrant_command.RAG_QDRANT_COMMAND", sys.executable):
            result = run_rag_qdrant_json([
                "-c", f"import sys; sys.stdout.buffer.write({payload!r})",
            ])

        self.assertEqual(result, expected)

    def test_multisource_search_uses_the_cli_comma_separated_filter(self):
        self.assertEqual(
            build_search_command("Copper timing", ["amiga", "devnotes", "amiga"], 2),
            [
                "search",
                "Copper timing",
                "--source",
                "amiga,devnotes",
                "--limit",
                "2",
                "--json",
            ],
        )

    def test_unfiltered_search_omits_source_option(self):
        self.assertEqual(
            build_search_command("Copper timing", None, 5),
            ["search", "Copper timing", "--limit", "5", "--json"],
        )


if __name__ == "__main__":
    unittest.main()
