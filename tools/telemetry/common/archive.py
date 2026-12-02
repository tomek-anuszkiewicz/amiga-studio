"""Locate Collector files in the selected execution archive."""

import re


SIGNAL_FILES = {"/v1/logs": "logs.jsonl", "/v1/traces": "traces.jsonl"}
CHUNK = re.compile(r"(logs|traces)-([0-9a-f]{32})-([0-9a-f]{64})\.jsonl")
MAX_RECORD = 32 * 1024 * 1024


def archive_path(project, registration_path, name):
    path = registration_path.parent / "otel" / name
    project.require_ignored(path)
    return path


def chunk_paths(directory):
    if directory.exists():
        for path in sorted(directory.iterdir()):
            match = CHUNK.fullmatch(path.name)
            if match:
                yield path, f"/v1/{match[1]}"
