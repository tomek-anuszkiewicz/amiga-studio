"""Validate Receiver control requests and prepare live registrations."""

from types import SimpleNamespace

from common.archive import SIGNAL_FILES, archive_path, chunk_paths
from common.control import IDENTITY
from common.deadline import Deadline
from common.registration import CaptureError, read_json, register, segment, thread_id, timestamp
from common.rollouts import safe_file
from receiver import project as mounted
from receiver.rollouts import rollout_header, rollout_paths


def registration_request(data):
    # The installed v1 Receiver requires this exact set of fields.
    fields = {*IDENTITY, "action", "task", "execution", "thread", "at", "turn_id", "after_turn", "otel", "deadline_ns"}
    if not isinstance(data, dict) or set(data) != fields:
        raise CaptureError("Invalid capture control request fields.")
    action = data["action"]
    if action not in ("start", "include", "stop"):
        raise CaptureError("Unknown registration operation.")
    if data["after_turn"] is not None:
        raise CaptureError("Delayed activation is no longer supported.")
    for field in ("task", "execution"):
        segment(data[field])
    thread_id(data["thread"])
    if data["turn_id"] is not None:
        thread_id(data["turn_id"])
    if data["at"] is not None:
        timestamp(data["at"])
    if type(data["deadline_ns"]) is not int or not 0 < data["deadline_ns"] < 2**63:
        raise CaptureError("Invalid capture control deadline.")
    if type(data["otel"]) is not bool or (action != "start" and data["otel"]):
        raise CaptureError("Invalid capture mode.")
    return data


def verify_mounted_rollout(project, codex_home, thread, resolve_common):
    candidates = rollout_paths(codex_home, thread)
    if len(candidates) != 1:
        raise CaptureError("Session inputs: the receiver needs exactly one rollout for the selected thread.")
    with safe_file(candidates.pop()).open("rb") as stream:
        rollout_header(stream, thread, project.common, resolve_common=resolve_common)


def baseline(project, registration_path):
    logs = archive_path(project, registration_path, "logs.jsonl")
    positions = {"chunks": [path.name for path, _ in chunk_paths(logs.parent)]}
    for name in SIGNAL_FILES.values():
        path = logs if name == logs.name else archive_path(project, registration_path, name)
        try:
            with safe_file(path, single_link=True).open("rb") as stream:
                end = stream.seek(0, 2)
                if end:
                    stream.seek(-1, 2)
                positions[name] = {"offset": end, "partial": end > 0 and stream.read(1) != b"\n"}
        except ValueError:
            if path.exists():
                raise
        except FileNotFoundError:
            pass
    return positions


def controlled_registration(project, request, registrations):
    request = registration_request(request)
    args = SimpleNamespace(
        action=request["action"], task=request["task"], execution=request["execution"], otel=request["otel"],
        at=request["at"], turn_id=request["turn_id"],
    )
    thread = request["thread"]
    deadline = Deadline(request["deadline_ns"])
    deadline.remaining("Execution registration")
    path = project.registration_path(args.task, args.execution)
    resolve_common = project.checkouts()
    if (args.action == "start" and args.otel) or (args.action == "include" and read_json(path)["otel"]):
        verify_mounted_rollout(project, mounted.MOUNTED_HOME, thread, resolve_common)
    startup = None
    if args.action == "start" and args.otel and args.at is None:
        startup = {"deadline_ns": deadline.expires_ns, "baseline": baseline(project, path)}
    return register(project, args, thread, deadline=deadline, startup=startup, on_write=registrations.replace)
