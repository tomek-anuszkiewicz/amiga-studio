"""Retain the ordinary commit results consumed by a later performance phase."""

import hashlib
import json
import math
import os
from pathlib import Path
from uuid import uuid4

from coverage_run import RAW_REPORT
from execution import COMMAND_LOG, VERIFIER_LOG_PATH
from performance_evidence import publish_report
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.repository import git


RECEIPT = "commit-ordinary.json"
COVERAGE_FILES = (RAW_REPORT, "coverage.json", "summary.json", "gaps.md")
DESIGN_DOCUMENTS = "Obsidian/Amiga/Design/"
DOCUMENTS_OUTSIDE_BUILD = {
    "docs/README.md", "docs/ai_agents.md", "docs/architecture.md",
    "docs/developers.md", "docs/how_this_emulator_was_written.md", "docs/testing.md",
}
REFRESH_CHECKS = {"Obsidian Frontmatter"}


def locator(root, path):
    return (path.relative_to(root) if path.is_relative_to(root) else path).as_posix()


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def reference(root, path):
    return {"path": locator(root, path), "sha256": digest(path)}


def snapshot(root, outputs=()):
    """Identify HEAD and working bytes, including new nonignored files."""
    tracked = set(git(root, "ls-files", "--cached", "-z").decode("utf-8").split("\0")) - {""}
    untracked = set(git(root, "ls-files", "--others", "--exclude-standard", "-z").decode("utf-8").split("\0")) - {""}
    logs = tuple(Path(os.environ[key]).resolve() for key in (COMMAND_LOG, VERIFIER_LOG_PATH) if os.environ.get(key))
    outputs = (*outputs, *logs)
    paths = {}
    for name in sorted(tracked | untracked):
        path = root / name
        if name not in tracked and any(path.is_relative_to(output) for output in outputs):
            continue
        if not path.is_file():
            continue
        mode = path.stat().st_mode & 0o111
        if is_document(name):
            content = path.read_bytes()
            lines = content.splitlines()
            while lines and not lines[-1].strip():
                lines.pop()
            # Keep line breaks and indentation that can affect Markdown or code examples.
            normalized = b"\n".join(lines)
            paths[name] = {"sha256": hashlib.sha256(content).hexdigest(),
                           "format_independent_sha256": hashlib.sha256(normalized).hexdigest(), "mode": mode}
        else:
            paths[name] = {"sha256": digest(path), "mode": mode}
    diff = git(root, "diff", "--no-ext-diff", "--binary", "HEAD")
    return {"revision": git(root, "rev-parse", "HEAD").decode().strip(),
            "tracked_diff_sha256": hashlib.sha256(diff).hexdigest(), "paths": paths}


def is_document(path):
    return path in DOCUMENTS_OUTSIDE_BUILD or path.startswith(DESIGN_DOCUMENTS) and path.endswith(".md")


def differences(before, after):
    older, newer = before["paths"], after["paths"]
    return {path: {"before": older.get(path), "after": newer.get(path)}
            for path in sorted(older.keys() | newer.keys()) if older.get(path) != newer.get(path)}


def formatting_only(path, difference):
    before, after = difference["before"], difference["after"]
    return (is_document(path) and before is not None and after is not None
            and before["mode"] == after["mode"]
            and before["format_independent_sha256"] == after["format_independent_sha256"])


def ordinary_outputs(directory):
    # Git-tracked files still participate in snapshot(), even under a result location.
    return tuple(directory / name for name in (RECEIPT, "ordinary-runs", "verify"))


def read_document(path):
    content = path.read_bytes()
    document = json.loads(content)
    if not isinstance(document, dict):
        raise ValueError(f"{path.name} must contain a JSON object")
    return document, hashlib.sha256(content).hexdigest()


def schedule(phases):
    return [{"phase": phase, "name": name, "command": command, "overrides": overrides}
            for phase, commands in phases for name, command, overrides in commands]


def successful_rows(selection, rows):
    """Coverage adds one private run directory to each selected command."""
    if not isinstance(rows, list) or len(rows) != len(selection) or not selection:
        return False
    coverage_dirs = set()
    for expected, result in zip(selection, rows):
        if not isinstance(result, dict):
            return False
        seconds = result.get("seconds")
        if (result.get("phase") != expected["phase"] or result.get("group") != expected["name"]
                or result.get("status") != "executed" or type(seconds) not in (int, float)
                or not math.isfinite(seconds) or seconds < 0):
            return False
        commands = result.get("commands")
        if not isinstance(commands, list) or len(commands) != 1 or not isinstance(commands[0], list):
            return False
        command = commands[0]
        if expected["phase"] == "Coverage":
            if command[-2:-1] != ["--run-dir"] or not isinstance(command[-1], str):
                return False
            coverage_dirs.add(command[-1])
            command = command[:-2]
        if command != expected["command"]:
            return False
    return len(coverage_dirs) <= 1


def capture_coverage(root, rows):
    selected = next((row for row in rows if row["phase"] == "Coverage"), None)
    if selected is None:
        return []
    directory = Path(selected["commands"][0][-1])
    evidence = []
    for name in COVERAGE_FILES:
        path = directory / name
        if path.suffix == ".json":
            document, checksum = read_document(path)
            if not isinstance(document.get("data"), list) or not document["data"]:
                raise ValueError(f"{name} has no coverage records")
            evidence.append({"path": locator(root, path), "sha256": checksum})
        else:
            if not path.read_text(encoding="utf-8").startswith("# Ordinary Rust coverage gaps\n"):
                raise ValueError(f"{name} is missing the ordinary coverage gap report")
            evidence.append(reference(root, path))
    return evidence


def read_success(root, directory, selection, no_coverage):
    latest, _ = read_document(directory / RECEIPT)
    if latest.get("schema") != 1 or latest.get("status") != "passed":
        raise ValueError("The ordinary commit results are missing, interrupted or failed")
    path = (root / latest["result"]["path"]).resolve()
    if path.parent != directory / "ordinary-runs":
        raise ValueError("The ordinary commit result locator is outside its run directory")
    record, checksum = read_document(path)
    if checksum != latest["result"]["sha256"]:
        raise ValueError("The ordinary commit results changed after publication")
    if (record.get("schema") != 1 or record.get("status") != "passed"
            or record.get("no_coverage") is not no_coverage or record.get("selection") != selection
            or not successful_rows(selection, record.get("checks"))):
        raise ValueError("The ordinary commit results do not prove every required check passed")
    if record.get("coverage") != capture_coverage(root, record["checks"]):
        raise ValueError("The coverage artifacts changed after ordinary verification")
    return record, latest["result"]


def start(directory):
    publish_report({"schema": 1, "status": "running"}, directory / RECEIPT)


def finish(root, directory, record):
    path = directory / "ordinary-runs" / f"{uuid4().hex}.json"
    publish_report(record, path)
    retained = reference(root, path)
    publish_report({"schema": 1, "status": record["status"], "result": retained}, directory / RECEIPT)
    return retained
