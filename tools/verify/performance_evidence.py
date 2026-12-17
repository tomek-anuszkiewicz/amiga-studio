"""Identify benchmark inputs and atomically publish performance reports."""

import hashlib
import json
import os
from pathlib import Path
import re
import tempfile

from tools.repository import REPO_ROOT, git
from tools.verify.execution import VERIFIER_LOG_PATH


def benchmark_cargo_environment():
    return {**os.environ, "CARGO_INCREMENTAL": "0"}


def incremental_override_present():
    return any(os.environ.get(name, "").lower() in ("1", "true")
               for name in ("CARGO_INCREMENTAL", "CARGO_BUILD_INCREMENTAL"))


def valid_digest(value):
    return isinstance(value, str) and re.fullmatch(r"[a-f0-9]{64}", value) is not None


def ordinary_build_settings(artifact, *, cargo_profile, features, browser=False):
    """Project the effective compiler settings from an ordinary artifact receipt."""
    if not isinstance(artifact, dict) or artifact.get("lto") != "off":
        raise ValueError("The benchmark artifact receipt must show LTO off.")
    if artifact.get("local_overrides"):
        raise ValueError("The benchmark artifact was built with local overrides.")
    pgo = artifact.get("pgo")
    if not isinstance(pgo, dict) or pgo.get("mode") != "off" or pgo.get("profile_sha256", "") is not None:
        raise ValueError("The benchmark artifact receipt must show PGO off.")
    settings = pgo.get("settings")
    if not isinstance(settings, dict) or not settings.get("target") or not settings.get("compiler"):
        raise ValueError("The benchmark artifact receipt lacks compiler or target settings.")
    if settings.get("lto", "off") != "off":
        raise ValueError("The compiler settings disagree with the LTO mode in the artifact receipt.")
    profile = artifact.get("profile")
    if browser:
        files = artifact.get("files")
        identified = isinstance(files, dict) and files and all(valid_digest(digest) for digest in files.values())
        build = {"cargo_profile": profile, "features": artifact.get("features")}
        opt_level = artifact.get("opt_level")
    else:
        identified = valid_digest(artifact.get("sha256"))
        build = settings.get("artifact")
        opt_level = profile.get("opt_level") if isinstance(profile, dict) else None
    if not identified:
        raise ValueError("The benchmark artifact receipt lacks an artifact identity.")
    if (settings["target"] == "wasm32-unknown-unknown") != browser:
        raise ValueError("The benchmark artifact receipt has an incompatible target.")
    if not isinstance(build, dict) or build.get("cargo_profile") != cargo_profile or opt_level != "3":
        raise ValueError(f"The benchmark artifact receipt must show the optimized Cargo {cargo_profile} profile.")
    if not isinstance(features, list) or build.get("features") != features:
        raise ValueError("The benchmark build features differ from the artifact receipt.")
    return {"lto": artifact["lto"], "pgo": {"mode": pgo["mode"], "settings": settings}}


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
