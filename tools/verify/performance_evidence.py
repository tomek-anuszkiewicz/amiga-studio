"""Identify benchmark inputs and atomically publish performance reports."""

import hashlib
import json
import os
from pathlib import Path
import tempfile

from tools.repository import REPO_ROOT, git
from tools.verify.execution import VERIFIER_LOG_PATH


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def source_identity(*, excluded_dirs=()):
    revision = git(REPO_ROOT, "rev-parse", "HEAD").decode().strip()
    diff = git(REPO_ROOT, "diff", "--no-ext-diff", "--binary", "HEAD")
    untracked = git(REPO_ROOT, "ls-files", "--others", "--exclude-standard", "-z").split(b"\0")
    active_log = os.environ.get(VERIFIER_LOG_PATH)
    active_log = Path(active_log).resolve() if active_log else None
    excluded = tuple(Path(directory).resolve() for directory in excluded_dirs)
    digest = hashlib.sha256(diff)
    dirty = bool(diff)
    for name in sorted(filter(None, untracked)):
        path = REPO_ROOT / name.decode("utf-8")
        # A redirected command log can grow inside the checkout during this run.
        if path == active_log or any(path.is_relative_to(directory) for directory in excluded):
            continue
        dirty = True
        digest.update(name + b"\0")
        digest.update(sha256(path).encode())
    return {"revision": revision, "worktree_sha256": digest.hexdigest(),
            "dirty": dirty}


def publish_report(report, path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent,
                                     prefix="performance-", suffix=".json", delete=False) as stream:
        temporary = Path(stream.name)
        try:
            json.dump(report, stream, indent=2, allow_nan=False)
            stream.write("\n")
        except BaseException:
            stream.close()
            temporary.unlink(missing_ok=True)
            raise
    try:
        temporary.replace(path)
    finally:
        temporary.unlink(missing_ok=True)
