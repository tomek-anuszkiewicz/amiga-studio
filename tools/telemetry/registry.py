"""Resolve and validate the host's Git checkout and capture paths."""

from __future__ import annotations

import os
from pathlib import Path
import subprocess

from common.registration import ARCHIVE, CaptureError, RegistrationStore, file_lock, path_identity, read_json
from snapshots import capture_data_paths, read_saved_snapshot


SERVICE_ROOT = Path(".agent/tools/workflow-capture")


def git(path: Path, *args: str, input: bytes | None = None) -> subprocess.CompletedProcess[bytes]:
    # Preserve the sandbox's exact checkout trust without its wildcard or other overrides.
    trust = git_checkout_trust(path)
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
    return subprocess.run(
        ["git", *trust, "-C", str(path), *args], capture_output=True, env=env, input=input
    )


def git_checkout_trust(path: Path) -> list[str]:
    try:
        count = int(os.environ.get("GIT_CONFIG_COUNT", "0"))
    except ValueError:
        return []
    if not 0 < count <= len(os.environ) // 2:
        return []
    checkout = path.resolve()
    args = []
    for index in range(count):
        key = os.environ.get(f"GIT_CONFIG_KEY_{index}")
        value = os.environ.get(f"GIT_CONFIG_VALUE_{index}")
        if key is None or value is None:
            return []
        if key.casefold() != "safe.directory":
            continue
        if not value:
            args.clear()
            continue
        directory = Path(value)
        if "*" not in value and directory.is_absolute() and checkout.is_relative_to(directory.resolve()):
            args.extend(("-c", f"safe.directory={value}"))
    return args


def git_path(path: Path, flag: str) -> Path:
    result = git(path, "rev-parse", "--path-format=absolute", flag)
    if result.returncode:
        message = f"Git cannot resolve {flag} for the selected checkout."
        for line in result.stderr.decode("utf-8", errors="replace").splitlines():
            if line.startswith(("fatal: ", "error: ")) and line.isprintable():
                message = f"{message} {line}"
                break
        raise CaptureError(message)
    return Path(os.fsdecode(result.stdout.rstrip(b"\r\n"))).resolve(strict=True)


def git_paths(path: Path, *flags: str):
    result = git(path, "rev-parse", "--path-format=absolute", *flags)
    lines = result.stdout.removesuffix(b"\n").split(b"\n")
    if (result.returncode or len(lines) != len(flags)
            or any(not line or b"\r" in line for line in lines)):
        # Individual queries preserve the diagnostic and handle paths with line breaks.
        for flag in flags:
            yield git_path(path, flag)
    else:
        for line in lines:
            yield Path(os.fsdecode(line)).resolve(strict=True)


class Project(RegistrationStore):
    def __init__(self, primary: Path, working: Path):
        self.primary = primary.resolve(strict=True)
        paths = git_paths(self.primary, "--show-toplevel", "--git-common-dir", "--git-dir")
        if self.primary != next(paths):
            raise CaptureError("The project path must be the root of the primary checkout.")
        self.common = next(paths)
        if self.common != next(paths):
            raise CaptureError("Select the primary checkout as the project.")
        if working != self.primary and self.common != git_path(working, "--git-common-dir"):
            raise CaptureError("The working directory does not belong to the selected Git repository.")
        self.identity = path_identity(self.common)
        self.archive = self.primary / ARCHIVE
        self.service_root = self.primary / SERVICE_ROOT
        self.control, self.spool = self.runtime_paths()

    def runtime_paths(self):
        manifest = None
        settings = self.plain_path(self.service_root / "compose-settings.json")
        if settings.is_file():
            contents = read_saved_snapshot(self, self.service_root, read_json(settings))
            manifest = contents["compose.yaml"]
        return capture_data_paths(self.service_root, self.archive, manifest)

    def require_ignored(self, path: Path) -> None:
        self.plain_path(path)
        relative = path.relative_to(self.primary).as_posix()
        if git(self.primary, "check-ignore", "-q", "--", relative).returncode:
            raise CaptureError("Git must ignore the selected capture path before data is written.")

    def prepare(self) -> None:
        self.require_ignored(self.archive / "probe")
        self.require_ignored(self.control / "registry.lock")
        tracked = git(self.primary, "ls-files", "--", ARCHIVE.as_posix(),
                      self.control.relative_to(self.primary).as_posix())
        if tracked.returncode:
            raise CaptureError("Git cannot verify the selected capture paths are untracked.")
        if tracked.stdout:
            raise CaptureError("The capture archive or Receiver state contains tracked files.")
        self.archive.mkdir(parents=True, exist_ok=True)
        self.control.mkdir(parents=True, exist_ok=True)

    def matches_common(self, value: str) -> bool:
        return Path(value) == self.common

    def launcher_lock(self, timeout=30):
        path = self.control / "launcher.lock"
        self.require_ignored(path)
        return file_lock(path, timeout=timeout)
