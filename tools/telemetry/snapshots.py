"""Validate and identify saved capture service snapshots on the host."""

import hashlib
import json
from pathlib import PurePosixPath
import re

from common.registration import CaptureError
from common.rollouts import linked, safe_file


PREVIOUS_LAYOUT_CONFIG = "previous_layout_config_id"
LEGACY_SERVICE_FILES = (
    "compose.yaml", "collector.yaml", "receiver.py", "register.py", "compose_service.py",
    "confirmation.py", "registry.py", "admission.py", "otlp.py", "record_sources.py",
)
FLAT_SERVICE_FILES = (*LEGACY_SERVICE_FILES, "control.py")
SERVICE_FILES = (
    "collector/collector.yaml",
    "common/__init__.py",
    "common/archive.py",
    "common/control.py",
    "common/deadline.py",
    "common/otlp.py",
    "common/registration.py",
    "common/rollouts.py",
    "compose.yaml",
    "receiver/__init__.py",
    "receiver/admission.py",
    "receiver/project.py",
    "receiver/receiver.py",
    "receiver/registration.py",
    "receiver/rollouts.py",
)
SNAPSHOT_LAYOUT_ERROR = "Compose configuration: the saved service snapshot is incomplete or unexpected."


def service_config_id(settings, contents):
    identity = hashlib.sha256()
    service_settings = {key: value for key, value in settings.items()
                        if key not in {"config_id", PREVIOUS_LAYOUT_CONFIG}}
    identity.update(json.dumps(service_settings, sort_keys=True).encode())
    for name, data in contents.items():
        identity.update(name.encode() + b"\0" + hashlib.sha256(data).digest())
    return identity.hexdigest()


def snapshot_directories(files):
    return {f"{parent.as_posix()}/" for name in files
            for parent in PurePosixPath(name).parents if parent != PurePosixPath(".")}


def snapshot_entries(snapshot):
    if linked(snapshot):
        raise CaptureError(SNAPSHOT_LAYOUT_ERROR)
    if not snapshot.exists():
        return set()
    if not snapshot.is_dir():
        raise CaptureError(SNAPSHOT_LAYOUT_ERROR)
    allowed = snapshot_directories(SERVICE_FILES)
    pending = [snapshot]
    entries = set()
    while pending:
        for path in pending.pop().iterdir():
            if linked(path):
                raise CaptureError(SNAPSHOT_LAYOUT_ERROR)
            name = path.relative_to(snapshot).as_posix()
            if path.is_dir() and f"{name}/" in allowed:
                entries.add(f"{name}/")
                pending.append(path)
            elif path.is_file():
                entries.add(name)
            else:
                raise CaptureError(SNAPSHOT_LAYOUT_ERROR)
    return entries


def read_saved_snapshot(project, root, settings):
    saved_id = settings.get("config_id")
    if not isinstance(saved_id, str) or not re.fullmatch(r"[0-9a-f]{64}", saved_id):
        raise CaptureError("Compose identity: the saved service revision is invalid.")
    snapshot = project.plain_path(root / "compose" / saved_id)
    entries = snapshot_entries(snapshot)
    for files in (LEGACY_SERVICE_FILES, FLAT_SERVICE_FILES, SERVICE_FILES):
        if entries == set(files) | snapshot_directories(files):
            contents = {name: safe_file(snapshot / name, single_link=True).read_bytes() for name in files}
            if service_config_id(settings, contents) != saved_id:
                raise CaptureError("Compose configuration: the saved service snapshot differs from its revision.")
            return contents
    raise CaptureError(SNAPSHOT_LAYOUT_ERROR)


def persist_snapshot(project, snapshot, contents):
    entries = snapshot_entries(project.plain_path(snapshot))
    if entries - (contents.keys() | snapshot_directories(contents)):
        raise CaptureError(SNAPSHOT_LAYOUT_ERROR)
    missing = []
    for name, data in contents.items():
        path = snapshot / name
        project.require_ignored(path)
        if name not in entries:
            missing.append((path, data))
        elif safe_file(path, single_link=True).read_bytes() != data:
            raise CaptureError("Compose configuration: a saved service file differs from the selected revision.")
    for path, data in missing:
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as stream:
            stream.write(data)


def capture_data_paths(root, archive, manifest):
    if manifest is not None and b"${CAPTURE_RECEIVER_STATE:?}" not in manifest:
        control = archive / "_receiver"
        return control, control / "collector-output"
    return root / "receiver", root / "collector" / "spool"
