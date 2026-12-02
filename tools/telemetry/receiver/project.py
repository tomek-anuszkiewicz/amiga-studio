"""Read mounted project authority and index the Receiver's registrations."""

from dataclasses import dataclass
import ntpath
import os
from pathlib import Path
import posixpath

from common.registration import ARCHIVE, CaptureError, RegistrationStore, file_lock, read_json


MOUNTED_PROJECT = Path("/capture/project")
MOUNTED_HOME = Path("/capture/codex")
MOUNTED_AUTHORITY = Path("/capture/authority")
MOUNTED_RECEIVER_STATE = Path("/capture/receiver")
MOUNTED_COLLECTOR_OUTPUT = Path("/capture/collector-output")


@dataclass(frozen=True)
class HostCheckouts:
    common: str
    windows: bool
    paths: frozenset

    def __call__(self, cwd):
        rules = ntpath if self.windows else posixpath
        text = str(cwd)
        if not rules.isabs(text) or ".." in rules.normcase(text).replace("\\", "/").split("/"):
            return None
        return self.common if rules.normcase(rules.normpath(text)) in self.paths else None


class MountedProject(RegistrationStore):
    """Use only the host-validated archive root and same-repository checkout paths."""

    def __init__(self):
        self.primary = MOUNTED_PROJECT
        self.archive = self.primary / ARCHIVE
        self.control = MOUNTED_RECEIVER_STATE
        self.spool = MOUNTED_COLLECTOR_OUTPUT
        self.identity = os.environ["CAPTURE_PROJECT_ID"]
        self.common = self.authority()["git_common_dir"]

    def authority(self):
        state = read_json(self.plain_path(MOUNTED_AUTHORITY / "compose-authority.json"))
        if state["project_id"] != self.identity or state["archive_ignored"] is not True:
            raise CaptureError("The mounted archive has no matching host Git validation.")
        return state

    def checkouts(self):
        state = self.authority()
        return HostCheckouts(self.common, state["windows"], frozenset(state["worktree_paths"]))

    def matches_common(self, value):
        rules = ntpath if self.authority()["windows"] else posixpath
        return rules.normcase(rules.normpath(value)) == rules.normcase(rules.normpath(self.common))

    def require_ignored(self, path):
        state = self.authority()
        path = self.plain_path(path)
        if path.is_relative_to(self.archive) and path != self.archive:
            return
        if state.get("service_ignored") is True and any(
            path.is_relative_to(root) and path != root for root in (self.control, self.spool)
        ):
            return
        raise CaptureError("The selected path is outside the ignored archive and service data mounts.")

    def service_lock(self):
        path = self.control / "service.lock"
        self.require_ignored(path)
        return file_lock(path, timeout=0)


class RegistrationIndex:
    """Keep the receiver's saved registrations indexed by thread for its lifetime."""

    def __init__(self, project):
        self._registrations = {}
        self.selections = {}
        for path, registration in project.registrations():
            self.replace(path, registration)

    def replace(self, path, registration):
        previous = self._registrations.get(path)
        if previous is not None:
            for thread in {selection["id"] for selection in previous["threads"]}:
                remaining = [entry for entry in self.selections[thread] if entry[0] != path]
                if remaining:
                    self.selections[thread] = remaining
                else:
                    del self.selections[thread]
        self._registrations[path] = registration
        for selected in registration["threads"]:
            self.selections.setdefault(selected["id"], []).append((path, registration, selected))
