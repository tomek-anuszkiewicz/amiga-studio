"""Write project registrations and resolve their private archive paths."""

from contextlib import contextmanager
from datetime import UTC, datetime
import hashlib
import json
import ntpath
import os
from pathlib import Path, PureWindowsPath
import re
from tempfile import NamedTemporaryFile
import time
import uuid


ARCHIVE = Path(".agent/task-archives")
EPOCH = datetime(1970, 1, 1, tzinfo=UTC)
SEGMENT = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}")
TIMESTAMP = re.compile(
    r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,6})?(?:Z|[+-]\d{2}:\d{2})"
)
is_reserved = getattr(ntpath, "isreserved", lambda value: PureWindowsPath(value).is_reserved())


class CaptureError(ValueError):
    """A capture prerequisite or requested boundary is invalid."""


def path_identity(path: Path) -> str:
    return hashlib.sha256(os.fsencode(os.path.normcase(str(path.resolve())))).hexdigest()


def segment(value: str) -> str:
    if not isinstance(value, str) or not SEGMENT.fullmatch(value):
        raise CaptureError("Task and execution IDs must use 1 to 64 portable filename characters.")
    if value.endswith(".") or is_reserved(value):
        raise CaptureError("Task and execution IDs must be portable filenames.")
    return value


def thread_id(value: str) -> str:
    try:
        result = str(uuid.UUID(value))
    except (ValueError, TypeError, AttributeError) as error:
        raise CaptureError("A runtime thread ID must be a canonical UUID.") from error
    if value != result:
        raise CaptureError("A runtime thread ID must be a canonical UUID.")
    return result


def timestamp(value: str) -> datetime:
    if not isinstance(value, str) or not TIMESTAMP.fullmatch(value):
        raise CaptureError("An execution boundary must be ISO 8601 with an explicit UTC offset.")
    return datetime.fromisoformat(value.replace("Z", "+00:00")).astimezone(UTC)


def utc(value: datetime) -> str:
    return value.isoformat(timespec="microseconds").replace("+00:00", "Z")


def epoch_ns(value: str) -> int:
    delta = timestamp(value) - EPOCH
    return (delta.days * 86400 + delta.seconds) * 1_000_000_000 + delta.microseconds * 1000


def read_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def write_json(path: Path, value: dict) -> None:
    with NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            json.dump(value, stream, indent=2)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        except BaseException:
            stream.close()
            temporary.unlink(missing_ok=True)
            raise
    try:
        temporary.replace(path)
    finally:
        temporary.unlink(missing_ok=True)


@contextmanager
def file_lock(path: Path, timeout: float = 30):
    if os.name == "nt":
        import msvcrt
    else:
        import fcntl

    with path.open("a+b") as stream:
        deadline = time.monotonic() + timeout
        while True:
            try:
                stream.seek(0)
                if os.name == "nt":
                    msvcrt.locking(stream.fileno(), msvcrt.LK_NBLCK, 1)
                else:
                    fcntl.flock(stream.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except OSError as error:
                if time.monotonic() >= deadline:
                    raise CaptureError("Timed out waiting for the project capture lock.") from error
                time.sleep(0.05)
        yield


class RegistrationStore:
    """Registration paths and locking shared by both project implementations."""

    def plain_path(self, path: Path) -> Path:
        if path.resolve() != path:
            raise CaptureError("Capture paths must stay in the primary checkout without links.")
        return path

    def registration_path(self, task: str, execution: str) -> Path:
        return self.plain_path(
            self.archive / segment(task) / segment(execution) / "registration.json"
        )

    def registrations(self):
        for path in self.archive.glob("*/*/registration.json"):
            self.plain_path(path)
            registration = read_json(path)
            task = registration["task_id"]
            execution = registration["execution_id"]
            if registration["schema_version"] != 1 or path != self.registration_path(task, execution):
                raise CaptureError("Invalid capture registration identity.")
            if not self.matches_common(registration["git_common_dir"]):
                raise CaptureError("Capture registration belongs to a different Git repository.")
            yield path, registration

    def lock(self, timeout=30):
        return file_lock(self.plain_path(self.control / "registry.lock"), timeout=timeout)


def require_available_range(project: RegistrationStore, thread: str, boundary: str):
    starts = epoch_ns(boundary)
    for _, previous in project.registrations():
        for selection in previous["threads"]:
            if selection["id"] != thread:
                continue
            end = selection["end_utc"]
            if end is None or starts <= epoch_ns(end):
                raise CaptureError("The selected thread overlaps an existing registered range.")


def add_thread(project: RegistrationStore, registration: dict, thread: str, boundary: str, turn: str | None):
    require_available_range(project, thread, boundary)
    selection = {"id": thread, "start_utc": boundary, "end_utc": None}
    if turn is not None:
        selection["start_turn_id"] = turn
    registration["threads"].append(selection)


def close_registration(registration: dict, thread: str, boundary: str, turn: str | None):
    selected = [entry for entry in registration["threads"] if entry["id"] == thread]
    if not selected:
        raise CaptureError("Stop must run in a selected root or continuation thread.")
    end = epoch_ns(boundary)
    if end < max(epoch_ns(entry["start_utc"]) for entry in registration["threads"]):
        raise CaptureError("The stop boundary precedes a selected thread's start.")
    if end < registration.get("latest_admitted_ns", 0):
        raise CaptureError("Telemetry accepted after the requested stop. The range remains open.")
    registration["end_utc"] = boundary
    for entry in registration["threads"]:
        entry["end_utc"] = boundary
    if turn is not None:
        registration["end_turn_id"] = turn
        selected[0]["end_turn_id"] = turn


def boundary(value: str | None) -> str:
    now = datetime.now(UTC)
    chosen = timestamp(value) if value else now
    if chosen > now:
        raise CaptureError("The selected capture boundary is in the future.")
    return utc(chosen)


def register(project, args, thread, *, deadline=None, startup=None, on_write=None):
    path = project.registration_path(args.task, args.execution)
    stage = "Execution registration"
    timeout = min(30, deadline.remaining(stage)) if deadline else 30
    with project.lock(timeout):
        project.require_ignored(path)
        at = boundary(getattr(args, "at", None))
        turn = getattr(args, "turn_id", None)
        if args.action == "start":
            if path.exists():
                raise CaptureError("This execution ID already has a registration.")
            data = {
                "schema_version": 1,
                "task_id": args.task,
                "execution_id": args.execution,
                "root_thread_id": thread,
                "git_common_dir": str(project.common),
                "start_utc": at,
                "end_utc": None,
                "otel": args.otel,
                "threads": [],
            }
            if turn is not None:
                data["start_turn_id"] = turn
            if startup is not None:
                data["startup"] = startup
            add_thread(project, data, thread, at, turn)
        else:
            if not path.exists():
                raise CaptureError("No registration exists for the requested execution.")
            data = read_json(path)
            if data["schema_version"] != 1 or data["task_id"] != args.task or data["execution_id"] != args.execution:
                raise CaptureError("The requested IDs differ from the stored registration.")
            if not project.matches_common(data["git_common_dir"]):
                raise CaptureError("Capture registration belongs to a different Git repository.")
            if data["end_utc"] is not None:
                raise CaptureError("The requested execution has already ended.")
            if args.action == "include":
                if "pending_after_turn_id" in data:
                    raise CaptureError("The saved registration never activated. Close it with stop.")
                if timestamp(at) < timestamp(data["start_utc"]):
                    raise CaptureError("The continuation precedes the start of the execution.")
                add_thread(project, data, thread, at, turn)
            else:
                close_registration(data, thread, at, turn)
        if deadline:
            deadline.remaining(stage)
        path.parent.mkdir(parents=True, exist_ok=True)
        write_json(path, data)
        if on_write is not None:
            on_write(path, data)
    report = {
        "task_id": data["task_id"], "execution_id": data["execution_id"],
        "thread_id": thread, "boundary_utc": at, "turn_id": turn,
        "action": args.action, "registration": path.relative_to(project.primary).as_posix(),
    }
    if startup is not None:
        report["deadline_ns"] = startup["deadline_ns"]
    return report
